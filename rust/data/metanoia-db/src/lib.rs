//! Read-only Bible content database (`data/bible.db`).
//!
//! Only content tables are read here (verses, versions, book/chapter
//! queries, search). User tables and interlinear/lexicon live in later
//! modules.

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database file not found: {0}")]
    Missing(PathBuf),
    #[error("failed to open {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}

/// A row of the `versions` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub id: i64,
    pub slug: String,
    pub name: String,
}

/// A book present in the verses table, with its chapter count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookInfo {
    pub name: String,
    pub chapter_count: u32,
}

/// One verse of a chapter or a single verse lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verse {
    pub number: u32,
    pub text: String,
}

/// A verse returned by search, with its location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub text: String,
}

#[derive(Debug)]
pub struct ContentDb {
    conn: Connection,
}

impl ContentDb {
    /// Opens an existing content DB read-only. Never creates a file.
    pub fn open_readonly(path: impl AsRef<Path>) -> Result<Self, DbError> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(DbError::Missing(path.to_path_buf()));
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|source| DbError::Open {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Self { conn })
    }

    /// Rows of the `versions` table, ordered by id.
    pub fn versions(&self) -> Result<Vec<Version>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, slug, name FROM versions ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(Version {
                id: r.get(0)?,
                slug: r.get(1)?,
                name: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Books that have verses in `version`, in canonical (insertion) order.
    pub fn books(&self, version: &str) -> Result<Vec<BookInfo>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT book, COUNT(DISTINCT chapter) FROM verses \
             WHERE version = ?1 GROUP BY book ORDER BY MIN(id)",
        )?;
        let rows = stmt.query_map([version], |r| {
            Ok(BookInfo {
                name: r.get(0)?,
                chapter_count: r.get::<_, i64>(1)? as u32,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Number of chapters of `book` in `version` (0 when absent).
    pub fn chapter_count(&self, version: &str, book: &str) -> Result<u32, DbError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT chapter) FROM verses WHERE version = ?1 AND book = ?2",
            [version, book],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    /// All verses of one chapter in `version`, ordered by verse number.
    pub fn chapter(&self, version: &str, book: &str, chapter: u32) -> Result<Vec<Verse>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT verse, text FROM verses \
             WHERE version = ?1 AND book = ?2 AND chapter = ?3 ORDER BY verse",
        )?;
        let rows = stmt.query_map(rusqlite::params![version, book, i64::from(chapter)], |r| {
            Ok(Verse {
                number: r.get::<_, i64>(0)? as u32,
                text: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Mirrors the Kotlin `VerseDao.getChapter` fallback: prefer
    /// `preferred` when that version has the text, otherwise use whichever
    /// version has it (deterministically, smallest version slug first).
    pub fn chapter_preferred(
        &self,
        preferred: Option<&str>,
        book: &str,
        chapter: u32,
    ) -> Result<Vec<Verse>, DbError> {
        let version: Option<String> = self
            .conn
            .query_row(
                "SELECT version FROM verses WHERE book = ?1 AND chapter = ?2 \
                 ORDER BY (version IS NOT ?3), version LIMIT 1",
                rusqlite::params![book, i64::from(chapter), preferred.unwrap_or("")],
                |r| r.get(0),
            )
            .optional()?;
        match version {
            Some(v) => self.chapter(&v, book, chapter),
            None => Ok(Vec::new()),
        }
    }

    /// A single verse, or `None` when that version lacks it.
    pub fn verse(
        &self,
        version: &str,
        book: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<Option<Verse>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT verse, text FROM verses \
                 WHERE version = ?1 AND book = ?2 AND chapter = ?3 AND verse = ?4",
                rusqlite::params![version, book, i64::from(chapter), i64::from(verse)],
                |r| {
                    Ok(Verse {
                        number: r.get::<_, i64>(0)? as u32,
                        text: r.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Search verse text (case-insensitive substring, wildcards literal),
    /// or resolve a reference such as "John 3:16" / "Song of Solomon 4"
    /// first. `version = None` searches all versions. At most `limit` hits.
    ///
    /// Deviation from Kotlin: the shipped DB has no `verses_fts` table, so
    /// this uses LIKE rather than FTS4 prefix matching. Book names are
    /// matched ignoring case and whitespace; abbreviations such as "jn" are
    /// not resolved here.
    pub fn search(
        &self,
        query: &str,
        version: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>, DbError> {
        let q = query.trim();
        if q.chars().count() < 2 || limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);

        if let Some((raw_book, chapter, verse)) = parse_reference(q) {
            if let Some(book) = self.resolve_book(raw_book, version)? {
                let hits = self.reference_hits(&book, chapter, verse, version, limit)?;
                if !hits.is_empty() {
                    return Ok(hits);
                }
            }
        }

        let pattern = format!("%{}%", escape_like(q));
        let mut stmt = self.conn.prepare(
            "SELECT book, chapter, verse, text FROM verses \
             WHERE text LIKE ?1 ESCAPE '\\' AND (?2 IS NULL OR version = ?2) \
             ORDER BY id LIMIT ?3",
        )?;
        let rows = stmt.query_map(rusqlite::params![pattern, version, limit], row_to_hit)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn resolve_book(&self, raw: &str, version: Option<&str>) -> Result<Option<String>, DbError> {
        let want = normalize_book(raw);
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT book FROM verses WHERE (?1 IS NULL OR version = ?1)")?;
        let names: Vec<String> = stmt
            .query_map([version], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(names.into_iter().find(|n| normalize_book(n) == want))
    }

    fn reference_hits(
        &self,
        book: &str,
        chapter: u32,
        verse: Option<u32>,
        version: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SearchHit>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT book, chapter, verse, text FROM verses \
             WHERE book = ?1 AND chapter = ?2 AND (?3 IS NULL OR verse = ?3) \
             AND (?4 IS NULL OR version = ?4) ORDER BY verse, id LIMIT ?5",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![
                book,
                i64::from(chapter),
                verse.map(i64::from),
                version,
                limit
            ],
            row_to_hit,
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn row_to_hit(r: &rusqlite::Row<'_>) -> rusqlite::Result<SearchHit> {
    Ok(SearchHit {
        book: r.get(0)?,
        chapter: r.get::<_, i64>(1)? as u32,
        verse: r.get::<_, i64>(2)? as u32,
        text: r.get(3)?,
    })
}

/// Splits shorthand or full Scripture references into `(raw_book, chapter, optional_verse)`.
///
/// Accepts `John 3:16`, `jn 3 16`, `jn 3.16`, `1jn4:8`, `Jn. 3:16-18`, `ps 23`, `gen1:1`.
pub(crate) fn parse_reference(input: &str) -> Option<(&str, u32, Option<u32>)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }

    // Strip optional trailing verse range (e.g. `3:16-18` -> `3:16`).
    let s = match s.rfind('-') {
        Some(i) if s[i + 1..].bytes().all(|b| b.is_ascii_digit()) && !s[i + 1..].is_empty() => {
            let before = s[..i].trim_end();
            if before.ends_with(|c: char| c.is_ascii_digit())
                && (before.contains(':') || before.contains('.'))
            {
                before
            } else {
                s
            }
        }
        _ => s,
    };

    // 1. Explicit `:` or `.` between chapter and verse (e.g. `jn 3:16`, `gen 1.1`, `1jn4:8`).
    if let Some(i) = s.rfind([':', '.']) {
        let v = &s[i + 1..];
        let before = &s[..i];
        if !v.is_empty()
            && v.bytes().all(|b| b.is_ascii_digit())
            && before.ends_with(|c: char| c.is_ascii_digit())
        {
            let without_chapter = before.trim_end_matches(|c: char| c.is_ascii_digit());
            let chapter_str = &before[without_chapter.len()..];
            let book = without_chapter.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
            if !chapter_str.is_empty() && book.chars().any(|c| c.is_alphabetic()) {
                return Some((book, chapter_str.parse().ok()?, Some(v.parse().ok()?)));
            }
        }
    }

    // 2. Space-separated `Book C V` (e.g. `jn 3 16`, `1 cor 13 4`, `ps 23 1`).
    let without_last = s.trim_end_matches(|c: char| c.is_ascii_digit());
    let last_num = &s[without_last.len()..];
    if last_num.is_empty() {
        return None;
    }
    let before_last = without_last.trim_end();
    if without_last.len() > before_last.len() && before_last.ends_with(|c: char| c.is_ascii_digit())
    {
        let without_prev = before_last.trim_end_matches(|c: char| c.is_ascii_digit());
        let prev_num = &before_last[without_prev.len()..];
        let book = without_prev.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
        if !prev_num.is_empty() && book.chars().any(|c| c.is_alphabetic()) {
            return Some((book, prev_num.parse().ok()?, Some(last_num.parse().ok()?)));
        }
    }

    // 3. Chapter-only `Book C` or `BookC` (e.g. `ps 23`, `gen1`, `Jn. 3`).
    let book = without_last.trim_end_matches(|c: char| c.is_whitespace() || c == '.');
    if !book.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    Some((book, last_num.parse().ok()?, None))
}

fn normalize_book(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub mod corpus;
pub mod study;
pub mod user;
