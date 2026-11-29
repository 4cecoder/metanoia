#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Content-DB read tests against the tracked real `data/bible.db`.
//! Expected values were captured with `sqlite3` against that file.

use metanoia_db::{ContentDb, DbError};
use std::path::Path;

const DB_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/bible.db");

fn db() -> ContentDb {
    ContentDb::open_readonly(DB_PATH).expect("open data/bible.db read-only")
}

#[test]
fn opens_real_db_read_only() {
    assert!(Path::new(DB_PATH).exists());
    let _ = db();
}

#[test]
fn missing_file_is_typed_error() {
    let err = ContentDb::open_readonly("/nonexistent/dir/bible.db").unwrap_err();
    assert!(matches!(err, DbError::Missing(_)), "got {err:?}");
}

#[test]
fn versions_match_versions_table() {
    let versions = db().versions().unwrap();
    let slugs: Vec<&str> = versions.iter().map(|v| v.slug.as_str()).collect();
    assert_eq!(slugs, vec!["NKJV", "GRK", "HEB", "LXXE"]);
    assert_eq!(versions[0].name, "New King James Version");
    assert_eq!(versions[3].name, "Brenton's English Septuagint (1851)");
}

#[test]
fn nkjv_has_66_books() {
    let books = db().books("NKJV").unwrap();
    assert_eq!(books.len(), 66);
    assert!(books.iter().any(|b| b.name == "John"));
    assert!(books.iter().any(|b| b.name == "SongofSolomon"));
}

#[test]
fn lxxe_has_deuterocanon_and_no_john() {
    let db = db();
    let books = db.books("LXXE").unwrap();
    let names: Vec<&str> = books.iter().map(|b| b.name.as_str()).collect();
    assert!(names.contains(&"Judith"));
    assert!(names.contains(&"Tobit"));
    assert!(!names.contains(&"John"));
    assert_eq!(books.len(), 46);
}

#[test]
fn chapter_counts() {
    let db = db();
    assert_eq!(db.chapter_count("NKJV", "Psalms").unwrap(), 150);
    assert_eq!(db.chapter_count("NKJV", "John").unwrap(), 21);
    assert_eq!(db.chapter_count("NKJV", "Genesis").unwrap(), 50);
    assert_eq!(db.chapter_count("NKJV", "NoSuchBook").unwrap(), 0);
}

#[test]
fn john_3_has_36_verses_in_order() {
    let chapter = db().chapter("NKJV", "John", 3).unwrap();
    assert_eq!(chapter.len(), 36);
    assert_eq!(chapter.first().unwrap().number, 1);
    assert_eq!(chapter.last().unwrap().number, 36);
    assert!(chapter.windows(2).all(|w| w[0].number < w[1].number));
}

#[test]
fn genesis_1_has_31_verses() {
    assert_eq!(db().chapter("NKJV", "Genesis", 1).unwrap().len(), 31);
}

#[test]
fn john_3_16_nkjv_exact_text() {
    let verse = db()
        .verse("NKJV", "John", 3, 16)
        .unwrap()
        .expect("John 3:16");
    assert_eq!(verse.number, 16);
    assert_eq!(
        verse.text,
        "For God so loved the world that He gave His only begotten Son, that whoever believes in Him should not perish but have everlasting life."
    );
}

#[test]
fn psalm_23_1_exact_text() {
    let verse = db()
        .verse("NKJV", "Psalms", 23, 1)
        .unwrap()
        .expect("Psalm 23:1");
    assert_eq!(verse.text, "The Lord is my shepherd; I shall not want.");
}

#[test]
fn missing_verse_is_none() {
    assert!(db().verse("NKJV", "John", 3, 37).unwrap().is_none());
}

#[test]
fn john_3_16_in_lxxe_is_absent() {
    assert!(db().verse("LXXE", "John", 3, 16).unwrap().is_none());
}

#[test]
fn preferred_version_falls_back_when_absent() {
    // LXXE has no John, so preferring LXXE falls back to the cached NKJV text.
    let chapter = db().chapter_preferred(Some("LXXE"), "John", 3).unwrap();
    assert_eq!(chapter.len(), 36);
}

#[test]
fn preferred_version_used_when_present() {
    // Judith only exists in LXXE; preferred LXXE must return it.
    let chapter = db().chapter_preferred(Some("LXXE"), "Judith", 1).unwrap();
    assert!(!chapter.is_empty());
    let nkjv = db().chapter("NKJV", "Judith", 1).unwrap();
    assert!(nkjv.is_empty());
}

#[test]
fn search_living_water_nkjv() {
    let hits = db().search("living water", Some("NKJV"), 50).unwrap();
    assert_eq!(hits.len(), 7);
    assert_eq!(hits[0].book, "SongofSolomon");
    assert_eq!((hits[0].chapter, hits[0].verse), (4, 15));
    assert!(hits
        .iter()
        .all(|h| h.text.to_lowercase().contains("living water")));
}

#[test]
fn search_living_water_all_versions() {
    let hits = db().search("living water", None, 50).unwrap();
    assert_eq!(hits.len(), 9);
}

#[test]
fn search_is_case_insensitive() {
    assert_eq!(
        db().search("LIVING WATER", Some("NKJV"), 50).unwrap().len(),
        7
    );
}

#[test]
fn search_respects_limit() {
    assert_eq!(db().search("living water", None, 3).unwrap().len(), 3);
    assert!(db().search("living water", None, 0).unwrap().is_empty());
}

#[test]
fn search_short_query_is_empty() {
    assert!(db().search("a", None, 50).unwrap().is_empty());
    assert!(db().search("  ", None, 50).unwrap().is_empty());
}

#[test]
fn search_treats_wildcards_literally() {
    assert!(db().search("%%", Some("NKJV"), 50).unwrap().is_empty());
    assert!(db().search("__", Some("NKJV"), 50).unwrap().is_empty());
}

#[test]
fn search_reference_form_returns_verse() {
    let hits = db().search("John 3:16", Some("NKJV"), 50).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].book.as_str(), hits[0].chapter, hits[0].verse),
        ("John", 3, 16)
    );
}

#[test]
fn search_reference_form_chapter_only() {
    let hits = db().search("Song of Solomon 4", Some("NKJV"), 50).unwrap();
    assert_eq!(hits.len(), 16);
}

#[test]
fn search_reference_form_numbered_book() {
    let hits = db().search("1 John 3:16", Some("NKJV"), 50).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].book, "1John");
}

#[test]
fn search_beginning_nkjv_count() {
    assert_eq!(
        db().search("beginning", Some("NKJV"), 1000).unwrap().len(),
        106
    );
}
