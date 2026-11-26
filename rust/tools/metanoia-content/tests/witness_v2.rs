#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::corpus;
use metanoia_content::witness_usfm::{import_usfm_dir, mt_psalm_to_lxx, UsfmSource};
use rusqlite::Connection;

fn text_of(conn: &Connection, witness: &str, work: &str, ch: u32, v: u32) -> Option<String> {
    conn.query_row(
        "SELECT t.text FROM texts t JOIN units u ON u.id = t.unit_id
         WHERE t.witness_id = ?1 AND u.work = ?2 AND u.chapter = ?3 AND u.verse = ?4",
        rusqlite::params![witness, work, ch, v],
        |r| r.get(0),
    )
    .ok()
}

#[test]
fn mt_to_lxx_psalm_map_covers_the_unambiguous_chapters() {
    assert_eq!(mt_psalm_to_lxx(1), Some(1));
    assert_eq!(mt_psalm_to_lxx(8), Some(8));
    assert_eq!(mt_psalm_to_lxx(11), Some(10));
    assert_eq!(mt_psalm_to_lxx(23), Some(22));
    assert_eq!(mt_psalm_to_lxx(113), Some(112));
    assert_eq!(mt_psalm_to_lxx(117), Some(116));
    assert_eq!(mt_psalm_to_lxx(146), Some(145));
    assert_eq!(mt_psalm_to_lxx(150), Some(150));
    for ambiguous in [9, 10, 114, 115, 116, 147] {
        assert_eq!(mt_psalm_to_lxx(ambiguous), None, "MT {ambiguous}");
    }
}

#[test]
fn web_fixture_imports_john_and_psalms_under_lxx_numbering() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("web.db");
    let report = import_usfm_dir(&common::fixture("v2/web"), &db, UsfmSource::Web).unwrap();
    assert_eq!(report.skipped_psalms, vec![9]);
    assert!(
        report.unmapped_files.is_empty(),
        "{:?}",
        report.unmapped_files
    );

    let conn = corpus::open_readonly(&db).unwrap();
    // John 3 is the whole chapter: 36 verses.
    assert_eq!(report.per_book["John"], (1, 36));
    let j316 = text_of(&conn, "eng-web", "John", 3, 16).unwrap();
    assert!(j316.starts_with("For God so loved the world"), "{j316}");
    // WEB Psalm 23 is canonical Psalms 22 (LXX numbering).
    let ps22 = text_of(&conn, "eng-web", "Psalms", 22, 1).unwrap();
    assert!(ps22.contains("shepherd"), "{ps22}");
    let native: String = conn
        .query_row(
            "SELECT t.native_ref FROM texts t JOIN units u ON u.id=t.unit_id
             WHERE t.witness_id='eng-web' AND u.work='Psalms' AND u.chapter=22 AND u.verse=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(native, "Psalms 23:1");
    // The ambiguous WEB Psalm 9 is not keyed at all.
    assert!(text_of(&conn, "eng-web", "Psalms", 9, 1).is_none());
    // WEB Psalm 151 lands in its own work.
    assert!(text_of(&conn, "eng-web", "Psalm151", 1, 1).is_some());
}

#[test]
fn web_john_3_16_has_strongs_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("web.db");
    import_usfm_dir(&common::fixture("v2/web"), &db, UsfmSource::Web).unwrap();
    let conn = corpus::open_readonly(&db).unwrap();
    let strongs: Vec<String> = conn
        .prepare(
            "SELECT tk.strongs FROM tokens tk JOIN units u ON u.id = tk.unit_id
             WHERE tk.witness_id='eng-web' AND u.work='John' AND u.chapter=3 AND u.verse=16
               AND tk.strongs IS NOT NULL ORDER BY tk.idx",
        )
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(!strongs.is_empty());
    assert!(strongs.iter().all(|s| s.starts_with('G')), "{strongs:?}");
}

#[test]
fn brenton_fixture_imports_tobit_and_lxx_psalm_22_and_151() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("brenton.db");
    let report = import_usfm_dir(&common::fixture("v2/brenton"), &db, UsfmSource::Brenton).unwrap();
    assert!(report.skipped_psalms.is_empty());
    let conn = corpus::open_readonly(&db).unwrap();
    let t11 = text_of(&conn, "eng-lxxe", "Tobit", 1, 1).unwrap();
    assert!(!t11.is_empty());
    let ps22 = text_of(&conn, "eng-lxxe", "Psalms", 22, 1).unwrap();
    assert!(ps22.contains("shepherd"), "{ps22}");
    assert!(text_of(&conn, "eng-lxxe", "Psalm151", 1, 1).is_some());
    // Brenton has no Strong's: tokens exist but carry no numbers.
    let with_strongs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tokens WHERE witness_id='eng-lxxe' AND strongs IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(with_strongs, 0);
}

#[test]
fn both_usfm_witnesses_ship_as_public_domain() {
    assert!(UsfmSource::Web.spec().license == "Public Domain");
    assert!(corpus::license_ships(&UsfmSource::Web.spec().license));
    assert!(corpus::license_ships(&UsfmSource::Brenton.spec().license));
    assert!(UsfmSource::Web.spec().attribution.contains("trademark"));
}

#[test]
fn unmapped_files_are_reported_not_imported() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("usfm");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("90-GLOeng-web.usfm"),
        "\\id GLO\n\\h Glossary\n\\c 1\n\\v 1 Something.\n",
    )
    .unwrap();
    std::fs::copy(
        common::fixture("v2/web/73-JHNeng-web.usfm"),
        dir.join("73-JHNeng-web.usfm"),
    )
    .unwrap();
    let db = tmp.path().join("out.db");
    let report = import_usfm_dir(&dir, &db, UsfmSource::Web).unwrap();
    assert_eq!(
        report.unmapped_files,
        vec!["90-GLOeng-web.usfm".to_string()]
    );
    assert_eq!(report.counts.books, 1);
}

#[test]
fn web_baruch_6_is_keyed_as_letter_of_jeremiah() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("web-baruch.db");
    import_usfm_dir(&common::fixture("v2/web"), &db, UsfmSource::Web).unwrap();
    let conn = corpus::open_readonly(&db).unwrap();
    let lje = text_of(&conn, "eng-web", "LetterofJeremiah", 1, 1).unwrap();
    assert!(lje.starts_with("A copy of a letter"), "{lje}");
    // Baruch stops at chapter 5 once the letter is keyed separately.
    assert!(text_of(&conn, "eng-web", "Baruch", 6, 1).is_none());
    assert!(text_of(&conn, "eng-web", "Baruch", 5, 1).is_some());
}

#[test]
fn brenton_ezr_chapters_11_to_23_are_skipped_as_nehemiah_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("brenton-ezr.db");
    let report =
        import_usfm_dir(&common::fixture("v2/brenton-ezr"), &db, UsfmSource::Brenton).unwrap();
    assert_eq!(report.skipped_duplicates.len(), 1);
    let conn = corpus::open_readonly(&db).unwrap();
    let max_ezra: u32 = conn
        .query_row(
            "SELECT MAX(u.chapter) FROM texts t JOIN units u ON u.id=t.unit_id
             WHERE t.witness_id='eng-lxxe' AND u.work='Ezra'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(max_ezra, 10);
    let neh = text_of(&conn, "eng-lxxe", "Nehemiah", 1, 1).unwrap();
    assert!(neh.starts_with("The words of Neemias"), "{neh}");
}
