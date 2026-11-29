#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::dump::dump_db;
use metanoia_content::migrate::migrate_interlinear_source;
use serde_json::Value;

/// Builds the pre-`source` legacy schema from the fixture (same as the golden generator).
fn legacy_copy(dir: &std::path::Path) -> std::path::PathBuf {
    let db = common::copy_fixture(dir, "legacy.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_interlinear_source;
         DROP INDEX idx_interlinear_unique;
         ALTER TABLE interlinear DROP COLUMN source;
         CREATE UNIQUE INDEX idx_interlinear_unique ON interlinear (book, chapter, verse, word_index);
         VACUUM;",
    )
    .unwrap();
    db
}

#[test]
fn migration_matches_python_oracle_and_is_idempotent() {
    let golden: Value = common::golden("db/migrate.json");
    let tmp = tempfile::tempdir().unwrap();
    let db = legacy_copy(tmp.path());
    assert_eq!(dump_db(&db).unwrap(), golden["legacy_before"]);

    let run1 = migrate_interlinear_source(&db).unwrap();
    assert_eq!(run1.stdout(), golden["run1_stdout"].as_str().unwrap());
    assert_eq!(dump_db(&db).unwrap(), golden["after"]);

    let run2 = migrate_interlinear_source(&db).unwrap();
    assert_eq!(run2.stdout(), golden["run2_stdout"].as_str().unwrap());
    assert_eq!(dump_db(&db).unwrap(), golden["after"]);
}

#[test]
fn migration_on_real_db_copy_is_a_noop_on_rows() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_real(tmp.path(), "real.db");
    let before = dump_db(&db).unwrap();
    let report = migrate_interlinear_source(&db).unwrap();
    assert!(report.stdout().contains("already exists"));
    assert_eq!(
        dump_db(&db).unwrap()["tables"]["interlinear"],
        before["tables"]["interlinear"]
    );
}
