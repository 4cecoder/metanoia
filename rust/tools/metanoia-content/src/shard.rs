//! Volatility-split content shards (`docs/RUST_MIGRATION.md`, "Content packaging by
//! volatility"). A corpus v2 DB is split into one file per concern so each can be
//! rebuilt, updated or dropped on its own:
//!
//! - `core.db`: works, canon membership, units (canonical keys), versification
//!   (each witness's native reference per unit), alignments, provenance
//!   (`work_info`, `manuscripts`, `witness_sources`, `lineage`, `citations`),
//!   an empty `authors` table, and the witness registry (metadata, no text).
//! - `witness-<id>.db`: one witness's texts and tokens. Rows carry the unit id and
//!   the canonical key `(work, chapter, verse, sub)`, so cross-witness joins work
//!   without attaching core.
//! - `analysis.db`: empty placeholder tables for derived analysis.
//! - `index.db` ([`crate::index`]) and `lexicon-<id>.db` ([`crate::lexicon`]).
//!
//! Every shard sets `PRAGMA user_version = SHARD_SCHEMA_VERSION` and a `shard_meta`
//! table. The license gate lives in [`write_witness_shard`]: a witness whose
//! `ships` flag is 0 never gets a witness shard.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::corpus::{self, SCHEMA_VERSION};
use crate::error::{io_err, ContentError, Result};

// The shard layout, schema constants and the read-only `ShardSet` live in the data tier
// (`metanoia_db::corpus`); the content builder only writes shards with them.
pub use metanoia_db::corpus::{
    attach_index, attach_lexicon, attach_witness, lexicon_alias, lexicon_path, witness_alias,
    witness_path, ANALYSIS_DDL, ANALYSIS_FILE, CORE_DDL, CORE_FILE, INDEX_ALIAS, INDEX_FILE,
    LEXICON_PREFIX, WITNESS_DDL, WITNESS_PREFIX,
};
pub(crate) use metanoia_db::corpus::{list_db_files, shard_ids};

/// Runtime helper: core plus chosen shards attached by alias (see
/// [`metanoia_db::corpus::ShardSet`]).
#[derive(Debug)]
pub struct ShardSet;

impl ShardSet {
    /// Core plus every witness, the index and every lexicon present in `dir`.
    pub fn open(dir: &Path) -> Result<Connection> {
        Ok(metanoia_db::corpus::ShardSet::open(dir)?)
    }

    /// Core plus only the named witnesses (the cold-start set).
    pub fn open_with(dir: &Path, witnesses: &[&str]) -> Result<Connection> {
        Ok(metanoia_db::corpus::ShardSet::open_with(dir, witnesses)?)
    }
}

/// Schema version stamped into every shard (`PRAGMA user_version`).
pub const SHARD_SCHEMA_VERSION: u32 = SCHEMA_VERSION;

/// Filename prefix for non-redistributable local-only witness shards (`local-<id>.db`).
pub const LOCAL_PREFIX: &str = "local-";

/// Path of a local-only witness shard (`local-<id>.db`), never packed into layer packs.
pub fn local_witness_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{LOCAL_PREFIX}{id}.db"))
}

/// One file written by [`build_shards`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardFile {
    pub name: String,
    pub bytes: u64,
}

/// What [`build_shards`] wrote, and what the license gate kept out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardReport {
    pub files: Vec<ShardFile>,
    /// Witnesses with `ships = 0`: registry row only, no shard.
    pub refused: Vec<String>,
}

fn fresh(path: &Path) -> Result<Connection> {
    if path.exists() {
        std::fs::remove_file(path).map_err(io_err(path))?;
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
    }
    Ok(Connection::open(path)?)
}

/// Records what the shard is and stamps `user_version`.
fn stamp(conn: &Connection, kind: &str, id: Option<&str>) -> Result<()> {
    conn.execute_batch("CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")?;
    conn.execute(
        "INSERT INTO shard_meta (key, value) VALUES ('kind', ?1), ('schema_version', ?2)",
        params![kind, SHARD_SCHEMA_VERSION.to_string()],
    )?;
    if let Some(id) = id {
        conn.execute(
            "INSERT INTO shard_meta (key, value) VALUES ('id', ?1)",
            params![id],
        )?;
    }
    conn.pragma_update(None, "user_version", SHARD_SCHEMA_VERSION)?;
    Ok(())
}

/// Writes `core.db` from a corpus v2 DB (no text, no tokens).
pub fn write_core(corpus: &Path, out: &Path) -> Result<()> {
    let src = corpus::open_readonly(corpus)?;
    drop(src);
    let conn = fresh(out)?;
    conn.execute_batch(CORE_DDL)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        params![corpus.display().to_string()],
    )?;
    conn.execute_batch(
        "INSERT INTO works SELECT * FROM src.works ORDER BY id;
         INSERT INTO witnesses SELECT * FROM src.witnesses ORDER BY id;
         INSERT INTO units SELECT * FROM src.units ORDER BY id;
         INSERT INTO versification (witness_id, unit_id, native_ref)
           SELECT witness_id, unit_id, native_ref FROM src.texts ORDER BY witness_id, unit_id;
         INSERT INTO alignments SELECT * FROM src.alignments ORDER BY id;
         INSERT INTO work_info SELECT * FROM src.work_info ORDER BY work_id;
         INSERT INTO manuscripts SELECT * FROM src.manuscripts ORDER BY id;
         INSERT INTO witness_sources SELECT * FROM src.witness_sources;
         INSERT INTO lineage SELECT * FROM src.lineage;
         INSERT INTO citations SELECT * FROM src.citations ORDER BY id;
         DETACH DATABASE src;",
    )?;
    stamp(&conn, "core", None)
}

/// Writes `analysis.db` with empty placeholder tables.
pub fn write_analysis(out: &Path) -> Result<()> {
    let conn = fresh(out)?;
    conn.execute_batch(ANALYSIS_DDL)?;
    stamp(&conn, "analysis", None)
}

/// Writes `witness-<id>.db` (texts and tokens only).
///
/// Refuses a witness that is not in the registry ([`ContentError::UnknownWitness`])
/// or whose license does not ship ([`ContentError::LicenseRefused`]).
pub fn write_witness_shard(corpus: &Path, witness: &str, out_dir: &Path) -> Result<PathBuf> {
    let src = corpus::open_readonly(corpus)?;
    let ships: Option<i64> = src
        .query_row(
            "SELECT ships FROM witnesses WHERE id = ?1",
            params![witness],
            |r| r.get(0),
        )
        .optional()?;
    match ships {
        None => return Err(ContentError::UnknownWitness(witness.to_string())),
        Some(0) => return Err(ContentError::LicenseRefused(witness.to_string())),
        Some(_) => {}
    }
    drop(src);

    let path = witness_path(out_dir, witness);
    let conn = fresh(&path)?;
    conn.execute_batch(WITNESS_DDL)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        params![corpus.display().to_string()],
    )?;
    conn.execute(
        "INSERT INTO texts (unit_id, work, chapter, verse, sub, text, rtl)
         SELECT u.id, u.work, u.chapter, u.verse, u.sub, t.text, t.rtl
         FROM src.texts t JOIN src.units u ON u.id = t.unit_id
         WHERE t.witness_id = ?1 ORDER BY u.id",
        params![witness],
    )?;
    conn.execute(
        "INSERT INTO tokens (unit_id, idx, surface, lemma, morph, strongs, gloss)
         SELECT unit_id, idx, surface, lemma, morph, strongs, gloss
         FROM src.tokens WHERE witness_id = ?1 ORDER BY unit_id, idx",
        params![witness],
    )?;
    conn.execute_batch("DETACH DATABASE src;")?;
    stamp(&conn, "witness", Some(witness))?;
    Ok(path)
}

/// Writes `local-<id>.db` for a non-redistributable witness (`local_only = true`).
///
/// Unlike [`write_witness_shard`], this allows `ships = 0` witnesses, stamps
/// `local_only = true` in `shard_meta`, and uses the `local-` prefix so
/// `layer_pack::build_packs` never includes it in any redistributable pack.
pub fn write_local_witness_shard(corpus: &Path, witness: &str, out_dir: &Path) -> Result<PathBuf> {
    let src = corpus::open_readonly(corpus)?;
    let exists: Option<i64> = src
        .query_row(
            "SELECT ships FROM witnesses WHERE id = ?1",
            params![witness],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(ContentError::UnknownWitness(witness.to_string()));
    }
    drop(src);

    let path = local_witness_path(out_dir, witness);
    let conn = fresh(&path)?;
    conn.execute_batch(WITNESS_DDL)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        params![corpus.display().to_string()],
    )?;
    conn.execute(
        "INSERT INTO texts (unit_id, work, chapter, verse, sub, text, rtl)
         SELECT u.id, u.work, u.chapter, u.verse, u.sub, t.text, t.rtl
         FROM src.texts t JOIN src.units u ON u.id = t.unit_id
         WHERE t.witness_id = ?1 ORDER BY u.id",
        params![witness],
    )?;
    conn.execute(
        "INSERT INTO tokens (unit_id, idx, surface, lemma, morph, strongs, gloss)
         SELECT unit_id, idx, surface, lemma, morph, strongs, gloss
         FROM src.tokens WHERE witness_id = ?1 ORDER BY unit_id, idx",
        params![witness],
    )?;
    conn.execute_batch("DETACH DATABASE src;")?;
    stamp(&conn, "local_witness", Some(witness))?;
    conn.execute(
        "INSERT INTO shard_meta (key, value) VALUES ('local_only', 'true'), ('ships', '0')",
        [],
    )?;
    Ok(path)
}

/// Witness ids in the corpus registry, with their `ships` flag.
fn registry(corpus: &Path) -> Result<Vec<(String, bool)>> {
    let conn = corpus::open_readonly(corpus)?;
    let mut stmt = conn.prepare("SELECT id, ships FROM witnesses ORDER BY id")?;
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? == 1))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Removes `witness-*.db` files that no longer correspond to a witness to write.
fn remove_stale_witnesses(dir: &Path, keep: &[String]) -> Result<()> {
    for id in shard_ids(dir, WITNESS_PREFIX)? {
        if !keep.contains(&id) {
            let path = witness_path(dir, &id);
            std::fs::remove_file(&path).map_err(io_err(&path))?;
        }
    }
    Ok(())
}

/// Builds every shard for `corpus` into `out` (created if missing): `core.db`,
/// `analysis.db`, one `witness-<id>.db` per shipping witness, and `index.db`.
/// Non-shipping witnesses are listed in the report and get no shard.
pub fn build_shards(corpus: &Path, out: &Path) -> Result<ShardReport> {
    std::fs::create_dir_all(out).map_err(io_err(out))?;
    let witnesses = registry(corpus)?;
    let shipping: Vec<String> = witnesses
        .iter()
        .filter(|(_, ships)| *ships)
        .map(|(id, _)| id.clone())
        .collect();
    remove_stale_witnesses(out, &shipping)?;

    write_core(corpus, &out.join(CORE_FILE))?;
    write_analysis(&out.join(ANALYSIS_FILE))?;
    let mut refused = Vec::new();
    for (id, ships) in &witnesses {
        if *ships {
            write_witness_shard(corpus, id, out)?;
        } else {
            refused.push(id.clone());
        }
    }
    crate::index::build_index(out, &out.join(INDEX_FILE))?;

    let mut files = Vec::new();
    for name in list_db_files(out)? {
        let bytes = std::fs::metadata(out.join(&name))
            .map_err(io_err(out))?
            .len();
        files.push(ShardFile { name, bytes });
    }
    Ok(ShardReport { files, refused })
}
