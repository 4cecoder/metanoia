#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use metanoia_harness::parity::{self, Status};

const GOOD: &str = r#"
[[feature]]
id = "reader.chapter"
title = "Read a chapter"
zig = ["src/bible_db.zig"]
kotlin = ["mobile/app/src/main/java/x/VerseDao.kt"]
rust = ["crates/metanoia-db"]
tests = ["metanoia-db::content"]
scenarios = ["reader_navigate"]
status = "ported"

[[feature]]
id = "scrape.gateway"
title = "Scrape gateway"
status = "todo"
"#;

#[test]
fn parses_valid_manifest_with_defaults() {
    let m = parity::parse_manifest(GOOD).unwrap();
    assert_eq!(m.features.len(), 2);
    let first = &m.features[0];
    assert_eq!(first.id, "reader.chapter");
    assert_eq!(first.status, Status::Ported);
    assert_eq!(first.tests, vec!["metanoia-db::content".to_string()]);
    let second = &m.features[1];
    assert!(second.zig.is_empty());
    assert_eq!(second.status, Status::Todo);
}

#[test]
fn unknown_status_is_an_error() {
    let bad = GOOD.replace("status = \"todo\"", "status = \"halfway\"");
    let err = parity::parse_manifest(&bad).unwrap_err();
    assert!(err.to_string().contains("halfway"), "{err}");
}

#[test]
fn duplicate_ids_are_rejected() {
    let dup = format!(
        "{GOOD}\n[[feature]]\nid = \"reader.chapter\"\ntitle = \"again\"\nstatus = \"todo\"\n"
    );
    let err = parity::parse_manifest(&dup).unwrap_err();
    assert!(err.to_string().contains("duplicate"), "{err}");
}

#[test]
fn test_ids_need_crate_and_target() {
    let bad = GOOD.replace("metanoia-db::content", "metanoia-db");
    let err = parity::parse_manifest(&bad).unwrap_err();
    assert!(err.to_string().contains("<crate>::<target>"), "{err}");
}

#[test]
fn unknown_keys_are_rejected() {
    let bad = GOOD.replace(
        "title = \"Scrape gateway\"",
        "title = \"x\"\nowner = \"me\"",
    );
    assert!(parity::parse_manifest(&bad).is_err());
}

#[test]
fn ported_plus_ordering() {
    assert!(!Status::Todo.is_ported());
    assert!(!Status::Porting.is_ported());
    assert!(Status::Ported.is_ported());
    assert!(Status::Verified.is_ported());
    assert!(Status::ZigRemoved.is_ported());
}

#[test]
fn missing_paths_reported_per_root() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let rust = repo.join("rust");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/present.zig"), "x").unwrap();
    std::fs::create_dir_all(rust.join("crates/present-crate")).unwrap();

    let text = r#"
[[feature]]
id = "f"
title = "f"
zig = ["src/present.zig", "src/gone.zig"]
kotlin = ["src/nope/*.kt"]
rust = ["crates/present-crate", "crates/absent"]
status = "porting"
"#;
    let m = parity::parse_manifest(text).unwrap();
    let missing = parity::missing_paths(&m, repo, &rust).unwrap();
    let pairs: Vec<(&str, &str)> = missing
        .iter()
        .map(|m| (m.kind, m.pattern.as_str()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("zig", "src/gone.zig"),
            ("kotlin", "src/nope/*.kt"),
            ("rust", "crates/absent")
        ]
    );
}

#[test]
fn real_manifest_is_valid_and_paths_resolve() {
    let rust_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rust_root = rust_root.canonicalize().unwrap();
    let repo_root = rust_root.parent().unwrap().to_path_buf();
    let m = parity::load(&rust_root.join("migration/parity.toml")).unwrap();
    assert!(m.features.len() >= 30);
    let missing = parity::missing_paths(&m, &repo_root, &rust_root).unwrap();
    assert!(missing.is_empty(), "missing: {missing:?}");
}
