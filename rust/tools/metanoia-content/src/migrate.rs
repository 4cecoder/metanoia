//! Port of `tools/bible/migrate_add_interlinear_source.py`: adds the
//! `interlinear.source` discriminator (MT / GNT), tags existing rows by testament,
//! and rebuilds the unique index to include `source`. Idempotent.

use std::path::Path;

use metanoia_core::canon::{self, Testament};
use rusqlite::Connection;

use crate::error::{ContentError, Result};
use crate::log::Log;

/// Runs the migration on `db` (must already exist). Returns the Python-style log.
pub fn migrate_interlinear_source(db: &Path) -> Result<Log> {
    if !db.exists() {
        return Err(ContentError::SourceNotFound(db.display().to_string()));
    }
    let conn = Connection::open(db)?;
    let mut log = Log::default();

    let cols: Vec<String> = conn
        .prepare("PRAGMA table_info(interlinear)")?
        .query_map([], |r| r.get(1))?
        .collect::<std::result::Result<_, _>>()?;
    if cols.iter().any(|c| c == "source") {
        log.push("interlinear.source column already exists.");
    } else {
        log.push("Adding interlinear.source column...");
        conn.execute(
            "ALTER TABLE interlinear ADD COLUMN source TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }

    let untagged = |conn: &Connection| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM interlinear WHERE source = ''",
            [],
            |r| r.get(0),
        )?)
    };
    let unmigrated = untagged(&conn)?;
    log.push(format!("{unmigrated} rows with no source tag yet."));

    if unmigrated > 0 {
        let books = canon::books();
        let tag = |source: &str, want_old: bool| -> Result<()> {
            let mut stmt =
                conn.prepare("UPDATE interlinear SET source=?1 WHERE book=?2 AND source=''")?;
            for b in books {
                if (b.testament == Testament::Old) == want_old {
                    stmt.execute([source, b.name.as_str()])?;
                }
            }
            Ok(())
        };
        tag("MT", true)?;
        tag("GNT", false)?;
        let remaining = untagged(&conn)?;
        log.push(format!(
            "Backfilled. {remaining} rows still untagged (unknown book, needs manual check)."
        ));
    }

    log.push("Rebuilding unique index to include source...");
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_interlinear_unique;
         CREATE UNIQUE INDEX idx_interlinear_unique ON interlinear (book, chapter, verse, word_index, source);
         CREATE INDEX IF NOT EXISTS idx_interlinear_source ON interlinear (book, chapter, verse, source);",
    )?;

    log.push("Verification -- rows by source:");
    let mut stmt = conn.prepare("SELECT source, COUNT(*) FROM interlinear GROUP BY source")?;
    let groups: Vec<(String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (source, count) in groups {
        log.push(format!("  '{source}': {count}"));
    }
    log.push("Done.");
    Ok(log)
}
