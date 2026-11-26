//! Content schema v2: the multi-witness corpus (`docs/RUST_MIGRATION.md`,
//! "Multi-witness corpus" and "Provenance"). One unit per canonical key
//! (work, chapter, verse, sub-verse); each witness supplies text and optional
//! word tokens for those units, keeping its own native reference.
//!
//! The license gate lives here: a witness ships only when its license is an
//! open one (see [`license_ships`]). Export to a pack copies shipping witnesses only.

use std::path::Path;

use metanoia_core::canon;
use rusqlite::{params, Connection, OpenFlags};

use crate::error::{io_err, ContentError, Result};

pub const SCHEMA_VERSION: u32 = 2;

pub const DDL_V2: &str = "
CREATE TABLE IF NOT EXISTS schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS works (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  grp TEXT NOT NULL,
  canons TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS witnesses (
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
CREATE TABLE IF NOT EXISTS units (
  id INTEGER PRIMARY KEY,
  work TEXT NOT NULL REFERENCES works(id),
  chapter INTEGER NOT NULL,
  verse INTEGER NOT NULL,
  sub TEXT NOT NULL DEFAULT '',
  UNIQUE (work, chapter, verse, sub)
);
CREATE TABLE IF NOT EXISTS texts (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  unit_id INTEGER NOT NULL REFERENCES units(id),
  native_ref TEXT NOT NULL,
  text TEXT NOT NULL,
  rtl INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (witness_id, unit_id)
);
CREATE TABLE IF NOT EXISTS tokens (
  id INTEGER PRIMARY KEY,
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  unit_id INTEGER NOT NULL REFERENCES units(id),
  idx INTEGER NOT NULL,
  surface TEXT NOT NULL,
  lemma TEXT,
  morph TEXT,
  strongs TEXT,
  gloss TEXT,
  UNIQUE (witness_id, unit_id, idx)
);
CREATE TABLE IF NOT EXISTS alignments (
  id INTEGER PRIMARY KEY,
  from_unit INTEGER NOT NULL REFERENCES units(id),
  to_unit INTEGER NOT NULL REFERENCES units(id),
  kind TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS work_info (
  work_id TEXT PRIMARY KEY REFERENCES works(id),
  original_languages TEXT,
  date_range TEXT,
  place TEXT,
  tradition TEXT,
  genre TEXT,
  canon_status TEXT,
  descriptor TEXT
);
CREATE TABLE IF NOT EXISTS manuscripts (
  id TEXT PRIMARY KEY,
  siglum TEXT NOT NULL,
  name TEXT NOT NULL,
  language TEXT,
  date_range TEXT,
  location TEXT,
  contents TEXT
);
CREATE TABLE IF NOT EXISTS witness_sources (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  manuscript_id TEXT NOT NULL REFERENCES manuscripts(id),
  work TEXT NOT NULL REFERENCES works(id),
  from_chapter INTEGER NOT NULL,
  from_verse INTEGER NOT NULL,
  to_chapter INTEGER NOT NULL,
  to_verse INTEGER NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('base', 'filler', 'collated', 'apparatus'))
);
CREATE TABLE IF NOT EXISTS lineage (
  witness_id TEXT NOT NULL REFERENCES witnesses(id),
  derived_from TEXT NOT NULL,
  translator TEXT,
  year INTEGER,
  method TEXT NOT NULL CHECK (method IN
    ('translation', 'revision', 'critical edition', 'transcription', 'modernization'))
);
CREATE TABLE IF NOT EXISTS citations (
  id INTEGER PRIMARY KEY,
  subject_table TEXT NOT NULL,
  subject_id TEXT NOT NULL,
  field TEXT NOT NULL,
  source TEXT NOT NULL,
  url TEXT
);
CREATE INDEX IF NOT EXISTS idx_texts_unit ON texts (unit_id);
CREATE INDEX IF NOT EXISTS idx_tokens_witness_unit ON tokens (witness_id, unit_id);
";

/// Open licenses. Anything with an NC or ND term, or not recognised, does not ship.
/// CC BY-SA ships (its share-alike notice travels with the pack).
pub fn license_ships(license: &str) -> bool {
    let upper = license.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.iter().any(|t| *t == "NC" || *t == "ND") {
        return false;
    }
    upper.starts_with("PD")
        || upper.starts_with("PUBLIC DOMAIN")
        || upper.starts_with("CC0")
        || upper.starts_with("CC-BY")
        || upper.starts_with("CC BY")
}

/// Scripts written right to left; texts in these get `rtl = 1`.
const RTL_SCRIPTS: &[&str] = &["Hebr", "Arab", "Syrc", "Thaa", "Nkoo", "Samr", "Adlm"];

/// Create every v2 table, seed `works` from the canon table and record the schema version.
pub fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(DDL_V2)?;
    conn.execute(
        "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('schema_version', ?1)",
        params![SCHEMA_VERSION.to_string()],
    )?;
    for book in canon::books() {
        let canons: Vec<String> = book.canons.iter().map(|c| format!("{c:?}")).collect();
        conn.execute(
            "INSERT OR REPLACE INTO works (id, title, grp, canons) VALUES (?1, ?2, ?3, ?4)",
            params![
                book.name,
                book.display_name(),
                format!("{:?}", book.section),
                canons.join(",")
            ],
        )?;
    }
    Ok(())
}

/// Open (creating parent dirs) a writable v2 corpus DB with the schema in place.
pub fn open_v2(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
    }
    let conn = Connection::open(path)?;
    create_tables(&conn)?;
    Ok(conn)
}

/// Identity and license of one witness (the row in `witnesses`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessSpec {
    pub id: String,
    pub name: String,
    pub language: String,
    pub script: String,
    pub edition: String,
    pub source_url: String,
    pub license: String,
    pub attribution: String,
}

/// One word of a witness's text, with whatever annotation its source gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub surface: String,
    pub lemma: Option<String>,
    pub morph: Option<String>,
    pub strongs: Option<String>,
    pub gloss: Option<String>,
}

/// One verse of one witness. `work`/`chapter`/`verse` is the canonical key;
/// `native_ref` is the witness's own reference for the same text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerseRecord {
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    pub native_ref: String,
    pub text: String,
    pub tokens: Vec<Token>,
}

/// Row counts for one witness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessCounts {
    pub witness: String,
    pub ships: bool,
    pub books: usize,
    pub chapters: usize,
    pub verses: usize,
    pub tokens: usize,
}

fn count(conn: &Connection, sql: &str, witness: &str) -> Result<usize> {
    let n: i64 = conn.query_row(sql, params![witness], |r| r.get(0))?;
    Ok(n as usize)
}

/// Counts for `witness` as stored now (zero everywhere if it has no rows).
pub fn witness_counts(conn: &Connection, witness: &str) -> Result<WitnessCounts> {
    let ships: i64 = conn
        .query_row(
            "SELECT ships FROM witnesses WHERE id = ?1",
            params![witness],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let books: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT u.work) FROM texts t JOIN units u ON u.id = t.unit_id WHERE t.witness_id = ?1",
        params![witness],
        |r| r.get(0),
    )?;
    let chapters: i64 = conn.query_row(
        "SELECT COUNT(*) FROM (SELECT DISTINCT u.work, u.chapter FROM texts t JOIN units u ON u.id = t.unit_id WHERE t.witness_id = ?1)",
        params![witness],
        |r| r.get(0),
    )?;
    Ok(WitnessCounts {
        witness: witness.to_string(),
        ships: ships == 1,
        books: books as usize,
        chapters: chapters as usize,
        verses: count(
            conn,
            "SELECT COUNT(*) FROM texts WHERE witness_id = ?1",
            witness,
        )?,
        tokens: count(
            conn,
            "SELECT COUNT(*) FROM tokens WHERE witness_id = ?1",
            witness,
        )?,
    })
}

/// Write (or fully replace) one witness: its row, its texts and its tokens.
/// Units are created on demand; a work that is not in the canon is an error.
/// `ships` is derived from the license, never taken from the caller.
pub fn replace_witness(
    conn: &mut Connection,
    spec: &WitnessSpec,
    rows: &[VerseRecord],
) -> Result<WitnessCounts> {
    let ships = license_ships(&spec.license);
    let rtl = RTL_SCRIPTS.contains(&spec.script.as_str());
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO witnesses
           (id, name, language, script, edition, source_url, license, attribution, ships)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            spec.id,
            spec.name,
            spec.language,
            spec.script,
            spec.edition,
            spec.source_url,
            spec.license,
            spec.attribution,
            i64::from(ships)
        ],
    )?;
    tx.execute("DELETE FROM tokens WHERE witness_id = ?1", params![spec.id])?;
    tx.execute("DELETE FROM texts WHERE witness_id = ?1", params![spec.id])?;
    {
        let mut find_work = tx.prepare("SELECT 1 FROM works WHERE id = ?1")?;
        let mut insert_unit = tx.prepare(
            "INSERT OR IGNORE INTO units (work, chapter, verse, sub) VALUES (?1, ?2, ?3, '')",
        )?;
        let mut find_unit = tx.prepare(
            "SELECT id FROM units WHERE work = ?1 AND chapter = ?2 AND verse = ?3 AND sub = ''",
        )?;
        let mut insert_text = tx.prepare(
            "INSERT INTO texts (witness_id, unit_id, native_ref, text, rtl) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut insert_token = tx.prepare(
            "INSERT INTO tokens (witness_id, unit_id, idx, surface, lemma, morph, strongs, gloss)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for row in rows {
            if !find_work.exists(params![row.work])? {
                return Err(ContentError::UnknownWork(row.work.clone()));
            }
            insert_unit.execute(params![row.work, row.chapter, row.verse])?;
            let unit_id: i64 =
                find_unit.query_row(params![row.work, row.chapter, row.verse], |r| r.get(0))?;
            insert_text.execute(params![
                spec.id,
                unit_id,
                row.native_ref,
                row.text,
                i64::from(rtl)
            ])?;
            for (idx, tok) in row.tokens.iter().enumerate() {
                insert_token.execute(params![
                    spec.id,
                    unit_id,
                    idx as i64,
                    tok.surface,
                    tok.lemma,
                    tok.morph,
                    tok.strongs,
                    tok.gloss
                ])?;
            }
        }
    }
    tx.commit()?;
    witness_counts(conn, &spec.id)
}

/// Copy the shipping witnesses (and only their texts, tokens and provenance
/// rows) from `src` into a fresh v2 DB at `out`. Returns the exported witness ids.
pub fn export_shipping(src: &Path, out: &Path) -> Result<Vec<String>> {
    if !src.exists() {
        return Err(ContentError::SourceNotFound(src.display().to_string()));
    }
    if out.exists() {
        std::fs::remove_file(out).map_err(io_err(out))?;
    }
    let conn = open_v2(out)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS src",
        params![src.display().to_string()],
    )?;
    conn.execute_batch(
        "INSERT INTO witnesses SELECT * FROM src.witnesses WHERE ships = 1;
         INSERT INTO units SELECT * FROM src.units;
         INSERT INTO texts SELECT t.* FROM src.texts t
           WHERE t.witness_id IN (SELECT id FROM main.witnesses);
         INSERT INTO tokens SELECT k.* FROM src.tokens k
           WHERE k.witness_id IN (SELECT id FROM main.witnesses);
         INSERT INTO manuscripts SELECT * FROM src.manuscripts;
         INSERT INTO witness_sources SELECT s.* FROM src.witness_sources s
           WHERE s.witness_id IN (SELECT id FROM main.witnesses);
         INSERT INTO lineage SELECT l.* FROM src.lineage l
           WHERE l.witness_id IN (SELECT id FROM main.witnesses);
         DETACH DATABASE src;",
    )?;
    let mut stmt = conn.prepare("SELECT id FROM witnesses ORDER BY id")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(ids)
}

/// Read-only open of an existing v2 DB (for checks and reports).
pub fn open_readonly(path: &Path) -> Result<Connection> {
    if !path.exists() {
        return Err(ContentError::SourceNotFound(path.display().to_string()));
    }
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
