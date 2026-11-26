#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Study-data read tests against the tracked real `data/bible.db`.
//! Expected values were captured with `sqlite3` against that file
//! (see the row-count notes in each test). Lexicon assertions port the
//! lookup behaviour of Kotlin `LexiconDao.getLexiconDetail` and
//! `HebrewLexiconRepository` (prefix normalization, bare-number fallback).

use metanoia_db::{ContentDb, DbError};

const DB_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/bible.db");

fn db() -> ContentDb {
    ContentDb::open_readonly(DB_PATH).expect("open data/bible.db read-only")
}

// ---------- interlinear ----------

#[test]
fn interlinear_verse_defaults_to_deterministic_source() {
    // John 3:16 has only GNT rows (25 words, MT absent). Kotlin orders by
    // source, so GNT is picked. Last row: word_index 24.
    let words = db().interlinear("John", 3, 16).unwrap();
    assert_eq!(words.len(), 25);
    assert_eq!(words[0].original_text, "Οὕτως");
    assert_eq!(words[0].strongs, "3779");
    assert_eq!(words[0].translation, "Thus");
    let last = words.last().unwrap();
    assert_eq!(last.original_text, "αἰώνιον");
    assert_eq!(last.strongs, "166");
    assert_eq!(last.translation, "eternal");
}

#[test]
fn interlinear_verse_uses_preferred_source_when_cached() {
    // Genesis 1:1 has MT (7 words); GNT is absent, so MT is returned.
    let words = db()
        .interlinear_preferred("Genesis", 1, 1, Some("MT"))
        .unwrap();
    assert_eq!(words.len(), 7);
    assert_eq!(words[0].original_text, "בְּרֵאשִׁ֖ית");
    assert_eq!(words[0].strongs, "7225");
    // The shipped DB stores U+00A0 (NBSP) between the words (sqlite3 hex-checked).
    assert_eq!(words[0].translation, "In\u{a0}the\u{a0}beginning");
}

#[test]
fn interlinear_verse_falls_back_when_preferred_source_missing() {
    // John 3:16 has no MT rows: preference falls back to the cached GNT.
    let words = db()
        .interlinear_preferred("John", 3, 16, Some("MT"))
        .unwrap();
    assert_eq!(words.len(), 25);
}

#[test]
fn interlinear_missing_verse_is_empty_ok() {
    let words = db().interlinear("John", 3, 999).unwrap();
    assert!(words.is_empty());
}

#[test]
fn interlinear_chapter_returns_every_verse_in_order() {
    // John 3 has 664 rows over 36 verses, one source per verse.
    let words = db().interlinear_chapter("John", 3).unwrap();
    assert_eq!(words.len(), 664);
    assert_eq!(words.iter().map(|w| w.verse).max(), Some(36));
    let mut verses: Vec<u32> = words.iter().map(|w| w.verse).collect();
    verses.dedup();
    assert_eq!(verses.len(), 36);
    assert!(words.iter().all(|w| w.source == "GNT"));
    // John 3:16 first word, ordered by (verse, word_index).
    let first_16 = words.iter().find(|w| w.verse == 16).unwrap();
    assert_eq!(first_16.word_index, 0);
    assert_eq!(first_16.original_text, "Οὕτως");
}

#[test]
fn interlinear_chapter_missing_book_is_empty_ok() {
    assert!(db().interlinear_chapter("Nowhere", 1).unwrap().is_empty());
}

// ---------- lexicon ----------

#[test]
fn lexicon_exact_key_hit() {
    // Kotlin: SELECT ... WHERE strongs = 'H7225' -> hit.
    let e = db().lexicon("H7225", None).unwrap().expect("H7225 present");
    assert_eq!(e.strongs, "H7225");
    assert_eq!(e.language, "hebrew");
}

#[test]
fn lexicon_bare_number_defaults_to_hebrew_like_kotlin() {
    // Kotlin scrape: all-digit input becomes "H$num".
    let e = db().lexicon("7225", None).unwrap().expect("7225 -> H7225");
    assert_eq!(e.strongs, "H7225");
    assert_eq!(e.language, "hebrew");
}

#[test]
fn lexicon_lowercase_prefix_is_normalized() {
    let e = db()
        .lexicon("h7225", None)
        .unwrap()
        .expect("h7225 -> H7225");
    assert_eq!(e.strongs, "H7225");
}

#[test]
fn lexicon_bare_number_uses_language_hint() {
    // Greek hint maps 2316 -> G2316 (present).
    let e = db().lexicon("2316", Some("greek")).unwrap().expect("G2316");
    assert_eq!(e.strongs, "G2316");
    assert_eq!(e.language, "greek");
    // Greek hint with a Hebrew-only number: G7225 does not exist -> None.
    assert!(db().lexicon("7225", Some("greek")).unwrap().is_none());
}

#[test]
fn lexicon_greek_prefixed_and_case_insensitive_prefix() {
    assert_eq!(
        db().lexicon("G25", None).unwrap().unwrap().language,
        "greek"
    );
    assert_eq!(db().lexicon("g25", None).unwrap().unwrap().strongs, "G25");
}

#[test]
fn lexicon_fields_are_empty_strings_in_shipped_db() {
    // All 6338 shipped rows have empty lemma/transliteration/definition/usage
    // (sqlite3: count(lemma<>'') = 0, count(definition<>'') = 0). The row
    // still exists, so Some(empty fields) is returned, not None.
    let e = db().lexicon("H1234", None).unwrap().expect("H1234 row");
    assert_eq!(e.language, "hebrew");
    assert_eq!(e.lemma, "");
    assert_eq!(e.transliteration, "");
    assert_eq!(e.definition, "");
}

#[test]
fn lexicon_missing_or_invalid_is_none() {
    let d = db();
    assert!(d.lexicon("H9999999", None).unwrap().is_none());
    assert!(d.lexicon("G7225", None).unwrap().is_none());
    assert!(d.lexicon("", None).unwrap().is_none());
    assert!(d.lexicon("H", None).unwrap().is_none());
    assert!(d.lexicon("X1", None).unwrap().is_none());
}

#[test]
fn lexicon_search_matches_strongs_substring_with_limit() {
    // sqlite3: strongs LIKE '%25%' -> 219 rows in total.
    let hits = db().lexicon_search("25", 10).unwrap();
    assert_eq!(hits.len(), 10);
    assert!(hits.iter().all(|h| h.strongs.contains("25")));
}

#[test]
fn lexicon_search_exact_strongs_term() {
    let hits = db().lexicon_search("G25", 10).unwrap();
    assert!(hits.iter().any(|h| h.strongs == "G25"));
}

#[test]
fn lexicon_search_treats_wildcards_literally() {
    // No strongs or text field contains a literal '%', so nothing matches.
    assert!(db().lexicon_search("%", 10).unwrap().is_empty());
}

#[test]
fn lexicon_search_zero_limit_or_blank_term_is_empty() {
    assert!(db().lexicon_search("G25", 0).unwrap().is_empty());
    assert!(db().lexicon_search("   ", 10).unwrap().is_empty());
}

// ---------- cross references (table is empty in the shipped DB) ----------

#[test]
fn cross_references_empty_table_returns_empty_ok() {
    // sqlite3: select count(*) from cross_references -> 0
    let refs = db().cross_references("John", 3, 16).unwrap();
    assert!(refs.is_empty());
}

// ---------- book metadata ----------

#[test]
fn book_metadata_john() {
    let m = db().book_metadata("John").unwrap().expect("John metadata");
    assert_eq!(m.author, "Apostle John");
    assert_eq!(m.date, "c. 85-95 AD");
    assert_eq!(m.audience, "General / Believers");
    assert!(m
        .context
        .starts_with("Written to prove Jesus is the Son of God"));
}

#[test]
fn book_metadata_missing_book_is_none() {
    assert!(db().book_metadata("Nowhere").unwrap().is_none());
}

// ---------- chapter summaries ----------

#[test]
fn chapter_summary_john_3() {
    let s = db()
        .chapter_summary("John", 3)
        .unwrap()
        .expect("John 3 summary");
    assert_eq!(s.book, "John");
    assert_eq!(s.chapter, 3);
    assert_eq!(
        s.summary,
        "Jesus' discourse with Nicodemus about being born again, the love of God manifested in the Son, and the transition from the ministry of John the Baptist to Christ."
    );
}

#[test]
fn chapter_summary_missing_is_none() {
    assert!(db().chapter_summary("John", 4).unwrap().is_none());
}

#[test]
fn errors_are_db_errors_not_panics() {
    // Smoke: a valid open still yields Result, and the error type is DbError.
    let r: Result<_, DbError> = db().chapter_summary("John", 1);
    assert!(r.is_ok());
}
