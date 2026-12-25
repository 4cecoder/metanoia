//! Read/write user-data database (`user.db`): notes, highlights, bookmarks,
//! lexical favorites, vocab list, and reading analytics.
//!
//! Kept separate from the content DB so a content-pack update never touches
//! personal data. Schema is versioned with `PRAGMA user_version`; each entry
//! in `MIGRATIONS` is applied in order inside its own transaction.
//!
//! `import_legacy` performs the one-time copy of user rows out of the old
//! on-device/desktop `bible.db`. The legacy file is opened read-only and is
//! never written.

use crate::DbError;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum UserDbError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error("could not create user data directory {path}: {source}")]
    CreateDirectory {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    #[error("user.db schema version {found} is newer than supported {supported}")]
    NewerSchema { found: i64, supported: i64 },
}

/// Ordered migration steps. Step `i` upgrades the schema to version `i + 1`.
/// Never edit a shipped step; append a new one instead.
const MIGRATIONS: &[&str] = &[
    // v1: same columns as the legacy bible.db user tables, plus the
    // reading-analytics tables the Android app creates at runtime, and a
    // `meta` table for one-time import bookkeeping.
    "
    CREATE TABLE bookmarks (
        id INTEGER PRIMARY KEY,
        book TEXT, chapter INTEGER, verse INTEGER, note TEXT,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE highlights (
        book TEXT, chapter INTEGER, verse INTEGER, color TEXT,
        PRIMARY KEY (book, chapter, verse)
    );
    CREATE TABLE notes (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        book TEXT, chapter INTEGER, verse INTEGER, content TEXT,
        created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE lexical_favorites (
        strongs TEXT PRIMARY KEY, lemma TEXT, definition TEXT
    );
    CREATE TABLE vocab_list (
        id INTEGER PRIMARY KEY, word TEXT, language TEXT, strongs TEXT, definition TEXT
    );
    CREATE TABLE reading_progress (
        book TEXT, chapter INTEGER, first_read_at INTEGER, last_read_at INTEGER,
        read_count INTEGER, reading_time_seconds INTEGER DEFAULT 0,
        PRIMARY KEY (book, chapter)
    );
    CREATE TABLE reading_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        book TEXT, chapter INTEGER, timestamp INTEGER
    );
    CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
    ",
];

/// Highest schema version this build understands.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

const LEGACY_IMPORT_KEY: &str = "legacy_import_completed_ms";

/// `meta` key set once the user rows have been rewritten to canonical LXX keys.
pub const CANONICAL_KEYS_MARKER: &str = "canonical_lxx_keys_v1";

/// Maps a legacy (English/NKJV-numbered) `(book, chapter, verse)` to a canonical LXX key.
pub type KeyMapper<'a> = &'a mut dyn FnMut(&str, u32, u32) -> (String, u32, u32);

/// The mapper object type with its own lifetime, for helper signatures.
type MapFn<'a> = dyn FnMut(&str, u32, u32) -> (String, u32, u32) + 'a;

/// Outcome of [`UserDb::migrate_to_canonical`]. `moved` counts rows whose key changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CanonicalMigrationReport {
    /// True when an earlier run already completed; nothing was touched.
    pub already_done: bool,
    pub moved: BTreeMap<String, usize>,
}

impl CanonicalMigrationReport {
    pub fn total(&self) -> usize {
        self.moved.values().sum()
    }
}

/// Tables copied from the legacy file, with the columns to copy. A table
/// missing from the legacy file is skipped.
const IMPORT_SPECS: &[(&str, &[&str])] = &[
    (
        "bookmarks",
        &["id", "book", "chapter", "verse", "note", "created_at"],
    ),
    ("highlights", &["book", "chapter", "verse", "color"]),
    (
        "notes",
        &["id", "book", "chapter", "verse", "content", "created_at"],
    ),
    ("lexical_favorites", &["strongs", "lemma", "definition"]),
    (
        "vocab_list",
        &["id", "word", "language", "strongs", "definition"],
    ),
    (
        "reading_progress",
        &[
            "book",
            "chapter",
            "first_read_at",
            "last_read_at",
            "read_count",
            "reading_time_seconds",
        ],
    ),
    ("reading_events", &["id", "book", "chapter", "timestamp"]),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub content: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: i64,
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub strongs: String,
    pub lemma: String,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VocabEntry {
    pub id: i64,
    pub word: String,
    pub language: Option<String>,
    pub strongs: Option<String>,
    pub definition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotChapter {
    pub book: String,
    pub chapter: u32,
    pub count: i64,
}

/// Outcome of `import_legacy`. `rows` holds rows actually inserted per table.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ImportReport {
    /// True when an earlier import already completed; nothing was copied.
    pub already_imported: bool,
    pub rows: BTreeMap<String, usize>,
}

impl ImportReport {
    pub fn count(&self, table: &str) -> usize {
        self.rows.get(table).copied().unwrap_or(0)
    }

    pub fn total(&self) -> usize {
        self.rows.values().sum()
    }
}

#[derive(Debug)]
pub struct UserDb {
    conn: Connection,
}

impl UserDb {
    /// Opens (creating if missing) a user DB, enables WAL, and migrates the
    /// schema to `SCHEMA_VERSION`. Refuses files written by a newer build.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, UserDbError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|source| UserDbError::CreateDirectory {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut conn = Connection::open(path).map_err(|source| DbError::Open {
            path: path.to_path_buf(),
            source,
        })?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn schema_version(&self) -> Result<i64, UserDbError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Writes a consistent copy of the database to `path` with `VACUUM INTO`. Fails when
    /// `path` already exists, so a backup never overwrites an earlier one.
    pub fn backup_to(&self, path: &Path) -> Result<(), UserDbError> {
        self.conn
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])?;
        Ok(())
    }

    pub fn journal_mode(&self) -> Result<String, UserDbError> {
        Ok(self
            .conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))?)
    }

    // ---------- notes ----------

    /// Adds a note and returns its id.
    pub fn add_note(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
        content: &str,
    ) -> Result<i64, UserDbError> {
        self.conn.execute(
            "INSERT INTO notes (book, chapter, verse, content) VALUES (?1, ?2, ?3, ?4)",
            params![book, i64::from(chapter), i64::from(verse), content],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Notes on one verse, newest first.
    pub fn notes(&self, book: &str, chapter: u32, verse: u32) -> Result<Vec<Note>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, book, chapter, verse, content, created_at FROM notes \
             WHERE book = ?1 AND chapter = ?2 AND verse = ?3 \
             ORDER BY created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![book, i64::from(chapter), i64::from(verse)], |r| {
            Ok(Note {
                id: r.get(0)?,
                book: r.get(1)?,
                chapter: r.get::<_, i64>(2)? as u32,
                verse: r.get::<_, i64>(3)? as u32,
                content: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Deletes a note. Returns whether a row was removed.
    pub fn delete_note(&self, id: i64) -> Result<bool, UserDbError> {
        Ok(self.conn.execute("DELETE FROM notes WHERE id = ?1", [id])? > 0)
    }

    // ---------- highlights ----------

    /// Sets the highlight colour for a verse. `None` removes it (matches the
    /// Kotlin "colour 0 deletes" rule; colours are hex text on desktop).
    pub fn set_highlight(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
        color: Option<&str>,
    ) -> Result<(), UserDbError> {
        let (c, v) = (i64::from(chapter), i64::from(verse));
        match color {
            None => {
                self.conn.execute(
                    "DELETE FROM highlights WHERE book = ?1 AND chapter = ?2 AND verse = ?3",
                    params![book, c, v],
                )?;
            }
            Some(color) => {
                self.conn.execute(
                    "INSERT OR REPLACE INTO highlights (book, chapter, verse, color) VALUES (?1, ?2, ?3, ?4)",
                    params![book, c, v, color],
                )?;
            }
        }
        Ok(())
    }

    /// Verse number to colour for one chapter.
    pub fn highlights(
        &self,
        book: &str,
        chapter: u32,
    ) -> Result<BTreeMap<u32, String>, UserDbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT verse, color FROM highlights WHERE book = ?1 AND chapter = ?2")?;
        let rows = stmt.query_map(params![book, i64::from(chapter)], |r| {
            Ok((r.get::<_, i64>(0)? as u32, r.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---------- bookmarks ----------

    pub fn add_bookmark(
        &self,
        book: &str,
        chapter: u32,
        verse: u32,
        note: Option<&str>,
    ) -> Result<i64, UserDbError> {
        self.conn.execute(
            "INSERT INTO bookmarks (book, chapter, verse, note) VALUES (?1, ?2, ?3, ?4)",
            params![book, i64::from(chapter), i64::from(verse), note],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn bookmarks(&self) -> Result<Vec<Bookmark>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, book, chapter, verse, note, created_at FROM bookmarks ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Bookmark {
                id: r.get(0)?,
                book: r.get(1)?,
                chapter: r.get::<_, i64>(2)? as u32,
                verse: r.get::<_, i64>(3)? as u32,
                note: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_bookmark(&self, id: i64) -> Result<bool, UserDbError> {
        Ok(self
            .conn
            .execute("DELETE FROM bookmarks WHERE id = ?1", [id])?
            > 0)
    }

    // ---------- lexical favorites ----------

    /// Saves a favorite, replacing any existing entry for the same Strong's number.
    pub fn save_favorite(
        &self,
        strongs: &str,
        lemma: &str,
        definition: &str,
    ) -> Result<(), UserDbError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO lexical_favorites (strongs, lemma, definition) VALUES (?1, ?2, ?3)",
            params![strongs, lemma, definition],
        )?;
        Ok(())
    }

    pub fn favorites(&self) -> Result<Vec<Favorite>, UserDbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT strongs, lemma, definition FROM lexical_favorites ORDER BY strongs")?;
        let rows = stmt.query_map([], |r| {
            Ok(Favorite {
                strongs: r.get(0)?,
                lemma: r.get(1)?,
                definition: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_favorite(&self, strongs: &str) -> Result<(), UserDbError> {
        self.conn.execute(
            "DELETE FROM lexical_favorites WHERE strongs = ?1",
            [strongs],
        )?;
        Ok(())
    }

    // ---------- vocab list ----------

    pub fn add_vocab(
        &self,
        word: &str,
        language: &str,
        strongs: Option<&str>,
        definition: Option<&str>,
    ) -> Result<i64, UserDbError> {
        self.conn.execute(
            "INSERT INTO vocab_list (word, language, strongs, definition) VALUES (?1, ?2, ?3, ?4)",
            params![word, language, strongs, definition],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn vocab(&self) -> Result<Vec<VocabEntry>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, word, language, strongs, definition FROM vocab_list ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(VocabEntry {
                id: r.get(0)?,
                word: r.get(1)?,
                language: r.get(2)?,
                strongs: r.get(3)?,
                definition: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn delete_vocab(&self, id: i64) -> Result<bool, UserDbError> {
        Ok(self
            .conn
            .execute("DELETE FROM vocab_list WHERE id = ?1", [id])?
            > 0)
    }

    // ---------- reading analytics ----------

    /// Records one read of a chapter at `at_ms` (epoch milliseconds):
    /// bumps the progress row and appends a reading event.
    pub fn record_chapter_read(
        &self,
        book: &str,
        chapter: u32,
        at_ms: i64,
    ) -> Result<(), UserDbError> {
        let c = i64::from(chapter);
        let tx = self.conn.unchecked_transaction()?;
        let existing: Option<(i64, i64, i64)> = tx
            .query_row(
                "SELECT read_count, first_read_at, reading_time_seconds FROM reading_progress \
                 WHERE book = ?1 AND chapter = ?2",
                params![book, c],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (count, first, seconds) = existing.unwrap_or((0, at_ms, 0));
        tx.execute(
            "INSERT OR REPLACE INTO reading_progress \
             (book, chapter, first_read_at, last_read_at, read_count, reading_time_seconds) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![book, c, first, at_ms, count + 1, seconds],
        )?;
        tx.execute(
            "INSERT INTO reading_events (book, chapter, timestamp) VALUES (?1, ?2, ?3)",
            params![book, c, at_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Adds reading time to a chapter. Non-positive amounts are ignored.
    pub fn add_reading_time(
        &self,
        book: &str,
        chapter: u32,
        seconds: i64,
    ) -> Result<(), UserDbError> {
        if seconds <= 0 {
            return Ok(());
        }
        let c = i64::from(chapter);
        let tx = self.conn.unchecked_transaction()?;
        let existing: Option<(i64, i64, i64)> = tx
            .query_row(
                "SELECT read_count, first_read_at, reading_time_seconds FROM reading_progress \
                 WHERE book = ?1 AND chapter = ?2",
                params![book, c],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let now = now_ms();
        let (count, first, total) = existing.unwrap_or((0, now, 0));
        tx.execute(
            "INSERT OR REPLACE INTO reading_progress \
             (book, chapter, first_read_at, last_read_at, read_count, reading_time_seconds) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![book, c, first, now, count, total + seconds],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Reading seconds per chapter of `book`.
    pub fn chapter_reading_times(&self, book: &str) -> Result<BTreeMap<u32, i64>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT chapter, reading_time_seconds FROM reading_progress WHERE book = ?1",
        )?;
        let rows = stmt.query_map([book], |r| Ok((r.get::<_, i64>(0)? as u32, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Distinct chapters read (read_count > 0) per book.
    pub fn read_chapter_counts(&self) -> Result<BTreeMap<String, u32>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT book, COUNT(DISTINCT chapter) FROM reading_progress \
             WHERE read_count > 0 GROUP BY book",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Books by number of recorded reads, most first.
    pub fn most_read_books(&self, limit: usize) -> Result<Vec<(String, i64)>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT book, COUNT(*) AS cnt FROM reading_events \
             GROUP BY book ORDER BY cnt DESC, book LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Chapters by number of recorded reads, most first.
    pub fn hot_chapters(&self, limit: usize) -> Result<Vec<HotChapter>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT book, chapter, COUNT(*) AS cnt FROM reading_events \
             GROUP BY book, chapter ORDER BY cnt DESC, book, chapter LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |r| {
            Ok(HotChapter {
                book: r.get(0)?,
                chapter: r.get::<_, i64>(1)? as u32,
                count: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Reading events at or after `since_ms`.
    pub fn reading_event_count_since(&self, since_ms: i64) -> Result<i64, UserDbError> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM reading_events WHERE timestamp >= ?1",
            [since_ms],
            |r| r.get(0),
        )?)
    }

    /// Timestamp of the earliest reading event, if any.
    pub fn first_read_timestamp(&self) -> Result<Option<i64>, UserDbError> {
        Ok(self
            .conn
            .query_row("SELECT MIN(timestamp) FROM reading_events", [], |r| {
                r.get(0)
            })?)
    }

    /// Reads per UTC epoch day (`timestamp / 86_400_000`) at or after `since_ms`, oldest first.
    pub fn reads_per_day(&self, since_ms: i64) -> Result<Vec<(i64, i64)>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT timestamp / 86400000 AS day, COUNT(*) FROM reading_events \
             WHERE timestamp >= ?1 GROUP BY day ORDER BY day",
        )?;
        let rows = stmt.query_map([since_ms], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Reads per (weekday, local hour) slot, as `(weekday, hour, count)`. Weekday 0 is Sunday.
    pub fn reads_by_weekday_hour(&self) -> Result<Vec<(i64, i64, i64)>, UserDbError> {
        let offset: i64 = self.conn.query_row(
            "SELECT CAST(strftime('%s','now','localtime') AS INTEGER) \
             - CAST(strftime('%s','now') AS INTEGER)",
            [],
            |r| r.get(0),
        )?;
        self.reads_by_weekday_hour_at(offset)
    }

    /// [`Self::reads_by_weekday_hour`] with an explicit UTC offset in seconds (local = UTC + offset).
    pub fn reads_by_weekday_hour_at(
        &self,
        utc_offset_secs: i64,
    ) -> Result<Vec<(i64, i64, i64)>, UserDbError> {
        let mut stmt = self.conn.prepare(
            "SELECT ((timestamp / 1000 + ?1) / 86400 + 4) % 7 AS weekday, \
             ((timestamp / 1000 + ?1) / 3600) % 24 AS hour, COUNT(*) FROM reading_events \
             GROUP BY weekday, hour ORDER BY weekday, hour",
        )?;
        let rows = stmt.query_map([utc_offset_secs], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Row count of one user table. Only the fixed set of user tables is accepted.
    pub fn table_row_count(&self, table: &str) -> Result<i64, UserDbError> {
        const TABLES: &[&str] = &[
            "bookmarks",
            "highlights",
            "notes",
            "lexical_favorites",
            "vocab_list",
            "reading_progress",
            "reading_events",
        ];
        if !TABLES.contains(&table) {
            return Err(UserDbError::Sql(rusqlite::Error::InvalidParameterName(
                table.to_string(),
            )));
        }
        Ok(self
            .conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
    }

    pub fn clear_reading_history(&self) -> Result<(), UserDbError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM reading_progress", [])?;
        tx.execute("DELETE FROM reading_events", [])?;
        tx.commit()?;
        Ok(())
    }

    // ---------- legacy import ----------

    /// One-time copy of user rows from a legacy `bible.db`. The legacy file is
    /// opened read-only. All rows are copied in one transaction, and a `meta`
    /// marker is written in that same transaction, so a second call is a no-op.
    pub fn import_legacy(&mut self, legacy_path: &Path) -> Result<ImportReport, UserDbError> {
        self.import_legacy_inner(legacy_path, None)
    }

    /// Like [`UserDb::import_legacy`], but rewrites every imported `(book, chapter, verse)`
    /// to its canonical LXX key with `map` while copying (chapter-level tables map verse 1).
    /// Also stamps [`CANONICAL_KEYS_MARKER`], so a later [`UserDb::migrate_to_canonical`]
    /// does not map the imported rows a second time.
    pub fn import_legacy_canonical(
        &mut self,
        legacy_path: &Path,
        map: KeyMapper<'_>,
    ) -> Result<ImportReport, UserDbError> {
        self.import_legacy_inner(legacy_path, Some(map))
    }

    fn import_legacy_inner(
        &mut self,
        legacy_path: &Path,
        mut map: Option<KeyMapper<'_>>,
    ) -> Result<ImportReport, UserDbError> {
        if self.meta_value(LEGACY_IMPORT_KEY)?.is_some() {
            return Ok(ImportReport {
                already_imported: true,
                rows: BTreeMap::new(),
            });
        }
        if !legacy_path.exists() {
            return Err(DbError::Missing(legacy_path.to_path_buf()).into());
        }
        let legacy = Connection::open_with_flags(
            legacy_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|source| DbError::Open {
            path: legacy_path.to_path_buf(),
            source,
        })?;

        let tx = self.conn.transaction()?;
        let mut rows = BTreeMap::new();
        for (table, cols) in IMPORT_SPECS {
            let n = copy_table(&tx, &legacy, table, cols, map.as_deref_mut())?;
            rows.insert((*table).to_string(), n);
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            params![LEGACY_IMPORT_KEY, now_ms().to_string()],
        )?;
        if map.is_some() {
            tx.execute(
                "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
                params![CANONICAL_KEYS_MARKER, now_ms().to_string()],
            )?;
        }
        tx.commit()?;
        Ok(ImportReport {
            already_imported: false,
            rows,
        })
    }

    /// Rewrites every user row keyed by the old English/NKJV numbering to its canonical
    /// LXX key (`Psalms 23` becomes `Psalms 22`) with `map`. Runs once: a `meta` marker
    /// in the same transaction makes later calls no-ops. A fresh, empty database is
    /// stamped without touching anything.
    pub fn migrate_to_canonical(
        &mut self,
        map: KeyMapper<'_>,
    ) -> Result<CanonicalMigrationReport, UserDbError> {
        if self.meta_value(CANONICAL_KEYS_MARKER)?.is_some() {
            return Ok(CanonicalMigrationReport {
                already_done: true,
                moved: BTreeMap::new(),
            });
        }
        let tx = self.conn.transaction()?;
        let mut moved = BTreeMap::new();
        for (table, has_verse) in [
            ("notes", true),
            ("bookmarks", true),
            ("highlights", true),
            ("reading_progress", false),
            ("reading_events", false),
        ] {
            let n = remap_table(&tx, table, has_verse, map)?;
            moved.insert(table.to_string(), n);
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            params![CANONICAL_KEYS_MARKER, now_ms().to_string()],
        )?;
        tx.commit()?;
        Ok(CanonicalMigrationReport {
            already_done: false,
            moved,
        })
    }

    fn meta_value(&self, key: &str) -> Result<Option<String>, UserDbError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }
}

fn migrate(conn: &mut Connection) -> Result<(), UserDbError> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        return Err(UserDbError::NewerSchema {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    for (idx, sql) in MIGRATIONS.iter().enumerate() {
        let target = idx as i64 + 1;
        if target <= current {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
    }
    Ok(())
}

/// Copies `cols` of `table` from the legacy DB into `tx`, skipping rows whose
/// key already exists. Returns rows actually inserted (0 when the table is
/// absent from the legacy file).
fn copy_table(
    tx: &Transaction<'_>,
    legacy: &Connection,
    table: &str,
    cols: &[&str],
    mut map: Option<&mut MapFn<'_>>,
) -> Result<usize, UserDbError> {
    let exists: Option<i64> = legacy
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(0);
    }
    let col_list = cols.join(", ");
    let placeholders = vec!["?"; cols.len()].join(", ");
    let mut select = legacy.prepare(&format!("SELECT {col_list} FROM {table}"))?;
    let mut insert = tx.prepare(&format!(
        "INSERT OR IGNORE INTO {table} ({col_list}) VALUES ({placeholders})"
    ))?;
    let mut rows = select.query([])?;
    let mut inserted = 0;
    while let Some(row) = rows.next()? {
        let mut values = (0..cols.len())
            .map(|i| row.get::<_, Value>(i))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(map) = map.as_deref_mut() {
            remap_values(cols, &mut values, map);
        }
        inserted += insert.execute(params_from_iter(values))?;
    }
    Ok(inserted)
}

/// Rewrites the `book`, `chapter` and `verse` values of one row about to be imported.
fn remap_values(cols: &[&str], values: &mut [Value], map: &mut MapFn<'_>) {
    let pos = |name: &str| cols.iter().position(|c| *c == name);
    let (Some(b), Some(c)) = (pos("book"), pos("chapter")) else {
        return;
    };
    let v = pos("verse");
    let (Value::Text(book), Value::Integer(chapter)) = (values[b].clone(), values[c].clone())
    else {
        return;
    };
    let verse = match v.map(|i| values[i].clone()) {
        Some(Value::Integer(n)) => u32::try_from(n).unwrap_or(1),
        _ => 1,
    };
    let (nb, nc, nv) = map(&book, u32::try_from(chapter).unwrap_or(0), verse);
    values[b] = Value::Text(nb);
    values[c] = Value::Integer(i64::from(nc));
    if let Some(i) = v {
        values[i] = Value::Integer(i64::from(nv));
    }
}

/// Moves the rows of one table to their canonical keys. Tables with a primary key on
/// the position (`highlights`, `reading_progress`) are rebuilt; the others are updated
/// in place by row id. Returns how many rows changed key.
fn remap_table(
    tx: &Transaction<'_>,
    table: &str,
    has_verse: bool,
    map: &mut MapFn<'_>,
) -> Result<usize, UserDbError> {
    let keyed_by_position = matches!(table, "highlights" | "reading_progress");
    if keyed_by_position {
        return rebuild_table(tx, table, has_verse, map);
    }
    let verse_col = if has_verse { "verse" } else { "1" };
    let rows: Vec<(i64, String, i64, i64)> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT rowid, book, chapter, {verse_col} FROM {table}"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut moved = 0;
    for (rowid, book, chapter, verse) in rows {
        let (nb, nc, nv) = map(
            &book,
            u32::try_from(chapter).unwrap_or(0),
            u32::try_from(verse).unwrap_or(0),
        );
        if nb == book && i64::from(nc) == chapter && (!has_verse || i64::from(nv) == verse) {
            continue;
        }
        if has_verse {
            tx.execute(
                &format!("UPDATE {table} SET book = ?1, chapter = ?2, verse = ?3 WHERE rowid = ?4"),
                params![nb, i64::from(nc), i64::from(nv), rowid],
            )?;
        } else {
            tx.execute(
                &format!("UPDATE {table} SET book = ?1, chapter = ?2 WHERE rowid = ?3"),
                params![nb, i64::from(nc), rowid],
            )?;
        }
        moved += 1;
    }
    Ok(moved)
}

/// `highlights` and `reading_progress` have the position as primary key, so changing
/// keys in place can collide. Rows are read, deleted and re-inserted with `OR IGNORE`
/// (the first mapped row of a collision wins).
fn rebuild_table(
    tx: &Transaction<'_>,
    table: &str,
    has_verse: bool,
    map: &mut MapFn<'_>,
) -> Result<usize, UserDbError> {
    let cols: &[&str] = if has_verse {
        &["book", "chapter", "verse", "color"]
    } else {
        &[
            "book",
            "chapter",
            "first_read_at",
            "last_read_at",
            "read_count",
            "reading_time_seconds",
        ]
    };
    let col_list = cols.join(", ");
    let rows: Vec<Vec<Value>> = {
        let mut stmt = tx.prepare(&format!("SELECT {col_list} FROM {table} ORDER BY rowid"))?;
        let rows = stmt.query_map([], |r| {
            (0..cols.len()).map(|i| r.get::<_, Value>(i)).collect()
        })?;
        rows.collect::<Result<_, _>>()?
    };
    tx.execute(&format!("DELETE FROM {table}"), [])?;
    let placeholders = vec!["?"; cols.len()].join(", ");
    let mut insert = tx.prepare(&format!(
        "INSERT OR IGNORE INTO {table} ({col_list}) VALUES ({placeholders})"
    ))?;
    let mut moved = 0;
    for mut values in rows {
        let before = values.clone();
        remap_values(cols, &mut values, map);
        if values != before {
            moved += 1;
        }
        insert.execute(params_from_iter(values))?;
    }
    Ok(moved)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
