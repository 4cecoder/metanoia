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
