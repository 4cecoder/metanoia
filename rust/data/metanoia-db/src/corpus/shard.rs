//! Shard layout (file names, schema constants, DDL) and the read-only [`ShardSet`]
//! opener. The content builder (`metanoia-content`) writes shards with these
//! constants; the runtime reads them through [`ShardSet`] and [`super::Corpus`].

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags};

use super::CorpusError;

/// Schema version stamped into every shard (`PRAGMA user_version`).
pub const SHARD_SCHEMA_VERSION: u32 = 2;
pub const CORE_FILE: &str = "core.db";
pub const ANALYSIS_FILE: &str = "analysis.db";
pub const INDEX_FILE: &str = "index.db";
pub const WITNESS_PREFIX: &str = "witness-";
pub const LEXICON_PREFIX: &str = "lexicon-";
/// Schema name of the attached index shard.
pub const INDEX_ALIAS: &str = "idx";

pub const CORE_DDL: &str = "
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

pub const WITNESS_DDL: &str = "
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
pub const ANALYSIS_DDL: &str = "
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

pub const INDEX_DDL: &str = "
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

pub const LEXICON_DDL: &str = "
CREATE TABLE entries (
  strongs TEXT PRIMARY KEY,
  lemma TEXT,
  translit TEXT,
  derivation TEXT,
  strongs_def TEXT,
  kjv_def TEXT
);
CREATE TABLE lexicon_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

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

/// FTS table name for a witness inside `index.db`.
pub fn fts_table(witness: &str) -> String {
    format!("fts_{}", sanitize(witness))
}

pub fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// `*.db` file names in `dir`, sorted.
pub fn list_db_files(dir: &Path) -> Result<Vec<String>, CorpusError> {
    let mut names = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|source| CorpusError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| CorpusError::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".db") && entry.path().is_file() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Ids of the `<prefix><id>.db` files in `dir`, sorted.
pub fn shard_ids(dir: &Path, prefix: &str) -> Result<Vec<String>, CorpusError> {
    Ok(list_db_files(dir)?
        .into_iter()
        .filter_map(|name| {
            name.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(".db"))
                .map(str::to_string)
        })
        .collect())
}

/// Opens a shard read-only and checks its schema version.
pub fn open_shard(path: &Path) -> Result<Connection, CorpusError> {
    if !path.is_file() {
        return Err(CorpusError::ShardNotFound(path.display().to_string()));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != i64::from(SHARD_SCHEMA_VERSION) {
        return Err(CorpusError::InvalidShard {
            path: path.display().to_string(),
            message: format!("schema version {version}, expected {SHARD_SCHEMA_VERSION}"),
        });
    }
    Ok(conn)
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
    pub fn open(dir: &Path) -> Result<Connection, CorpusError> {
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
    pub fn open_with(dir: &Path, witnesses: &[&str]) -> Result<Connection, CorpusError> {
        let conn = open_core(dir)?;
        for id in witnesses {
            attach_witness(&conn, dir, id)?;
        }
        Ok(conn)
    }
}

fn open_core(dir: &Path) -> Result<Connection, CorpusError> {
    let path = dir.join(CORE_FILE);
    if !path.is_file() {
        return Err(CorpusError::ShardNotFound(path.display().to_string()));
    }
    // Opening the file (and checking the version) is all that happens here.
    drop(open_shard(&path)?);
    Ok(Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

/// Attaches `witness-<id>.db` under [`witness_alias`].
pub fn attach_witness(conn: &Connection, dir: &Path, id: &str) -> Result<(), CorpusError> {
    attach_shard(conn, &witness_path(dir, id), &witness_alias(id))
}

/// Attaches `index.db` as [`INDEX_ALIAS`].
pub fn attach_index(conn: &Connection, dir: &Path) -> Result<(), CorpusError> {
    attach_shard(conn, &dir.join(INDEX_FILE), INDEX_ALIAS)
}

/// Attaches `lexicon-<id>.db` under [`lexicon_alias`].
pub fn attach_lexicon(conn: &Connection, dir: &Path, id: &str) -> Result<(), CorpusError> {
    attach_shard(conn, &lexicon_path(dir, id), &lexicon_alias(id))
}

/// `alias` is always built by [`sanitize`] or is a constant, so it is safe to splice.
fn attach_shard(conn: &Connection, path: &Path, alias: &str) -> Result<(), CorpusError> {
    if !path.is_file() {
        return Err(CorpusError::ShardNotFound(path.display().to_string()));
    }
    debug_assert!(alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
    conn.execute(
        &format!("ATTACH DATABASE ?1 AS {alias}"),
        params![path.display().to_string()],
    )?;
    let version: i64 = conn.query_row(&format!("PRAGMA {alias}.user_version"), [], |r| r.get(0))?;
    if version != i64::from(SHARD_SCHEMA_VERSION) {
        conn.execute_batch(&format!("DETACH DATABASE {alias}"))?;
        return Err(CorpusError::InvalidShard {
            path: path.display().to_string(),
            message: format!("schema version {version}, expected {SHARD_SCHEMA_VERSION}"),
        });
    }
    Ok(())
}
