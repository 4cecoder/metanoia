#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::dump::dump_db;
use metanoia_content::split::split_db;
use serde_json::Value;

fn strip_nondeterministic(mut manifest: Value) -> Value {
    let obj = manifest.as_object_mut().unwrap();
    for key in ["generated", "source", "source_bytes"] {
        obj.remove(key);
    }
    for shard in obj.get_mut("shards").unwrap().as_array_mut().unwrap() {
        let s = shard.as_object_mut().unwrap();
        s.remove("bytes");
        s.remove("sha256");
    }
    manifest
}

#[test]
fn split_matches_python_oracle_manifest_schema_counts_and_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let src = common::copy_fixture(tmp.path(), "source.db");
    let out = tmp.path().join("db");
    let manifest_path = out.join("manifest.json");
    split_db(&src, &out, &manifest_path).unwrap();

    let golden: Value = common::golden("db/split.json");
    let mut want = golden["manifest"].clone();
    want.as_object_mut().unwrap().remove("source_name");
    let got = strip_nondeterministic(
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap(),
    );
    assert_eq!(got, want, "manifest.json differs from Python oracle");

    for (file, shard) in golden["shards"].as_object().unwrap() {
        // Intentional divergence: the Python splitter leaked user tables (notes,
        // highlights, ...) into every content shard. Rust drops them, so compare
        // against the oracle with user tables removed.
        let shard = &without_user_tables(shard);
        let dumped = dump_db(&out.join(file)).unwrap();
        assert_eq!(&dumped, shard, "shard {file} differs from Python oracle");
    }
}

#[test]
fn split_never_touches_the_source_and_overwrites_on_rerun() {
    let tmp = tempfile::tempdir().unwrap();
    let src = common::copy_fixture(tmp.path(), "source.db");
    let before = std::fs::read(&src).unwrap();
    let out = tmp.path().join("db");
    let manifest_path = out.join("manifest.json");
    split_db(&src, &out, &manifest_path).unwrap();
    let first = std::fs::read(out.join("core.db")).unwrap();
    split_db(&src, &out, &manifest_path).unwrap();
    assert_eq!(first, std::fs::read(out.join("core.db")).unwrap());
    assert_eq!(before, std::fs::read(&src).unwrap(), "source was modified");
    assert!(!out.join("core.db.tmp").exists());
}

#[test]
fn split_reports_missing_source() {
    let tmp = tempfile::tempdir().unwrap();
    let err = split_db(
        &tmp.path().join("nope.db"),
        &tmp.path().join("db"),
        &tmp.path().join("db/manifest.json"),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        metanoia_content::ContentError::SourceNotFound(_)
    ));
}

fn without_user_tables(shard: &Value) -> Value {
    let mut shard = shard.clone();
    let user = metanoia_content::split::USER_TABLES;
    if let Some(tables) = shard["tables"].as_object_mut() {
        tables.retain(|name, _| !user.contains(&name.as_str()) && name != "sqlite_sequence");
    }
    if let Some(schema) = shard["schema"].as_array_mut() {
        schema.retain(|stmt| {
            let s = stmt.as_str().unwrap_or_default();
            // sqlite_sequence only exists for the AUTOINCREMENT user tables.
            !s.starts_with("CREATE TABLE sqlite_sequence")
                && !user.iter().any(|t| {
                    s.starts_with(&format!("CREATE TABLE {t} "))
                        || s.starts_with(&format!("CREATE TABLE {t}("))
                        || s.contains(&format!(" ON {t}("))
                        || s.contains(&format!(" ON {t} ("))
                })
        });
    }
    shard
}

#[test]
fn shards_never_contain_user_data() {
    let tmp = tempfile::tempdir().unwrap();
    let src = common::copy_fixture(tmp.path(), "source.db");
    let out = tmp.path().join("db");
    split_db(&src, &out, &out.join("manifest.json")).unwrap();
    let mut shards = 0;
    for entry in std::fs::read_dir(&out).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("db") {
            continue;
        }
        shards += 1;
        let conn = rusqlite::Connection::open(&path).unwrap();
        for t in metanoia_content::split::USER_TABLES {
            let exists: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [t],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 0, "{} contains user table {t}", path.display());
        }
    }
    assert!(shards > 0, "no shards written");
}
