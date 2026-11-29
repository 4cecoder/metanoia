#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::recover::recover_missing;
use metanoia_core::canon::Canon;
use serde_json::Value;

#[test]
fn chapter_gaps_match_python_oracle_for_protestant_canon() {
    let golden: Value = common::golden("db/recover_detect.json");
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    for version in ["NKJV", "LXXE"] {
        let report = recover_missing(&db, version, Some(Canon::Protestant)).unwrap();
        let want = golden[version].as_array().unwrap();
        assert_eq!(report.books.len(), want.len(), "{version}: book count");
        for entry in want {
            let name = entry["book"].as_str().unwrap();
            let got = report
                .books
                .iter()
                .find(|b| b.book == name)
                .unwrap_or_else(|| panic!("{version}: {name} missing from report"));
            assert_eq!(
                got.expected_chapters as u64,
                entry["expected"].as_u64().unwrap()
            );
            let missing: Vec<u64> = got.missing_chapters.iter().map(|c| u64::from(*c)).collect();
            let want_missing: Vec<u64> = entry["missing"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect();
            assert_eq!(missing, want_missing, "{version} {name}");
        }
    }
}

#[test]
fn detects_missing_verse_numbers_inside_a_present_chapter() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "DELETE FROM verses WHERE book='John' AND chapter=4 AND verse=5 AND version='NKJV'",
            [],
        )
        .unwrap();
    }
    let report = recover_missing(&db, "NKJV", Some(Canon::Protestant)).unwrap();
    let john = report.books.iter().find(|b| b.book == "John").unwrap();
    assert!(!john.missing_chapters.contains(&4));
    let gap = john
        .incomplete_chapters
        .iter()
        .find(|c| c.chapter == 4)
        .expect("chapter 4 gap reported");
    assert_eq!(gap.missing_verses, vec![5]);
}

#[test]
fn report_serializes_to_json_with_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    let report = recover_missing(&db, "NKJV", Some(Canon::Protestant)).unwrap();
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["version"], "NKJV");
    assert!(json["missing_chapter_total"].as_u64().unwrap() > 0);
}
