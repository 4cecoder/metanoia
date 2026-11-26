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

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::corpus::{self, SCHEMA_VERSION};
use crate::error::{io_err, ContentError, Result};

/// Schema version stamped into every shard (`PRAGMA user_version`).
pub const SHARD_SCHEMA_VERSION: u32 = SCHEMA_VERSION;
pub const CORE_FILE: &str = "core.db";
pub const ANALYSIS_FILE: &str = "analysis.db";
pub const INDEX_FILE: &str = "index.db";
pub const WITNESS_PREFIX: &str = "witness-";
pub const LEXICON_PREFIX: &str = "lexicon-";
/// Schema name of the attached index shard.
pub const INDEX_ALIAS: &str = "idx";

const CORE_DDL: &str = "
CREATE TABLE works (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  grp TEXT NOT NULL,
  canons TEXT NOT NULL
);
CREATE TABLE witnesses (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  language TEXT NOT NULL,
  script TEXT NOT NULL,
  edition TEXT NOT NULL,
  source_url TEXT NOT NULL,
  license TEXT NOT NULL,
  attribution TEXT NOT NULL,
  ships INTEGER NOT NULL
);
CREATE TABLE units (
  id INTEGER PRIMARY KEY,
  work TEXT NOT NULL REFERENCES works(id),
  chapter INTEGER NOT NULL,
  verse INTEGER NOT NULL,
  sub TEXT NOT NULL DEFAULT '',
  UNIQUE (work, chapter, verse, sub)
);
CREATE TABLE versification (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  unit_id INTEGER NOT NULL REFERENCES units(id),
  native_ref TEXT NOT NULL,
  PRIMARY KEY (witness_id, unit_id)
);
CREATE INDEX idx_versification_native ON versification (witness_id, native_ref);
CREATE TABLE alignments (
  id INTEGER PRIMARY KEY,
  from_unit INTEGER NOT NULL REFERENCES units(id),
  to_unit INTEGER NOT NULL REFERENCES units(id),
  kind TEXT NOT NULL
);
CREATE TABLE work_info (
  work_id TEXT PRIMARY KEY REFERENCES works(id),
  original_languages TEXT,
  date_range TEXT,
  place TEXT,
  tradition TEXT,
  genre TEXT,
  canon_status TEXT,
  descriptor TEXT
);
CREATE TABLE authors (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  date_range TEXT,
  notes TEXT
);
CREATE TABLE manuscripts (
  id TEXT PRIMARY KEY,
  siglum TEXT NOT NULL,
  name TEXT NOT NULL,
  language TEXT,
  date_range TEXT,
  location TEXT,
  contents TEXT
);
CREATE TABLE witness_sources (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  manuscript_id TEXT NOT NULL REFERENCES manuscripts(id),
  work TEXT NOT NULL REFERENCES works(id),
  from_chapter INTEGER NOT NULL,
  from_verse INTEGER NOT NULL,
  to_chapter INTEGER NOT NULL,
  to_verse INTEGER NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('base', 'filler', 'collated', 'apparatus'))
);
CREATE TABLE lineage (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  derived_from TEXT NOT NULL,
  translator TEXT,
  year INTEGER,
  method TEXT NOT NULL CHECK (method IN
    ('translation', 'revision', 'critical edition', 'transcription', 'modernization'))
);
CREATE TABLE citations (
  id INTEGER PRIMARY KEY,
  subject_table TEXT NOT NULL,
  subject_id TEXT NOT NULL,
  field TEXT NOT NULL,
  source TEXT NOT NULL,
  url TEXT
);
";

const WITNESS_DDL: &str = "
CREATE TABLE texts (
  unit_id INTEGER PRIMARY KEY,
  work TEXT NOT NULL,
  chapter INTEGER NOT NULL,
  verse INTEGER NOT NULL,
  sub TEXT NOT NULL DEFAULT '',
  text TEXT NOT NULL,
  rtl INTEGER NOT NULL DEFAULT 0,
  UNIQUE (work, chapter, verse, sub)
);
CREATE TABLE tokens (
  id INTEGER PRIMARY KEY,
  unit_id INTEGER NOT NULL,
  idx INTEGER NOT NULL,
  surface TEXT NOT NULL,
  lemma TEXT,
  morph TEXT,
  strongs TEXT,
  gloss TEXT,
  UNIQUE (unit_id, idx)
);
";

/// Placeholder analysis tables. Filled by the analysis pipeline later.
const ANALYSIS_DDL: &str = "
CREATE TABLE citations_of_scripture (
  id INTEGER PRIMARY KEY,
  author_id TEXT NOT NULL,
  work TEXT NOT NULL,
  chapter INTEGER NOT NULL,
  verse INTEGER NOT NULL,
  locator TEXT,
  note TEXT
);
CREATE TABLE variants (
  id INTEGER PRIMARY KEY,
  unit_id INTEGER NOT NULL,
  witness_a TEXT NOT NULL,
  witness_b TEXT NOT NULL,
  kind TEXT NOT NULL,
  note TEXT
);
CREATE TABLE timeline (
  id INTEGER PRIMARY KEY,
  work_id TEXT NOT NULL,
  year_from INTEGER,
  year_to INTEGER,
  event TEXT NOT NULL,
  source TEXT
);
";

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

/// Path of `witness-<id>.db` inside `dir`.
pub fn witness_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{WITNESS_PREFIX}{id}.db"))
}

/// Path of `lexicon-<id>.db` inside `dir`.
pub fn lexicon_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{LEXICON_PREFIX}{id}.db"))
}

/// Attach alias for a witness shard: `w_` plus the id with non-alphanumerics as `_`.
pub fn witness_alias(id: &str) -> String {
    format!("w_{}", sanitize(id))
}

/// Attach alias for a lexicon shard: `lex_` plus the id with non-alphanumerics as `_`.
pub fn lexicon_alias(id: &str) -> String {
    format!("lex_{}", sanitize(id))
}

pub(crate) fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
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

/// Opens a shard read-only and checks its schema version.
pub(crate) fn open_shard(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err(ContentError::ShardNotFound(path.display().to_string()));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != i64::from(SHARD_SCHEMA_VERSION) {
        return Err(ContentError::InvalidShard {
            path: path.display().to_string(),
            message: format!("schema version {version}, expected {SHARD_SCHEMA_VERSION}"),
        });
    }
    Ok(conn)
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

/// `*.db` file names in `dir`, sorted.
pub(crate) fn list_db_files(dir: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io_err(dir))? {
        let entry = entry.map_err(io_err(dir))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".db") && entry.path().is_file() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Ids of the `<prefix><id>.db` files in `dir`, sorted.
pub(crate) fn shard_ids(dir: &Path, prefix: &str) -> Result<Vec<String>> {
    Ok(list_db_files(dir)?
        .into_iter()
        .filter_map(|name| {
            name.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(".db"))
                .map(str::to_string)
        })
        .collect())
}

/// Runtime helper: a connection with core and the chosen shards attached by alias.
///
/// Cold start opens only `core.db` (read-only) plus whatever the caller asks for:
/// [`ShardSet::open_with`] attaches the named witnesses, and the `attach_*` helpers
/// add the index or a lexicon on demand. Every attached shard must carry the current
/// `user_version`.
///
/// Cross-shard queries join on the canonical key `(work, chapter, verse, sub)`, e.g.
/// `FROM w_grc_rp2018.texts g JOIN w_eng_web.texts w ON w.work = g.work AND
/// w.chapter = g.chapter AND w.verse = g.verse AND w.sub = g.sub`. Core is `main`,
/// so native references come from `main.versification`.
#[derive(Debug)]
pub struct ShardSet;

impl ShardSet {
    /// Core plus every witness, the index and every lexicon present in `dir`.
    pub fn open(dir: &Path) -> Result<Connection> {
        let conn = open_core(dir)?;
        for id in shard_ids(dir, WITNESS_PREFIX)? {
            attach_witness(&conn, dir, &id)?;
        }
        if dir.join(INDEX_FILE).is_file() {
            attach_index(&conn, dir)?;
        }
        for id in shard_ids(dir, LEXICON_PREFIX)? {
            attach_lexicon(&conn, dir, &id)?;
        }
        Ok(conn)
    }

    /// Core plus only the named witnesses (the cold-start set).
    pub fn open_with(dir: &Path, witnesses: &[&str]) -> Result<Connection> {
        let conn = open_core(dir)?;
        for id in witnesses {
            attach_witness(&conn, dir, id)?;
        }
        Ok(conn)
    }
}

fn open_core(dir: &Path) -> Result<Connection> {
    let path = dir.join(CORE_FILE);
    if !path.is_file() {
        return Err(ContentError::ShardNotFound(path.display().to_string()));
    }
    // Opening the file (and checking the version) is all that happens here.
    drop(open_shard(&path)?);
    Ok(Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

/// Attaches `witness-<id>.db` under [`witness_alias`].
pub fn attach_witness(conn: &Connection, dir: &Path, id: &str) -> Result<()> {
    attach_shard(conn, &witness_path(dir, id), &witness_alias(id))
}

/// Attaches `index.db` as [`INDEX_ALIAS`].
pub fn attach_index(conn: &Connection, dir: &Path) -> Result<()> {
    attach_shard(conn, &dir.join(INDEX_FILE), INDEX_ALIAS)
}

/// Attaches `lexicon-<id>.db` under [`lexicon_alias`].
pub fn attach_lexicon(conn: &Connection, dir: &Path, id: &str) -> Result<()> {
    attach_shard(conn, &lexicon_path(dir, id), &lexicon_alias(id))
}

/// `alias` is always built by [`sanitize`] or is a constant, so it is safe to splice.
fn attach_shard(conn: &Connection, path: &Path, alias: &str) -> Result<()> {
    if !path.is_file() {
        return Err(ContentError::ShardNotFound(path.display().to_string()));
    }
    debug_assert!(alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    conn.execute(
        &format!("ATTACH DATABASE ?1 AS {alias}"),
        params![path.display().to_string()],
    )?;
    let version: i64 = conn.query_row(&format!("PRAGMA {alias}.user_version"), [], |r| r.get(0))?;
    if version != i64::from(SHARD_SCHEMA_VERSION) {
        conn.execute_batch(&format!("DETACH DATABASE {alias}"))?;
        return Err(ContentError::InvalidShard {
            path: path.display().to_string(),
            message: format!("schema version {version}, expected {SHARD_SCHEMA_VERSION}"),
        });
    }
    Ok(())
}
