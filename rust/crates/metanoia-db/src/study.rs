//! Study-data read layer: interlinear, lexicon, cross references, book
//! metadata and chapter summaries. Read-only, implemented as methods on
//! `ContentDb` (a child module of the crate root can reach its private
//! `conn` field).
//!
//! Source-selection and lexicon lookup mirror Kotlin `InterlinearDao`,
//! `LexiconDao` and `HebrewLexiconRepository`. Text columns that may be
//! NULL are read with `COALESCE(..., '')`.

use crate::{ContentDb, DbError};
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// One interlinear word of a verse (Kotlin `InterlinearWord`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterlinearWord {
    pub original_text: String,
    pub strongs: String,
    pub translation: String,
}

/// One interlinear word of a whole chapter, with its verse and the source
/// it was read from (`MT` or `GNT` in the shipped DB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterlinearChapterWord {
    pub verse: u32,
    pub word_index: u32,
    pub original_text: String,
    pub strongs: String,
    pub translation: String,
    pub source: String,
}

/// A row of the `lexicon` table (Kotlin `LexiconEntry` plus detail columns).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LexiconEntry {
    pub strongs: String,
    pub language: String,
    pub lemma: String,
    pub transliteration: String,
    pub definition: String,
    pub usage: String,
}

/// A row of the `cross_references` table, pointing from the queried verse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossReference {
    pub to_book: String,
    pub to_chapter: u32,
    pub to_verse: u32,
}

/// A row of the `book_metadata` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookMetadata {
    pub book: String,
    pub author: String,
    pub date: String,
    pub audience: String,
    pub context: String,
}

/// A row of the `chapter_summaries` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterSummary {
    pub book: String,
    pub chapter: u32,
    pub summary: String,
}

const LEXICON_COLUMNS: &str =
    "COALESCE(strongs,''), COALESCE(language,''), COALESCE(lemma,''), \
     COALESCE(transliteration,''), COALESCE(definition,''), COALESCE(usage,'')";

/// Candidate `lexicon.strongs` keys for a user-supplied Strong's number.
///
/// Keys in the DB are prefixed (`H7225`, `G25`). Input may be prefixed in
/// any case (`h7225`) or bare (`7225`). A bare number takes its prefix from
/// `language_hint` (`"greek"`/`"G"` gives `G`, anything else gives `H`),
/// matching Kotlin's all-digits-means-`H` default. The raw input is tried
/// first, so an exact key always wins.
fn lexicon_candidates(raw: &str, language_hint: Option<&str>) -> Vec<String> {
    let s = raw.trim();
    let mut out = vec![s.to_string()];
    let mut chars = s.chars();
    let (prefix, digits) = match chars.next() {
        Some(c @ ('G' | 'H' | 'g' | 'h')) if s.len() > 1 => {
            (Some(c.to_ascii_uppercase()), &s[1..])
        }
        _ => (None, s),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return out;
    }
    let prefix = prefix.unwrap_or_else(|| match language_hint.map(str::to_ascii_lowercase) {
        Some(h) if h == "greek" || h == "g" => 'G',
        _ => 'H',
    });
    let normalized = format!("{prefix}{digits}");
    if !out.contains(&normalized) {
        out.push(normalized);
    }
    out
}

fn lexicon_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LexiconEntry> {
    Ok(LexiconEntry {
        strongs: r.get(0)?,
        language: r.get(1)?,
        lemma: r.get(2)?,
        transliteration: r.get(3)?,
        definition: r.get(4)?,
        usage: r.get(5)?,
    })
}

impl ContentDb {
    /// Interlinear words of one verse, from the deterministic default source
    /// (the smallest `source` value present for that verse).
    pub fn interlinear(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<Vec<InterlinearWord>, DbError> {
        self.interlinear_preferred(book, chapter, verse, None)
    }

    /// Interlinear words of one verse. `preferred_source` (e.g. `"MT"`) is
    /// used when that verse has it cached; otherwise the verse's other cached
    /// source is used. Mirrors `InterlinearDao.getInterlinear`.
    pub fn interlinear_preferred(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
        preferred_source: Option<&str>,
    ) -> Result<Vec<InterlinearWord>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(original_text,''), COALESCE(strongs,''), COALESCE(translation,'') \
             FROM interlinear WHERE book = ?1 AND chapter = ?2 AND verse = ?3 \
             AND source = (\
               SELECT source FROM interlinear i2 WHERE i2.book = interlinear.book \
               AND i2.chapter = interlinear.chapter AND i2.verse = interlinear.verse \
               ORDER BY (source != ?4), source LIMIT 1\
             ) ORDER BY word_index ASC",
        )?;
        let pref = preferred_source.unwrap_or("");
        let rows = stmt.query_map(
            params![book, i64::from(chapter), i64::from(verse), pref],
            |r| {
                Ok(InterlinearWord {
                    original_text: r.get(0)?,
                    strongs: r.get(1)?,
                    translation: r.get(2)?,
                })
            },
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Interlinear words of every verse in a chapter, ordered by verse and
    /// word index. Each verse uses one source, chosen with the same rule as
    /// [`ContentDb::interlinear`].
    pub fn interlinear_chapter(
        &self,
        book: &str,
        chapter: u32,
    ) -> Result<Vec<InterlinearChapterWord>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT verse, word_index, COALESCE(original_text,''), COALESCE(strongs,''), \
             COALESCE(translation,''), source FROM interlinear \
             WHERE book = ?1 AND chapter = ?2 AND source = (\
               SELECT source FROM interlinear i2 WHERE i2.book = interlinear.book \
               AND i2.chapter = interlinear.chapter AND i2.verse = interlinear.verse \
               ORDER BY source LIMIT 1\
             ) ORDER BY verse, word_index",
        )?;
        let rows = stmt.query_map(params![book, i64::from(chapter)], |r| {
            Ok(InterlinearChapterWord {
                verse: r.get::<_, i64>(0)? as u32,
                word_index: r.get::<_, i64>(1)? as u32,
                original_text: r.get(2)?,
                strongs: r.get(3)?,
                translation: r.get(4)?,
                source: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Lexicon entry for a Strong's number. Accepts `H7225`, `h7225` or
    /// `7225`; bare numbers take their prefix from `language_hint`
    /// (`"hebrew"` by default, `"greek"` for `G`). Returns `None` when no
    /// key matches. A matching row whose text columns are empty is still
    /// `Some`.
    pub fn lexicon(
        &self,
        strongs: &str,
        language_hint: Option<&str>,
    ) -> Result<Option<LexiconEntry>, DbError> {
        let sql = format!("SELECT {LEXICON_COLUMNS} FROM lexicon WHERE strongs = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        for candidate in lexicon_candidates(strongs, language_hint) {
            let found = stmt
                .query_row([candidate.as_str()], lexicon_row)
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    other => Err(other),
                })?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// Lexicon entries whose Strong's key, lemma, transliteration or
    /// definition contains `term` (case-insensitive substring, `%` and `_`
    /// literal). Ordered by Strong's key, at most `limit` rows.
    pub fn lexicon_search(&self, term: &str, limit: usize) -> Result<Vec<LexiconEntry>, DbError> {
        let q = term.trim();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let pattern = format!("%{}%", crate::escape_like(q));
        let sql = format!(
            "SELECT {LEXICON_COLUMNS} FROM lexicon \
             WHERE strongs LIKE ?1 ESCAPE '\\' OR lemma LIKE ?1 ESCAPE '\\' \
             OR transliteration LIKE ?1 ESCAPE '\\' OR definition LIKE ?1 ESCAPE '\\' \
             ORDER BY strongs LIMIT ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pattern, limit], lexicon_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Cross references from one verse, in table (id) order. Empty when the
    /// verse has none; the shipped DB's `cross_references` table is empty.
    pub fn cross_references(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
    ) -> Result<Vec<CrossReference>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT COALESCE(to_book,''), COALESCE(to_chapter,0), COALESCE(to_verse,0) \
             FROM cross_references WHERE from_book = ?1 AND from_chapter = ?2 \
             AND from_verse = ?3 ORDER BY id",
        )?;
        let rows = stmt.query_map(
            params![book, i64::from(chapter), i64::from(verse)],
            |r| {
                Ok(CrossReference {
                    to_book: r.get(0)?,
                    to_chapter: r.get::<_, i64>(1)? as u32,
                    to_verse: r.get::<_, i64>(2)? as u32,
                })
            },
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Metadata for one book, or `None` when the book has no row.
    pub fn book_metadata(&self, book: &str) -> Result<Option<BookMetadata>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT book, COALESCE(author,''), COALESCE(date,''), \
                 COALESCE(audience,''), COALESCE(context,'') \
                 FROM book_metadata WHERE book = ?1",
                [book],
                |r| {
                    Ok(BookMetadata {
                        book: r.get(0)?,
                        author: r.get(1)?,
                        date: r.get(2)?,
                        audience: r.get(3)?,
                        context: r.get(4)?,
                    })
                },
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        Ok(row)
    }

    /// Summary of one chapter, or `None` when none is stored.
    pub fn chapter_summary(
        &self,
        book: &str,
        chapter: u32,
    ) -> Result<Option<ChapterSummary>, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT book, chapter, COALESCE(summary,'') FROM chapter_summaries \
                 WHERE book = ?1 AND chapter = ?2",
                params![book, i64::from(chapter)],
                |r| {
                    Ok(ChapterSummary {
                        book: r.get(0)?,
                        chapter: r.get::<_, i64>(1)? as u32,
                        summary: r.get(2)?,
                    })
                },
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })?;
        Ok(row)
    }
}
