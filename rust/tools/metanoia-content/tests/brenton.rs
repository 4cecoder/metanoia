#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::brenton;
use metanoia_content::db;
use metanoia_content::html::parse_chapter;

#[test]
fn brenton_dir_import_matches_python_golden() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("lxxe.db");
    let summary = brenton::import_brenton_dir(&common::fixture("brenton"), &db_path).unwrap();
    let got = db::verse_rows(&db_path, Some("LXXE")).unwrap();
    assert_eq!(got, common::golden_rows("brenton_rows.json"));
    assert_eq!(summary.total, 9);
    // 3-digit Psalms fallback (PSA001.htm) and missing chapter reporting.
    assert!(summary.missing.iter().any(|m| m == "GEN02.htm"));
    assert!(got.iter().any(|r| r.book == "Psalms" && r.chapter == 1));
}

#[test]
fn brenton_import_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("lxxe.db");
    brenton::import_brenton_dir(&common::fixture("brenton"), &db_path).unwrap();
    let first = db::verse_rows(&db_path, None).unwrap();
    brenton::import_brenton_dir(&common::fixture("brenton"), &db_path).unwrap();
    assert_eq!(first, db::verse_rows(&db_path, None).unwrap());
}

#[test]
fn parse_chapter_strips_notes_and_entities_and_drops_script_and_footer() {
    let html = r##"<html><head><script>var x = "1 nope";</script></head><body>
<div class="header">ignored 9</div>
<div class="main"><p><span class="verse" id="V1"><span class="v">1</span>&nbsp;</span>In the <span class="sc">GOD</span> made<a class="notemark" href="#">*</a> it.<span class="verse" id="V2">2 </span>A &amp; B&mdash;C<br/></p>
<p><span class="verse" id="V3">3 </span>   </p></div>
<div class="footer">footer 7</div></body></html>"##;
    let verses = parse_chapter(html).unwrap();
    assert_eq!(
        verses,
        vec![
            (1, "In the GOD made it.".to_string()),
            (2, "A & B\u{2014}C".to_string())
        ]
    );
}

#[test]
fn parse_chapter_without_main_div_is_empty() {
    assert!(parse_chapter("<html><body><p>nothing</p></body></html>")
        .unwrap()
        .is_empty());
}
