//! SQLite schema and writes shared by every importer. Same DDL as the Python
//! importers (`verses` + unique `idx_verse_lookup` + `versions`).

use std::path::Path;

use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::error::{io_err, ContentError, Result};

pub const DDL: &str = "
CREATE TABLE IF NOT EXISTS verses (
  id INTEGER PRIMARY KEY,
  book TEXT, chapter INTEGER, verse INTEGER, text TEXT,
  version TEXT, footnotes TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_verse_lookup ON verses (book, chapter, verse, version);
CREATE TABLE IF NOT EXISTS versions (slug TEXT PRIMARY KEY, name TEXT);
";

/// One verse row. Golden files may carry extra keys (for example `source`); they are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerseRow {
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub text: String,
    pub version: String,
}

/// Open (creating parent dirs and schema as needed) a writable content DB.
pub fn open(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(DDL)?;
    Ok(conn)
}

/// Replace every row of `version` with `rows` in one transaction
/// (DELETE, then batched INSERT OR REPLACE), and record the `versions` row.
pub fn replace_version(
    conn: &mut Connection,
    version: &str,
    name: &str,
    rows: &[VerseRow],
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM verses WHERE version = ?1", params![version])?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO verses (book, chapter, verse, text, version) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for row in rows {
            stmt.execute(params![
                row.book,
                row.chapter,
                row.verse,
                row.text,
                row.version
            ])?;
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO versions (slug, name) VALUES (?1, ?2)",
        params![version, name],
    )?;
    tx.commit()?;
    Ok(())
}

/// Read verse rows (read-only), ordered by book, chapter, verse, version.
pub fn verse_rows(path: &Path, version: Option<&str>) -> Result<Vec<VerseRow>> {
    if !path.exists() {
        return Err(ContentError::SourceNotFound(path.display().to_string()));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let base = "SELECT book, chapter, verse, text, version FROM verses";
    let order = " ORDER BY book, chapter, verse, version";
    let mut out = Vec::new();
    let map = |r: &rusqlite::Row<'_>| {
        Ok(VerseRow {
            book: r.get(0)?,
            chapter: r.get(1)?,
            verse: r.get(2)?,
            text: r.get(3)?,
            version: r.get(4)?,
        })
    };
    match version {
        Some(v) => {
            let mut stmt = conn.prepare(&format!("{base} WHERE version = ?1{order}"))?;
            for row in stmt.query_map(params![v], map)? {
                out.push(row?);
            }
        }
        None => {
            let mut stmt = conn.prepare(&format!("{base}{order}"))?;
            for row in stmt.query_map([], map)? {
                out.push(row?);
            }
        }
    }
    Ok(out)
}
