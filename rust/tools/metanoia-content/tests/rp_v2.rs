#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::corpus;
use metanoia_content::rp::{import_rp, parse_csv, parse_tagged_line, rp_spec};

#[test]
fn csv_handles_quotes_escapes_and_commas() {
    let rows = parse_csv("chapter,verse,text\n1,1,\"a, \"\"b\"\" c\"\n2,3,plain\n");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1], vec!["1", "1", "a, \"b\" c"]);
    assert_eq!(rows[2], vec!["2", "3", "plain"]);
}

#[test]
fn tagged_line_pairs_words_with_strongs_and_morph() {
    let toks = parse_tagged_line("ουτως 3779 {ADV} γαρ 1063 {CONJ} ηγαπησεν 25 {V-AAI-3S}");
    assert_eq!(toks.len(), 3);
    assert_eq!(toks[0].surface, "ουτως");
    assert_eq!(toks[0].strongs.as_deref(), Some("G3779"));
    assert_eq!(toks[0].morph.as_deref(), Some("ADV"));
    assert_eq!(toks[2].morph.as_deref(), Some("V-AAI-3S"));
}

#[test]
fn tagged_line_without_numbers_keeps_plain_words() {
    let toks = parse_tagged_line("και ο");
    assert_eq!(toks.len(), 2);
    assert!(toks
        .iter()
        .all(|t| t.strongs.is_none() && t.morph.is_none()));
}

#[test]
fn rp_spec_is_cc0_greek_and_ships() {
    let s = rp_spec();
    assert_eq!(s.language, "grc");
    assert_eq!(s.script, "Grek");
    assert_eq!(s.license, "CC0");
    assert!(corpus::license_ships(&s.license));
}

#[test]
fn rp_fixture_imports_john_3_with_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("rp.db");
    let report = import_rp(&common::fixture("v2/rp"), &db).unwrap();
    assert_eq!(report.counts.verses, 2);
    assert_eq!(report.counts.books, 1);
    assert_eq!(report.verses_without_tokens, 0);
    assert!(report.missing_books.len() == 26);

    let conn = corpus::open_readonly(&db).unwrap();
    let text: String = conn
        .query_row(
            "SELECT t.text FROM texts t JOIN units u ON u.id=t.unit_id
             WHERE t.witness_id='grc-rp2018' AND u.work='John' AND u.chapter=3 AND u.verse=16",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(text.starts_with("Οὕτως γὰρ ἠγάπησεν"), "{text}");
    assert!(!text.contains('¶'));
    let (surface, strongs, morph): (String, String, String) = conn
        .query_row(
            "SELECT tk.surface, tk.strongs, tk.morph FROM tokens tk JOIN units u ON u.id=tk.unit_id
             WHERE tk.witness_id='grc-rp2018' AND u.verse=16 AND tk.idx=2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (surface.as_str(), strongs.as_str(), morph.as_str()),
        ("ηγαπησεν", "G25", "V-AAI-3S")
    );
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tokens tk JOIN units u ON u.id=tk.unit_id
             WHERE tk.witness_id='grc-rp2018' AND u.verse=16",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 26);
}
