//! Lexicon shards (`lexicon-<id>.db`). First source: the OpenScriptures Strong's Greek
//! dictionary (`strongsGreekDictionary` JS object), CC-BY-SA. The shard carries the
//! license and attribution, and the lexicon pack ships a LICENSE text next to it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::error::{io_err, ContentError, Result};
use crate::shard::{lexicon_path, SHARD_SCHEMA_VERSION};

pub const STRONGS_GREEK_ID: &str = "strongs-greek";
pub const STRONGS_GREEK_LICENSE: &str = "CC-BY-SA";
pub const STRONGS_GREEK_ATTRIBUTION: &str =
    "Strong's Exhaustive Concordance (1890) Greek dictionary, \
     JSON form by Open Scriptures (github.com/openscriptures/strongs), CC BY-SA. \
     Derived from the XML e-text by Ulrik Petersen.";
pub const STRONGS_GREEK_SOURCE_URL: &str = "https://github.com/openscriptures/strongs";

const LEXICON_DDL: &str = "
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconReport {
    pub entries: usize,
    pub path: PathBuf,
}

/// Extracts the JSON object from the OpenScriptures `.js` file: the text between the
/// first `{` after `strongsGreekDictionary =` and the last `}` before `module.exports`.
fn object_text(raw: &str, path: &Path) -> Result<String> {
    let bad = |message: &str| ContentError::InvalidShard {
        path: path.display().to_string(),
        message: message.to_string(),
    };
    let decl = raw
        .find("strongsGreekDictionary")
        .ok_or_else(|| bad("no strongsGreekDictionary declaration"))?;
    let start = raw[decl..]
        .find('{')
        .map(|i| i + decl)
        .ok_or_else(|| bad("no object literal"))?;
    let tail = raw.find("module.exports").unwrap_or(raw.len());
    let end = raw[..tail]
        .rfind('}')
        .ok_or_else(|| bad("unterminated object literal"))?;
    if end < start {
        return Err(bad("unterminated object literal"));
    }
    Ok(raw[start..=end].to_string())
}

fn field(value: &Value, name: &str) -> Option<String> {
    value.get(name).and_then(Value::as_str).map(str::to_string)
}

/// Imports the Strong's Greek JS file into `out_dir/lexicon-strongs-greek.db`.
pub fn import_strongs_greek(js: &Path, out_dir: &Path) -> Result<LexiconReport> {
    let raw = std::fs::read_to_string(js).map_err(io_err(js))?;
    let text = object_text(&raw, js)?;
    let map: BTreeMap<String, Value> =
        serde_json::from_str(&text).map_err(|e| ContentError::Json {
            path: js.display().to_string(),
            message: e.to_string(),
        })?;

    let path = lexicon_path(out_dir, STRONGS_GREEK_ID);
    std::fs::create_dir_all(out_dir).map_err(io_err(out_dir))?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(io_err(&path))?;
    }
    let mut conn = Connection::open(&path)?;
    conn.execute_batch(LEXICON_DDL)?;
    let tx = conn.transaction()?;
    {
        let mut insert = tx.prepare(
            "INSERT INTO entries (strongs, lemma, translit, derivation, strongs_def, kjv_def)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (key, value) in &map {
            if !key.starts_with('G')
                || key[1..].is_empty()
                || !key[1..].bytes().all(|b| b.is_ascii_digit())
            {
                return Err(ContentError::InvalidShard {
                    path: js.display().to_string(),
                    message: format!("unexpected Strong's key {key:?}"),
                });
            }
            insert.execute(params![
                key,
                field(value, "lemma"),
                field(value, "translit"),
                field(value, "derivation"),
                field(value, "strongs_def"),
                field(value, "kjv_def"),
            ])?;
        }
    }
    tx.commit()?;
    let meta = [
        ("id", STRONGS_GREEK_ID),
        ("language", "grc"),
        ("license", STRONGS_GREEK_LICENSE),
        ("attribution", STRONGS_GREEK_ATTRIBUTION),
        ("source_url", STRONGS_GREEK_SOURCE_URL),
    ];
    for (k, v) in meta {
        conn.execute(
            "INSERT INTO lexicon_meta (key, value) VALUES (?1, ?2)",
            params![k, v],
        )?;
    }
    conn.pragma_update(None, "user_version", SHARD_SCHEMA_VERSION)?;
    conn.execute_batch(
        "CREATE TABLE shard_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO shard_meta (key, value) VALUES ('kind', 'lexicon'), ('id', 'strongs-greek');",
    )?;
    conn.execute(
        "INSERT INTO shard_meta (key, value) VALUES ('schema_version', ?1)",
        params![SHARD_SCHEMA_VERSION.to_string()],
    )?;
    Ok(LexiconReport {
        entries: map.len(),
        path,
    })
}

/// The license text that ships with a lexicon pack, built from the shard's metadata.
pub fn license_text(conn: &Connection) -> Result<String> {
    let mut stmt = conn.prepare("SELECT key, value FROM lexicon_meta ORDER BY key")?;
    let rows: BTreeMap<String, String> = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let get = |k: &str| rows.get(k).cloned().unwrap_or_default();
    Ok(format!(
        "Lexicon: {id}\nLicense: {license} (Creative Commons Attribution-ShareAlike)\n\
         Attribution: {attr}\nSource: {src}\n\n\
         This lexicon is licensed under CC BY-SA. Share-alike applies to derivatives.\n\
         Full license text: https://creativecommons.org/licenses/by-sa/4.0/legalcode\n",
        id = get("id"),
        license = get("license"),
        attr = get("attribution"),
        src = get("source_url"),
    ))
}
