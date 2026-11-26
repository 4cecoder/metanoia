#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Port of DeepLinkTest.kt (mobile/app/src/test/.../bible/DeepLinkTest.kt).
//! Every Kotlin assertion is mirrored here. `parse_parts` takes already-split
//! scheme/host/path segments, the same split the Kotlin code uses for JVM tests.

use metanoia_core::deeplink::parse_parts;
use metanoia_core::reference::{Reference, VerseRange};

fn single(v: u32) -> Option<VerseRange> {
    Some(VerseRange { start: v, end: v })
}

fn expect_ok(r: Option<Reference>) -> Reference {
    r.expect("expected a resolved deep link")
}

// Custom scheme: metanoia://bible/<book>/<chapter>[/<verse>]

#[test]
fn custom_scheme_book_chapter_verse() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["John", "3", "16"],
    ));
    assert_eq!(r.book, "John");
    assert_eq!(r.chapter, 3);
    assert_eq!(r.verses, single(16));
}

#[test]
fn custom_scheme_book_chapter_only_verse_is_none() {
    let r = expect_ok(parse_parts(Some("metanoia"), Some("bible"), &["John", "3"]));
    assert_eq!(r.book, "John");
    assert_eq!(r.chapter, 3);
    assert_eq!(r.verses, None);
}

#[test]
fn custom_scheme_case_insensitive_book_name() {
    let r = expect_ok(parse_parts(
        Some("METANOIA"),
        Some("BIBLE"),
        &["john", "3", "16"],
    ));
    assert_eq!(r.book, "John");
}

#[test]
fn custom_scheme_wrong_host_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("verse"), &["John", "3", "16"]),
        None
    );
}

// HTTPS App Link: https://<any-host>/bible/<book>/<chapter>[/<verse>]

#[test]
fn https_scheme_book_chapter_verse() {
    let r = expect_ok(parse_parts(
        Some("https"),
        Some("metanoia.bytecats.codes"),
        &["bible", "John", "3", "16"],
    ));
    assert_eq!(r.book, "John");
    assert_eq!(r.chapter, 3);
    assert_eq!(r.verses, single(16));
}

#[test]
fn http_scheme_also_accepted() {
    let r = expect_ok(parse_parts(
        Some("http"),
        Some("example.com"),
        &["bible", "John", "3", "16"],
    ));
    assert_eq!(r.book, "John");
}

#[test]
fn https_host_is_not_checked_any_host_works() {
    let r = expect_ok(parse_parts(
        Some("https"),
        Some("some-random-unrelated-domain.example"),
        &["bible", "John", "3", "16"],
    ));
    assert_eq!(r.book, "John");
}

#[test]
fn https_missing_bible_prefix_returns_none() {
    assert_eq!(
        parse_parts(
            Some("https"),
            Some("metanoia.bytecats.codes"),
            &["John", "3", "16"]
        ),
        None
    );
}

// Book resolution: canonical names, abbreviations, case, numeric prefixes

#[test]
fn book_resolution_numeric_prefix_canonical_name() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["1Samuel", "1", "1"],
    ));
    assert_eq!(r.book, "1Samuel");
}

#[test]
fn book_resolution_no_space_canonical_name() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["SongofSolomon", "1", "1"],
    ));
    assert_eq!(r.book, "SongofSolomon");
}

#[test]
fn book_resolution_abbreviation_fallback() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["jn", "3", "16"],
    ));
    assert_eq!(r.book, "John");
}

#[test]
fn book_resolution_numeric_abbreviation() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["1sam", "1", "1"],
    ));
    assert_eq!(r.book, "1Samuel");
}

#[test]
fn book_resolution_unknown_book_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["NotARealBook", "1", "1"]),
        None
    );
}

// Chapter / verse validation

#[test]
fn chapter_out_of_range_returns_none() {
    // John has 21 chapters.
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John", "22"]),
        None
    );
}

#[test]
fn chapter_zero_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John", "0"]),
        None
    );
}

#[test]
fn chapter_non_numeric_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John", "three"]),
        None
    );
}

#[test]
fn verse_non_numeric_when_present_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John", "3", "sixteen"]),
        None
    );
}

#[test]
fn verse_zero_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John", "3", "0"]),
        None
    );
}

// Malformed input

#[test]
fn missing_chapter_returns_none() {
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["John"]),
        None
    );
}

#[test]
fn empty_path_returns_none() {
    assert_eq!(parse_parts(Some("metanoia"), Some("bible"), &[]), None);
}

#[test]
fn unrelated_scheme_returns_none() {
    assert_eq!(
        parse_parts(Some("ftp"), Some("bible"), &["John", "3", "16"]),
        None
    );
}

#[test]
fn null_scheme_or_host_returns_none() {
    assert_eq!(parse_parts(None, Some("bible"), &["John", "3", "16"]), None);
    assert_eq!(
        parse_parts(Some("metanoia"), None, &["John", "3", "16"]),
        None
    );
}

// Source-derived (no Kotlin assertion): behaviour read from DeepLink.kt.

#[test]
fn source_derived_chapter_bounds_use_each_books_own_count() {
    // Genesis has 50 chapters, Jude has 1.
    assert!(parse_parts(Some("metanoia"), Some("bible"), &["Genesis", "50"]).is_some());
    assert_eq!(
        parse_parts(Some("metanoia"), Some("bible"), &["Jude", "2"]),
        None
    );
}

#[test]
fn source_derived_abbreviation_is_case_insensitive() {
    let r = expect_ok(parse_parts(
        Some("metanoia"),
        Some("bible"),
        &["JN", "3", "16"],
    ));
    assert_eq!(r.book, "John");
}
