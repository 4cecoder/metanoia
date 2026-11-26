#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Reference parsing and Display. No Kotlin equivalent exists yet; the Kotlin
//! app only had BIBLE_ABBREVIATIONS. Behaviour here is the Rust spec.

use metanoia_core::reference::{Reference, ReferenceError, VerseRange};

fn parse(s: &str) -> Reference {
    Reference::parse(s).unwrap_or_else(|e| panic!("{s:?} should parse: {e}"))
}

#[test]
fn parses_single_verse() {
    let r = parse("John 3:16");
    assert_eq!(r.book, "John");
    assert_eq!(r.chapter, 3);
    assert_eq!(r.verses, Some(VerseRange { start: 16, end: 16 }));
}

#[test]
fn parses_numbered_book_with_abbreviation_and_range() {
    let r = parse("1 Jn 1:1-3");
    assert_eq!(r.book, "1John");
    assert_eq!(r.chapter, 1);
    assert_eq!(r.verses, Some(VerseRange { start: 1, end: 3 }));
}

#[test]
fn parses_numbered_book_without_space() {
    assert_eq!(parse("1jn 1:1-3").book, "1John");
}

#[test]
fn parses_whole_chapter() {
    let r = parse("Gen 1");
    assert_eq!(r.book, "Genesis");
    assert_eq!(r.chapter, 1);
    assert_eq!(r.verses, None);
}

#[test]
fn parses_multiword_book_name_to_canonical_form() {
    assert_eq!(parse("Song of Solomon 2:1").book, "SongofSolomon");
}

#[test]
fn single_chapter_book_treats_bare_number_as_verse() {
    let r = parse("Jude 3");
    assert_eq!(r.book, "Jude");
    assert_eq!(r.chapter, 1);
    assert_eq!(r.verses, Some(VerseRange { start: 3, end: 3 }));
}

#[test]
fn book_match_is_case_insensitive() {
    assert_eq!(parse("JOHN 3:16").book, "John");
}

#[test]
fn verse_range_within_chapter() {
    let r = parse("Jn 3:16-18");
    assert_eq!(r.verses, Some(VerseRange { start: 16, end: 18 }));
}

#[test]
fn deuterocanonical_book_is_recognised() {
    let r = parse("Tobit 14:1");
    assert_eq!(r.book, "Tobit");
    assert_eq!(r.chapter, 14);
}

#[test]
fn display_formats_canonical_reference() {
    assert_eq!(parse("John 3:16").to_string(), "John 3:16");
    assert_eq!(parse("1 Jn 1:1-3").to_string(), "1 John 1:1-3");
    assert_eq!(parse("Genesis 1").to_string(), "Genesis 1");
    assert_eq!(
        parse("Song of Solomon 2:1").to_string(),
        "Song of Solomon 2:1"
    );
}

#[test]
fn display_round_trips_through_parse() {
    for s in [
        "John 3:16",
        "1 John 1:1-3",
        "Genesis 1",
        "Song of Solomon 2:1",
        "Tobit 14:1-3",
    ] {
        let r = parse(s);
        assert_eq!(parse(&r.to_string()), r, "round trip {s}");
    }
}

#[test]
fn rejects_empty_input() {
    assert_eq!(Reference::parse("   "), Err(ReferenceError::EmptyInput));
}

#[test]
fn rejects_unknown_book() {
    assert!(matches!(
        Reference::parse("Foo 1:1"),
        Err(ReferenceError::UnknownBook(_))
    ));
}

#[test]
fn rejects_missing_chapter() {
    assert!(Reference::parse("John").is_err());
}

#[test]
fn rejects_chapter_out_of_range() {
    assert!(matches!(
        Reference::parse("John 22:1"),
        Err(ReferenceError::ChapterOutOfRange {
            chapter: 22,
            max: 21,
            ..
        })
    ));
    assert!(matches!(
        Reference::parse("Tobit 15:1"),
        Err(ReferenceError::ChapterOutOfRange { .. })
    ));
}

#[test]
fn rejects_zero_verse_and_reversed_range() {
    assert!(matches!(
        Reference::parse("John 3:0"),
        Err(ReferenceError::Malformed(_))
    ));
    assert!(matches!(
        Reference::parse("John 3:5-2"),
        Err(ReferenceError::Malformed(_))
    ));
}

#[test]
fn rejects_zero_chapter() {
    assert!(matches!(
        Reference::parse("John 0:1"),
        Err(ReferenceError::ChapterOutOfRange { .. })
    ));
}

#[test]
fn from_str_matches_parse() {
    let r: Reference = "John 3:16".parse().unwrap();
    assert_eq!(r, parse("John 3:16"));
}
