#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_metanoia-content"))
}

#[test]
fn cli_import_web_brenton_modernize_are_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("content.db");
    let usfm = common::fixture("usfm");
    let brenton = common::fixture("brenton");

    for _ in 0..2 {
        let out = bin()
            .args(["import-web", "--usfm-dir"])
            .arg(&usfm)
            .arg("--db")
            .arg(&db)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("Genesis"), "{stdout}");

        let out = bin()
            .args(["import-brenton", "--src"])
            .arg(&brenton)
            .arg("--db")
            .arg(&db)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );

        let out = bin().args(["modernize", "--db"]).arg(&db).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let rows = metanoia_content::db::verse_rows(&db, None).unwrap();
    let count = |v: &str| rows.iter().filter(|r| r.version == v).count();
    assert_eq!(count("WEB"), 11);
    assert_eq!(count("LXXE"), 9);
    assert_eq!(count("LXXM"), 9);
}

#[test]
fn cli_rejects_missing_source() {
    let tmp = tempfile::tempdir().unwrap();
    let out = bin()
        .args(["import-web", "--json-dir"])
        .arg(tmp.path().join("nope"))
        .arg("--db")
        .arg(tmp.path().join("x.db"))
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn cli_pack_content_obb_and_fts_subcommands() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "bible.db");
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::write(root.join("data/voices.json"), "{}").unwrap();
    let out = tmp.path().join("out");
    let res = bin()
        .args(["pack", "content", "--db"])
        .arg(&db)
        .args([
            "--version",
            "3",
            "--obb",
            "--pkg",
            "com.bytecats.metanoia",
            "--root",
        ])
        .arg(&root)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(out.join("patch.3.com.bytecats.metanoia.obb").exists());

    let db2 = common::copy_fixture(tmp.path(), "fts.db");
    let res = bin().args(["fts", "--db"]).arg(&db2).output().unwrap();
    assert!(
        res.status.success(),
        "{}",
        String::from_utf8_lossy(&res.stderr)
    );
}
