//! `index.db`: derived, rebuildable search index over the witness shards.
//!
//! - One FTS5 table per witness (`fts_<id>`, unicode61 with `remove_diacritics 2`).
//!   The indexed text is [`fold_greek`]-normalised: final sigma and lunate sigma
//!   become sigma and combining marks are dropped. Query terms must be folded the
//!   same way before they are matched.
//! - `token_lemma` and `token_strongs`: token-level lookups keyed by witness.
//!
//! The index is derived data. Packs build it at pack time, and the device rebuilds it
//! with [`build_index`] (`metanoia-content reindex`) when it is missing.

use std::path::Path;

use rusqlite::{params, Connection};

use crate::error::{io_err, Result};
use crate::shard::{self, SHARD_SCHEMA_VERSION};

use metanoia_db::corpus::INDEX_DDL;
pub use metanoia_db::corpus::{fold_greek, fts_table};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedWitness {
    pub witness: String,
    pub fts_rows: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexReport {
    pub witnesses: Vec<IndexedWitness>,
    pub lemma_rows: usize,
    pub strongs_rows: usize,
}

/// Rebuilds `index_path` from every `witness-*.db` in `shard_dir`. An existing index
/// file is replaced. A missing witness shard is never an error here: the index covers
/// exactly the witness shards present.
pub fn build_index(shard_dir: &Path, index_path: &Path) -> Result<IndexReport> {
    if index_path.exists() {
        std::fs::remove_file(index_path).map_err(io_err(index_path))?;
    }
    let conn = Connection::open(index_path)?;
    conn.execute_batch(INDEX_DDL)?;

    let mut witnesses = Vec::new();
    let mut lemma_rows = 0usize;
    let mut strongs_rows = 0usize;
    for id in shard::shard_ids(shard_dir, shard::WITNESS_PREFIX)? {
        let src = metanoia_db::corpus::open_shard(&shard::witness_path(shard_dir, &id))?;
        let table = fts_table(&id);
        conn.execute_batch(&format!(
            "CREATE VIRTUAL TABLE {table} USING fts5(
               text, unit_id UNINDEXED, tokenize = 'unicode61 remove_diacritics 2');"
        ))?;

        let tx = conn.unchecked_transaction()?;
        let mut fts_rows = 0usize;
        {
            let mut read = src.prepare("SELECT unit_id, text FROM texts ORDER BY unit_id")?;
            let mut insert = tx.prepare(&format!(
                "INSERT INTO {table} (rowid, text, unit_id) VALUES (?1, ?2, ?1)"
            ))?;
            let rows = read.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (unit_id, text) = row?;
                insert.execute(params![unit_id, fold_greek(&text)])?;
                fts_rows += 1;
            }
        }
        {
            let mut read = src
                .prepare("SELECT unit_id, idx, lemma, strongs FROM tokens ORDER BY unit_id, idx")?;
            let mut lemma_stmt = tx.prepare(
                "INSERT INTO token_lemma (witness_id, lemma, unit_id, idx) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let mut strongs_stmt = tx.prepare(
                "INSERT INTO token_strongs (witness_id, strongs, unit_id, idx) VALUES (?1, ?2, ?3, ?4)",
            )?;
            let rows = read.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })?;
            for row in rows {
                let (unit_id, idx, lemma, strongs) = row?;
                if let Some(lemma) = lemma.filter(|l| !l.is_empty()) {
                    lemma_stmt.execute(params![id, fold_greek(&lemma), unit_id, idx])?;
                    lemma_rows += 1;
                }
                if let Some(strongs) = strongs.filter(|s| !s.is_empty()) {
                    strongs_stmt.execute(params![id, strongs, unit_id, idx])?;
                    strongs_rows += 1;
                }
            }
        }
        tx.execute(
            "INSERT INTO index_meta (witness_id, fts_table, rows) VALUES (?1, ?2, ?3)",
            params![id, table, fts_rows as i64],
        )?;
        tx.commit()?;
        witnesses.push(IndexedWitness {
            witness: id,
            fts_rows,
        });
    }

    conn.pragma_update(None, "user_version", SHARD_SCHEMA_VERSION)?;
    conn.execute_batch(
        "CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO shard_meta (key, value) VALUES ('kind', 'index');",
    )?;
    conn.execute(
        "INSERT INTO shard_meta (key, value) VALUES ('schema_version', ?1)",
        params![SHARD_SCHEMA_VERSION.to_string()],
    )?;
    Ok(IndexReport {
        witnesses,
        lemma_rows,
        strongs_rows,
    })
}
