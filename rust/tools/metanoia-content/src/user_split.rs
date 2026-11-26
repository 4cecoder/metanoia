//! Port of `tools/bible/split_user_data_db.py`: moves the personal tables out of
//! the content DB into `library.db`. The library file is created through
//! `metanoia-db`'s v1 user migration, so the Rust app can open it directly; the
//! five user tables have the same columns as the Python DDL (see [`PYTHON_DDL`]).

use std::path::Path;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection, OpenFlags};

use crate::error::{ContentError, Result};
use crate::log::Log;

/// Tables moved out of the content DB, in the Python order.
pub const USER_TABLES: [&str; 5] = [
    "bookmarks",
    "notes",
    "highlights",
    "lexical_favorites",
    "vocab_list",
];

/// The Python `CREATE TABLE IF NOT EXISTS` statements, kept for the column cross-check.
pub const PYTHON_DDL: [(&str, &str); 5] = [
    ("bookmarks", "CREATE TABLE IF NOT EXISTS bookmarks (id INTEGER PRIMARY KEY, book TEXT, chapter INTEGER, verse INTEGER, note TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)"),
    ("notes", "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY AUTOINCREMENT, book TEXT, chapter INTEGER, verse INTEGER, content TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)"),
    ("highlights", "CREATE TABLE IF NOT EXISTS highlights (book TEXT, chapter INTEGER, verse INTEGER, color TEXT, PRIMARY KEY(book, chapter, verse))"),
    ("lexical_favorites", "CREATE TABLE IF NOT EXISTS lexical_favorites (strongs TEXT PRIMARY KEY, lemma TEXT, definition TEXT)"),
    ("vocab_list", "CREATE TABLE IF NOT EXISTS vocab_list (id INTEGER PRIMARY KEY, word TEXT, language TEXT, strongs TEXT, definition TEXT)"),
];

fn table_names(conn: &Connection) -> Result<Vec<String>> {
    Ok(conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?)
}

/// Copies the user tables from `content` into `library` (`INSERT OR IGNORE`, so
/// re-runs are safe), then drops them from `content` and vacuums it.
pub fn split_user_data(content: &Path, library: &Path) -> Result<Log> {
    if !content.exists() {
        return Err(ContentError::SourceNotFound(content.display().to_string()));
    }
    // metanoia-db owns the library schema: open (and migrate) it first.
    drop(metanoia_db::user::UserDb::open(library)?);

    let src = Connection::open(content)?;
    let mut dst = Connection::open_with_flags(library, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let mut log = Log::default();
    let present = table_names(&src)?;

    for table in USER_TABLES {
        if !present.iter().any(|t| t == table) {
            log.push(format!("{table}: not in data/bible.db, nothing to copy."));
            continue;
        }
        let (cols, rows) = {
            let mut stmt = src.prepare(&format!("SELECT * FROM {table}"))?;
            let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
            let width = cols.len();
            let rows: Vec<Vec<SqlValue>> = stmt
                .query_map([], |r| {
                    (0..width)
                        .map(|i| r.get::<_, SqlValue>(i))
                        .collect::<std::result::Result<_, _>>()
                })?
                .collect::<std::result::Result<_, _>>()?;
            (cols, rows)
        };
        if !rows.is_empty() {
            let placeholders = vec!["?"; cols.len()].join(",");
            let sql = format!(
                "INSERT OR IGNORE INTO {table} ({}) VALUES ({placeholders})",
                cols.join(",")
            );
            let tx = dst.transaction()?;
            {
                let mut stmt = tx.prepare(&sql)?;
                for row in &rows {
                    stmt.execute(params_from_iter(row.iter()))?;
                }
            }
            tx.commit()?;
        }
        log.push(format!(
            "{table}: copied {} row(s) to data/library.db",
            rows.len()
        ));
        src.execute(&format!("DROP TABLE IF EXISTS {table}"), [])?;
    }

    src.execute_batch("VACUUM")?;
    log.push("");
    log.push("Done. data/bible.db is now content-only; personal data lives in data/library.db.");
    Ok(log)
}
