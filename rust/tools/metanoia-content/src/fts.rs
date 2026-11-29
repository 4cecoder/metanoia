//! FTS5 index over `verses.text` (external content). Built into the content pack
//! because the shipped `bible.db` has none. Triggers keep it in sync afterwards.

use std::path::Path;

use rusqlite::Connection;

use crate::error::{ContentError, Result};

pub const FTS_DDL: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS verses_fts USING fts5(
  text, content='verses', content_rowid='id', tokenize='unicode61 remove_diacritics 2'
);
CREATE TRIGGER IF NOT EXISTS verses_ai AFTER INSERT ON verses BEGIN
  INSERT INTO verses_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER IF NOT EXISTS verses_ad AFTER DELETE ON verses BEGIN
  INSERT INTO verses_fts(verses_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
CREATE TRIGGER IF NOT EXISTS verses_au AFTER UPDATE ON verses BEGIN
  INSERT INTO verses_fts(verses_fts, rowid, text) VALUES ('delete', old.id, old.text);
  INSERT INTO verses_fts(rowid, text) VALUES (new.id, new.text);
END;
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FtsReport {
    pub indexed_rows: i64,
}

/// Creates `verses_fts` and its triggers if missing, then rebuilds the index from `verses`.
pub fn build_fts(db: &Path) -> Result<FtsReport> {
    open_existing(db, |conn| {
        conn.execute_batch(FTS_DDL)?;
        conn.execute("INSERT INTO verses_fts(verses_fts) VALUES('rebuild')", [])?;
        let indexed_rows = conn.query_row("SELECT COUNT(*) FROM verses_fts", [], |r| r.get(0))?;
        Ok(FtsReport { indexed_rows })
    })
}

/// Opens an existing DB read-write and runs `f`; a missing file is an error, not a new DB.
pub(crate) fn open_existing<T>(db: &Path, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    if !db.exists() {
        return Err(ContentError::SourceNotFound(db.display().to_string()));
    }
    let conn = Connection::open(db)?;
    f(&conn)
}
