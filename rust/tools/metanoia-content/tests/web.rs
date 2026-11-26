#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::db::{self, VerseRow};
use metanoia_content::web;

fn strip(rows: Vec<VerseRow>) -> Vec<VerseRow> {
    rows
}

#[test]
fn usfm_dir_import_matches_python_golden() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("web.db");
    let summary = web::import_usfm_dir(&common::fixture("usfm"), &db_path).unwrap();
    let got = db::verse_rows(&db_path, Some("WEB")).unwrap();
    assert_eq!(strip(got), common::golden_rows("web_usfm_rows.json"));
    assert_eq!(summary.total, 11);
    assert!(summary.skipped.iter().any(|s| s == "90-GLOeng-web.usfm"));
}

#[test]
fn usfm_dir_import_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("web.db");
    web::import_usfm_dir(&common::fixture("usfm"), &db_path).unwrap();
    let first = db::verse_rows(&db_path, None).unwrap();
    web::import_usfm_dir(&common::fixture("usfm"), &db_path).unwrap();
    let second = db::verse_rows(&db_path, None).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.len(), 11);
}

#[test]
fn json_books_dir_uses_books_json_order_and_spaceless_names() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("web.db");
    web::import_json_dir(&common::fixture("json_books"), &db_path).unwrap();
    let got = db::verse_rows(&db_path, Some("WEB")).unwrap();
    assert_eq!(got, common::golden_rows("web_json_books_rows.json"));
}

#[test]
fn json_dir_without_books_json_scans_and_accepts_string_verse_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("web.db");
    web::import_json_dir(&common::fixture("json_scan"), &db_path).unwrap();
    let got = db::verse_rows(&db_path, Some("WEB")).unwrap();
    assert_eq!(got, common::golden_rows("web_json_scan_rows.json"));
}

#[test]
fn schema_has_verses_index_and_versions_row() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("web.db");
    web::import_json_dir(&common::fixture("json_scan"), &db_path).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let idx: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_verse_lookup'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(idx, 1);
    let name: String = conn
        .query_row("SELECT name FROM versions WHERE slug='WEB'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(name, "World English Bible (WEB, 2020 stable, PD)");
}
