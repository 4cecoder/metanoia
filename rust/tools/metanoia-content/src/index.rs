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
use crate::shard::{self, sanitize, SHARD_SCHEMA_VERSION};

const INDEX_DDL: &str = "
CREATE TABLE index_meta (
  witness_id TEXT PRIMARY KEY,
  fts_table TEXT NOT NULL,
  rows INTEGER NOT NULL
);
CREATE TABLE token_lemma (
  witness_id TEXT NOT NULL,
  lemma TEXT NOT NULL,
  unit_id INTEGER NOT NULL,
  idx INTEGER NOT NULL
);
CREATE INDEX idx_token_lemma ON token_lemma (witness_id, lemma);
CREATE TABLE token_strongs (
  witness_id TEXT NOT NULL,
  strongs TEXT NOT NULL,
  unit_id INTEGER NOT NULL,
  idx INTEGER NOT NULL
);
CREATE INDEX idx_token_strongs ON token_strongs (witness_id, strongs);
";

/// FTS table name for a witness.
pub fn fts_table(witness: &str) -> String {
    format!("fts_{}", sanitize(witness))
}

/// Precomposed Greek letters (tonos, breathings, polytonic) and their base capital or
/// small letter, sorted by code point. Generated from the Unicode NFD decomposition
/// of U+0370..U+03FF and U+1F00..U+1FFF. unicode61 does not strip Greek accents, so
/// the index needs this table.
const GREEK_BASE: &[(u32, u32)] = &[
    (0x0386, 0x0391),
    (0x0388, 0x0395),
    (0x0389, 0x0397),
    (0x038A, 0x0399),
    (0x038C, 0x039F),
    (0x038E, 0x03A5),
    (0x038F, 0x03A9),
    (0x0390, 0x03B9),
    (0x03AA, 0x0399),
    (0x03AB, 0x03A5),
    (0x03AC, 0x03B1),
    (0x03AD, 0x03B5),
    (0x03AE, 0x03B7),
    (0x03AF, 0x03B9),
    (0x03B0, 0x03C5),
    (0x03CA, 0x03B9),
    (0x03CB, 0x03C5),
    (0x03CC, 0x03BF),
    (0x03CD, 0x03C5),
    (0x03CE, 0x03C9),
    (0x1F00, 0x03B1),
    (0x1F01, 0x03B1),
    (0x1F02, 0x03B1),
    (0x1F03, 0x03B1),
    (0x1F04, 0x03B1),
    (0x1F05, 0x03B1),
    (0x1F06, 0x03B1),
    (0x1F07, 0x03B1),
    (0x1F08, 0x0391),
    (0x1F09, 0x0391),
    (0x1F0A, 0x0391),
    (0x1F0B, 0x0391),
    (0x1F0C, 0x0391),
    (0x1F0D, 0x0391),
    (0x1F0E, 0x0391),
    (0x1F0F, 0x0391),
    (0x1F10, 0x03B5),
    (0x1F11, 0x03B5),
    (0x1F12, 0x03B5),
    (0x1F13, 0x03B5),
    (0x1F14, 0x03B5),
    (0x1F15, 0x03B5),
    (0x1F18, 0x0395),
    (0x1F19, 0x0395),
    (0x1F1A, 0x0395),
    (0x1F1B, 0x0395),
    (0x1F1C, 0x0395),
    (0x1F1D, 0x0395),
    (0x1F20, 0x03B7),
    (0x1F21, 0x03B7),
    (0x1F22, 0x03B7),
    (0x1F23, 0x03B7),
    (0x1F24, 0x03B7),
    (0x1F25, 0x03B7),
    (0x1F26, 0x03B7),
    (0x1F27, 0x03B7),
    (0x1F28, 0x0397),
    (0x1F29, 0x0397),
    (0x1F2A, 0x0397),
    (0x1F2B, 0x0397),
    (0x1F2C, 0x0397),
    (0x1F2D, 0x0397),
    (0x1F2E, 0x0397),
    (0x1F2F, 0x0397),
    (0x1F30, 0x03B9),
    (0x1F31, 0x03B9),
    (0x1F32, 0x03B9),
    (0x1F33, 0x03B9),
    (0x1F34, 0x03B9),
    (0x1F35, 0x03B9),
    (0x1F36, 0x03B9),
    (0x1F37, 0x03B9),
    (0x1F38, 0x0399),
    (0x1F39, 0x0399),
    (0x1F3A, 0x0399),
    (0x1F3B, 0x0399),
    (0x1F3C, 0x0399),
    (0x1F3D, 0x0399),
    (0x1F3E, 0x0399),
    (0x1F3F, 0x0399),
    (0x1F40, 0x03BF),
    (0x1F41, 0x03BF),
    (0x1F42, 0x03BF),
    (0x1F43, 0x03BF),
    (0x1F44, 0x03BF),
    (0x1F45, 0x03BF),
    (0x1F48, 0x039F),
    (0x1F49, 0x039F),
    (0x1F4A, 0x039F),
    (0x1F4B, 0x039F),
    (0x1F4C, 0x039F),
    (0x1F4D, 0x039F),
    (0x1F50, 0x03C5),
    (0x1F51, 0x03C5),
    (0x1F52, 0x03C5),
    (0x1F53, 0x03C5),
    (0x1F54, 0x03C5),
    (0x1F55, 0x03C5),
    (0x1F56, 0x03C5),
    (0x1F57, 0x03C5),
    (0x1F59, 0x03A5),
    (0x1F5B, 0x03A5),
    (0x1F5D, 0x03A5),
    (0x1F5F, 0x03A5),
    (0x1F60, 0x03C9),
    (0x1F61, 0x03C9),
    (0x1F62, 0x03C9),
    (0x1F63, 0x03C9),
    (0x1F64, 0x03C9),
    (0x1F65, 0x03C9),
    (0x1F66, 0x03C9),
    (0x1F67, 0x03C9),
    (0x1F68, 0x03A9),
    (0x1F69, 0x03A9),
    (0x1F6A, 0x03A9),
    (0x1F6B, 0x03A9),
    (0x1F6C, 0x03A9),
    (0x1F6D, 0x03A9),
    (0x1F6E, 0x03A9),
    (0x1F6F, 0x03A9),
    (0x1F70, 0x03B1),
    (0x1F71, 0x03B1),
    (0x1F72, 0x03B5),
    (0x1F73, 0x03B5),
    (0x1F74, 0x03B7),
    (0x1F75, 0x03B7),
    (0x1F76, 0x03B9),
    (0x1F77, 0x03B9),
    (0x1F78, 0x03BF),
    (0x1F79, 0x03BF),
    (0x1F7A, 0x03C5),
    (0x1F7B, 0x03C5),
    (0x1F7C, 0x03C9),
    (0x1F7D, 0x03C9),
    (0x1F80, 0x03B1),
    (0x1F81, 0x03B1),
    (0x1F82, 0x03B1),
    (0x1F83, 0x03B1),
    (0x1F84, 0x03B1),
    (0x1F85, 0x03B1),
    (0x1F86, 0x03B1),
    (0x1F87, 0x03B1),
    (0x1F88, 0x0391),
    (0x1F89, 0x0391),
    (0x1F8A, 0x0391),
    (0x1F8B, 0x0391),
    (0x1F8C, 0x0391),
    (0x1F8D, 0x0391),
    (0x1F8E, 0x0391),
    (0x1F8F, 0x0391),
    (0x1F90, 0x03B7),
    (0x1F91, 0x03B7),
    (0x1F92, 0x03B7),
    (0x1F93, 0x03B7),
    (0x1F94, 0x03B7),
    (0x1F95, 0x03B7),
    (0x1F96, 0x03B7),
    (0x1F97, 0x03B7),
    (0x1F98, 0x0397),
    (0x1F99, 0x0397),
    (0x1F9A, 0x0397),
    (0x1F9B, 0x0397),
    (0x1F9C, 0x0397),
    (0x1F9D, 0x0397),
    (0x1F9E, 0x0397),
    (0x1F9F, 0x0397),
    (0x1FA0, 0x03C9),
    (0x1FA1, 0x03C9),
    (0x1FA2, 0x03C9),
    (0x1FA3, 0x03C9),
    (0x1FA4, 0x03C9),
    (0x1FA5, 0x03C9),
    (0x1FA6, 0x03C9),
    (0x1FA7, 0x03C9),
    (0x1FA8, 0x03A9),
    (0x1FA9, 0x03A9),
    (0x1FAA, 0x03A9),
    (0x1FAB, 0x03A9),
    (0x1FAC, 0x03A9),
    (0x1FAD, 0x03A9),
    (0x1FAE, 0x03A9),
    (0x1FAF, 0x03A9),
    (0x1FB0, 0x03B1),
    (0x1FB1, 0x03B1),
    (0x1FB2, 0x03B1),
    (0x1FB3, 0x03B1),
    (0x1FB4, 0x03B1),
    (0x1FB6, 0x03B1),
    (0x1FB7, 0x03B1),
    (0x1FB8, 0x0391),
    (0x1FB9, 0x0391),
    (0x1FBA, 0x0391),
    (0x1FBB, 0x0391),
    (0x1FBC, 0x0391),
    (0x1FBE, 0x03B9),
    (0x1FC2, 0x03B7),
    (0x1FC3, 0x03B7),
    (0x1FC4, 0x03B7),
    (0x1FC6, 0x03B7),
    (0x1FC7, 0x03B7),
    (0x1FC8, 0x0395),
    (0x1FC9, 0x0395),
    (0x1FCA, 0x0397),
    (0x1FCB, 0x0397),
    (0x1FCC, 0x0397),
    (0x1FD0, 0x03B9),
    (0x1FD1, 0x03B9),
    (0x1FD2, 0x03B9),
    (0x1FD3, 0x03B9),
    (0x1FD6, 0x03B9),
    (0x1FD7, 0x03B9),
    (0x1FD8, 0x0399),
    (0x1FD9, 0x0399),
    (0x1FDA, 0x0399),
    (0x1FDB, 0x0399),
    (0x1FE0, 0x03C5),
    (0x1FE1, 0x03C5),
    (0x1FE2, 0x03C5),
    (0x1FE3, 0x03C5),
    (0x1FE4, 0x03C1),
    (0x1FE5, 0x03C1),
    (0x1FE6, 0x03C5),
    (0x1FE7, 0x03C5),
    (0x1FE8, 0x03A5),
    (0x1FE9, 0x03A5),
    (0x1FEA, 0x03A5),
    (0x1FEB, 0x03A5),
    (0x1FEC, 0x03A1),
    (0x1FF2, 0x03C9),
    (0x1FF3, 0x03C9),
    (0x1FF4, 0x03C9),
    (0x1FF6, 0x03C9),
    (0x1FF7, 0x03C9),
    (0x1FF8, 0x039F),
    (0x1FF9, 0x039F),
    (0x1FFA, 0x03A9),
    (0x1FFB, 0x03A9),
    (0x1FFC, 0x03A9),
];

fn greek_base(c: char) -> char {
    let cp = c as u32;
    match GREEK_BASE.binary_search_by_key(&cp, |&(from, _)| from) {
        Ok(i) => char::from_u32(GREEK_BASE[i].1).unwrap_or(c),
        Err(_) => c,
    }
}

/// Folds Greek text for matching: drops combining marks (U+0300..U+036F), maps
/// precomposed accented letters to their base letter, maps final sigma (U+03C2) and
/// lunate sigma (U+03F2) to sigma, then lowercases. Query terms must go through the
/// same function.
pub fn fold_greek(input: &str) -> String {
    input
        .chars()
        .filter(|c| !('\u{0300}'..='\u{036F}').contains(c))
        .map(greek_base)
        // Per-char lowercasing: str::to_lowercase would apply final-sigma context.
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ς' | 'ϲ' => 'σ',
            other => other,
        })
        .collect()
}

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
        let src = shard::open_shard(&shard::witness_path(shard_dir, &id))?;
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

#[cfg(test)]
mod tests {
    use super::fold_greek;

    #[test]
    fn fold_greek_drops_accents_and_unifies_sigma() {
        // Decomposed input: combining acute on the omicron, final sigma.
        assert_eq!(fold_greek("λο\u{0301}γος"), "λογοσ");
        assert_eq!(fold_greek("ΛΟΓΟΣ"), "λογοσ");
        assert_eq!(fold_greek("\u{03F2}"), "σ");
        // Precomposed tonos and polytonic forms fold to the same word.
        assert_eq!(fold_greek("λόγος"), "λογοσ");
        assert_eq!(fold_greek("ἀρχῇ"), "αρχη");
    }
}
