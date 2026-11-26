//! Adds `interlinear.strongs_norm`: the Strong's number with its language prefix.
//! Fixes the defect in `docs/RUST_MIGRATION.md` ("Known data defects"): interlinear
//! stores bare numbers (`25`) while `lexicon` keys are prefixed (`G25`/`H8219`).
//! Prefix rule: already `G<n>`/`H<n>` -> kept; bare `<n>` -> `H` for MT, `G` for GNT/LXX;
//! empty, or a lone `G`/`H` -> NULL (no number to join on).

use std::path::Path;

use crate::error::Result;
use crate::fts::open_existing;

pub const NORMALIZE_SQL: &str = "
UPDATE interlinear SET strongs_norm = CASE
  WHEN strongs IS NULL OR strongs = '' OR strongs IN ('G', 'H') THEN NULL
  WHEN strongs GLOB '[GH][0-9]*' THEN strongs
  WHEN strongs NOT GLOB '*[^0-9]*' THEN
    (CASE source WHEN 'MT' THEN 'H' WHEN 'GNT' THEN 'G' WHEN 'LXX' THEN 'G' ELSE NULL END) || strongs
  ELSE NULL
END";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrongsReport {
    /// Rows with a non-empty `strongs` value.
    pub rows_with_strongs: i64,
    /// Rows whose normalized value is not NULL.
    pub resolved: i64,
    /// Non-empty rows that could not be normalized (e.g. a lone `H`).
    pub unresolved: i64,
    /// Rows written by the UPDATE (every interlinear row is recomputed).
    pub updated: usize,
}

/// Adds the column and index if missing, then recomputes `strongs_norm` for every row.
pub fn normalize_strongs(db: &Path) -> Result<StrongsReport> {
    open_existing(db, |conn| {
        let has_col = conn
            .prepare("PRAGMA table_info(interlinear)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .iter()
            .any(|c| c == "strongs_norm");
        if !has_col {
            conn.execute("ALTER TABLE interlinear ADD COLUMN strongs_norm TEXT", [])?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_interlinear_strongs_norm ON interlinear (strongs_norm)",
            [],
        )?;
        let updated = conn.execute(NORMALIZE_SQL, [])?;
        let rows_with_strongs: i64 = conn.query_row(
            "SELECT COUNT(*) FROM interlinear WHERE strongs IS NOT NULL AND strongs <> ''",
            [],
            |r| r.get(0),
        )?;
        let resolved: i64 = conn.query_row(
            "SELECT COUNT(*) FROM interlinear WHERE strongs_norm IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(StrongsReport {
            rows_with_strongs,
            resolved,
            unresolved: rows_with_strongs - resolved,
            updated,
        })
    })
}
