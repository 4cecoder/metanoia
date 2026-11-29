//! Port of `tools/bible/split_db.py`: shards the content DB into per-version and
//! per-kind SQLite files plus `manifest.json`. Each shard is a `VACUUM INTO`
//! copy of the source, trimmed by the shard's `keep_sql` filter.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{io_err, ContentError, Result};

pub const MANIFEST_VERSION: u32 = 1;

/// Tables every shard has a slot for, in the Python `all_tables` order.
/// Personal tables that must never ship inside a content shard. The legacy
/// Python splitter copied them into every shard (privacy leak); they live in
/// `user.db` now (see `metanoia_db::user`).
pub const USER_TABLES: [&str; 5] = [
    "notes",
    "highlights",
    "bookmarks",
    "lexical_favorites",
    "vocab_list",
];

pub const ALL_TABLES: [&str; 7] = [
    "verses",
    "interlinear",
    "lexicon",
    "book_metadata",
    "chapter_summaries",
    "cross_references",
    "versions",
];

/// One shard spec. Field-for-field the Python `SHARDS` entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShardSpec {
    pub file: &'static str,
    pub schema: &'static str,
    pub primacy: &'static str,
    pub license: &'static str,
    pub tables: &'static [&'static str],
    pub keep_sql: Option<&'static str>,
    pub source: Option<&'static str>,
    pub bundle: Option<bool>,
    pub replaced_by: Option<&'static str>,
}

const fn spec(
    file: &'static str,
    schema: &'static str,
    primacy: &'static str,
    license: &'static str,
    tables: &'static [&'static str],
    keep_sql: Option<&'static str>,
) -> ShardSpec {
    ShardSpec {
        file,
        schema,
        primacy,
        license,
        tables,
        keep_sql,
        source: None,
        bundle: None,
        replaced_by: None,
    }
}

pub const SHARDS: &[ShardSpec] = &[
    spec(
        "core.db",
        "core",
        "core",
        "Mixed (PD + CC BY-SA where noted)",
        &[
            "versions",
            "book_metadata",
            "chapter_summaries",
            "cross_references",
        ],
        None,
    ),
    ShardSpec {
        source: Some("import_brenton_septuagint.py"),
        ..spec(
            "verses.lxxe.db",
            "en_lxxe",
            "primary",
            "PD (Brenton 1851) via eBible.org/eng-Brenton_usfm.zip",
            &["verses", "versions"],
            Some("verses.version='LXXE'"),
        )
    },
    ShardSpec {
        bundle: Some(false),
        replaced_by: Some("verses.web.db"),
        ..spec(
            "verses.nkjv.db",
            "en_nkjv",
            "buried",
            "Copyrighted (Thomas Nelson) \u{2014} will be replaced by verses.web.db",
            &["verses", "versions"],
            Some("verses.version='NKJV'"),
        )
    },
    spec(
        "interlinear.lxx.db",
        "el_lxx",
        "primary",
        "Apostolic Polyglot via biblehub scrape (cache_lxx_interlinear.py)",
        &["interlinear"],
        Some("interlinear.source='LXX'"),
    ),
    spec(
        "interlinear.gnt.db",
        "el_gnt",
        "primary",
        "SBLGNT-adjacent GNT",
        &["interlinear"],
        Some("interlinear.source='GNT'"),
    ),
    ShardSpec {
        bundle: Some(false),
        ..spec(
            "interlinear.mt.db",
            "he_mt",
            "buried",
            "WLC Free via tanach.us",
            &["interlinear"],
            Some("interlinear.source='MT'"),
        )
    },
    spec(
        "lexicon.db",
        "lex",
        "shared",
        "Strong's / lexicon composite",
        &["lexicon"],
        None,
    ),
];

pub const NOTES: &str = "NKJV shard is buried (bundle:false) and will be replaced by verses.web.db (WEB PD). See site/src/app/learn/english.";

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(io_err(path))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(io_err(path))?;
    Ok(hex::encode(hasher.finalize()))
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

fn count_rows(conn: &Connection, table: &str) -> Result<i64> {
    if !table_exists(conn, table)? {
        return Ok(0);
    }
    Ok(conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
}

/// Builds one shard in `out_dir` (via a temp file and rename) and returns its manifest entry.
fn create_shard(source: &Path, out_dir: &Path, shard: &ShardSpec) -> Result<Value> {
    let dest = out_dir.join(shard.file);
    let tmp = out_dir.join(format!(".{}.tmp.{}", shard.file, std::process::id()));
    if tmp.exists() {
        std::fs::remove_file(&tmp).map_err(io_err(&tmp))?;
    }
    {
        let src = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let quoted = tmp.display().to_string().replace('\'', "''");
        src.execute_batch(&format!("VACUUM INTO '{quoted}'"))?;
    }

    let conn = Connection::open(&tmp)?;
    for t in USER_TABLES {
        conn.execute_batch(&format!("DROP TABLE IF EXISTS {t}"))?;
    }
    let keep_tables: BTreeSet<&str> = shard.tables.iter().copied().collect();
    match shard.keep_sql {
        Some(keep) => {
            let table = keep.split('.').next().unwrap_or_default();
            if keep_tables.contains(table) {
                conn.execute(&format!("DELETE FROM {table} WHERE NOT ({keep})"), [])?;
            }
            for t in ALL_TABLES {
                if !keep_tables.contains(t) && t != table {
                    conn.execute(&format!("DELETE FROM {t}"), [])?;
                }
            }
        }
        None => {
            for t in ALL_TABLES {
                if !keep_tables.contains(t) {
                    conn.execute(&format!("DELETE FROM {t}"), [])?;
                }
            }
        }
    }
    conn.execute_batch("VACUUM")?;

    let mut counts = Map::new();
    for t in ALL_TABLES {
        counts.insert(t.to_string(), json!(count_rows(&conn, t)?));
    }
    drop(conn);

    std::fs::rename(&tmp, &dest).map_err(io_err(&dest))?;
    let size = std::fs::metadata(&dest).map_err(io_err(&dest))?.len();
    let digest = sha256_file(&dest)?;

    let mut entry = Map::new();
    entry.insert("file".into(), json!(shard.file));
    entry.insert("bytes".into(), json!(size));
    entry.insert("sha256".into(), json!(digest));
    entry.insert("counts".into(), Value::Object(counts));
    entry.insert("schema".into(), json!(shard.schema));
    entry.insert("primacy".into(), json!(shard.primacy));
    entry.insert("license".into(), json!(shard.license));
    if let Some(src) = shard.source {
        entry.insert("source".into(), json!(src));
    }
    if let Some(bundle) = shard.bundle {
        entry.insert("bundle".into(), json!(bundle));
    }
    if let Some(rep) = shard.replaced_by {
        entry.insert("replaced_by".into(), json!(rep));
    }
    entry.insert("tables".into(), json!(shard.tables));
    entry.insert("keep_sql".into(), json!(shard.keep_sql));
    Ok(Value::Object(entry))
}

/// Splits `source` into `out_dir` and writes `manifest_path`. Returns the manifest.
pub fn split_db(source: &Path, out_dir: &Path, manifest_path: &Path) -> Result<Value> {
    if !source.exists() {
        return Err(ContentError::SourceNotFound(source.display().to_string()));
    }
    std::fs::create_dir_all(out_dir).map_err(io_err(out_dir))?;

    let mut shards = Vec::with_capacity(SHARDS.len());
    for shard in SHARDS {
        shards.push(create_shard(source, out_dir, shard)?);
    }

    let default_bundle: Vec<&str> = SHARDS
        .iter()
        .filter(|s| matches!(s.primacy, "core" | "primary" | "shared") && s.bundle != Some(false))
        .map(|s| s.file)
        .collect();

    let source_bytes = std::fs::metadata(source).map_err(io_err(source))?.len();
    let manifest = json!({
        "version": MANIFEST_VERSION,
        "generated": iso_utc_now(),
        "source": source.display().to_string(),
        "source_bytes": source_bytes,
        "source_sha256": sha256_file(source)?,
        "shards": shards,
        "default_bundle": default_bundle,
        "notes": NOTES,
    });

    let tmp_manifest: PathBuf = manifest_path.with_extension("tmp.json");
    let mut text = serde_json::to_string_pretty(&manifest)?;
    text.push('\n');
    std::fs::write(&tmp_manifest, text).map_err(io_err(&tmp_manifest))?;
    std::fs::rename(&tmp_manifest, manifest_path).map_err(io_err(manifest_path))?;
    Ok(manifest)
}

/// `YYYY-MM-DDTHH:MM:SSZ` for the current time (no chrono dependency).
fn iso_utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}
