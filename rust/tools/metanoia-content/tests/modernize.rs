#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::brenton;
use metanoia_content::db;
use metanoia_content::modernize::{modernize_db, modernize_text};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    input: String,
    output: String,
}

#[test]
fn every_rule_case_matches_python_oracle() {
    let cases: Vec<Case> = common::golden("modernize_cases.json");
    assert_eq!(cases.len(), 17);
    for c in cases {
        assert_eq!(modernize_text(&c.input), c.output, "input: {:?}", c.input);
    }
}

#[test]
fn db_modernize_matches_python_oracle_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("lxxe.db");
    brenton::import_brenton_dir(&common::fixture("brenton"), &src).unwrap();
    let dst = tmp.path().join("lxxm.db");
    modernize_db(&dst, Some(&src), "LXXE", "LXXM", "Brenton modernized").unwrap();
    let got = db::verse_rows(&dst, Some("LXXM")).unwrap();
    assert_eq!(got, common::golden_rows("modernize_db_rows.json"));
    modernize_db(&dst, Some(&src), "LXXE", "LXXM", "Brenton modernized").unwrap();
    assert_eq!(db::verse_rows(&dst, Some("LXXM")).unwrap(), got);
}
