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
