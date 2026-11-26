#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! BibleGateway tests. Ported from BibleGatewayScraperTest.kt. Every page
//! comes from `FakeFetcher` or a checked-in fixture under tests/fixtures/gateway.

use metanoia_scrape::error::Error;
use metanoia_scrape::fetch::FakeFetcher;
use metanoia_scrape::gateway::{parse_chapter, passage_url, scrape_chapter, supports_book};

const GENESIS_1: &str = include_str!("fixtures/gateway/Genesis_1_NKJV.html");
const ISAIAH_53: &str = include_str!("fixtures/gateway/Isaiah_53_NKJV.html");
const JOHN_3: &str = include_str!("fixtures/gateway/John_3_NKJV.html");
const MATTHEW_1: &str = include_str!("fixtures/gateway/Matthew_1_NKJV.html");
const PSALMS_23: &str = include_str!("fixtures/gateway/Psalms_23_NKJV.html");
const ROMANS_8: &str = include_str!("fixtures/gateway/Romans_8_NKJV.html");

fn verse_nums(verses: &[(u16, String)]) -> Vec<u16> {
    verses.iter().map(|(n, _)| *n).collect()
}

fn text_of(verses: &[(u16, String)], verse: u16) -> &str {
    verses
        .iter()
        .find(|(n, _)| *n == verse)
        .map(|(_, t)| t.as_str())
        .expect("verse present")
}

#[test]
fn passage_url_matches_kotlin_request() {
    assert_eq!(
        passage_url("John", 3, "NKJV"),
        "https://www.biblegateway.com/passage/?search=John+3&version=NKJV&interface=print"
    );
}

#[test]
fn standard_books_are_supported() {
    for book in ["Genesis", "Psalms", "Matthew", "Romans"] {
        assert!(supports_book(book), "{book} should be supported");
    }
}

#[test]
fn apocrypha_and_ethiopian_books_are_not_supported() {
    for book in [
        "Tobit",
        "Judith",
        "Wisdom",
        "Sirach",
        "Enoch",
        "1Meqabyan",
        "Jubilees",
        "Didasqalia",
    ] {
        assert!(!supports_book(book), "{book} should not be supported");
    }
}

#[test]
fn genesis_1_has_31_sequential_verses() {
    let verses = parse_chapter(GENESIS_1);
    assert_eq!(verse_nums(&verses), (1..=31).collect::<Vec<u16>>());
    assert!(text_of(&verses, 1).contains("In the beginning"));
    for (n, text) in &verses {
        assert!(!text.trim().is_empty(), "verse {n} is blank");
    }
}

#[test]
fn john_3_has_36_verses() {
    let verses = parse_chapter(JOHN_3);
    assert_eq!(verses.len(), 36);
    assert_eq!(verses.first().map(|v| v.0), Some(1));
    assert_eq!(verses.last().map(|v| v.0), Some(36));
}

#[test]
fn john_3_16_nkjv_text_matches_kotlin_output() {
    let verses = parse_chapter(JOHN_3);
    assert_eq!(
        text_of(&verses, 16),
        "For God so loved the world that He gave His only begotten Son, that whoever believes in Him should not perish but have everlasting life."
    );
}

#[test]
fn psalms_23_has_six_verses() {
    let verses = parse_chapter(PSALMS_23);
    assert_eq!(verses.len(), 6);
    assert_eq!(verses.first().map(|v| v.0), Some(1));
    assert_eq!(verses.last().map(|v| v.0), Some(6));
}

#[test]
fn psalm_23_1_drops_heading_and_cross_reference_markers() {
    let verses = parse_chapter(PSALMS_23);
    let v1 = text_of(&verses, 1);
    assert!(v1.starts_with("The Lord is my shepherd;"), "got {v1:?}");
    assert!(!v1.contains("A Psalm of David"), "heading leaked: {v1:?}");
    assert!(!v1.contains("(A)"), "cross-reference marker leaked: {v1:?}");
    assert!(!v1.contains("23"), "chapter number leaked: {v1:?}");
}

#[test]
fn isaiah_53_has_twelve_verses() {
    let verses = parse_chapter(ISAIAH_53);
    assert_eq!(verses.len(), 12);
    assert_eq!(verses.last().map(|v| v.0), Some(12));
}

#[test]
fn matthew_1_has_25_verses() {
    let verses = parse_chapter(MATTHEW_1);
    assert_eq!(verses.len(), 25);
    assert_eq!(verses.last().map(|v| v.0), Some(25));
}

#[test]
fn romans_8_has_39_verses() {
    let verses = parse_chapter(ROMANS_8);
    assert_eq!(verses.len(), 39);
    assert_eq!(verses.last().map(|v| v.0), Some(39));
}

#[test]
fn verse_numbers_come_from_class_names() {
    let verses = parse_chapter(GENESIS_1);
    for n in [1u16, 10, 20, 31] {
        assert_eq!(verses[usize::from(n) - 1].0, n);
    }
}

#[test]
fn verse_numbers_are_removed_from_text() {
    for (n, text) in parse_chapter(GENESIS_1) {
        assert!(
            !text.trim().starts_with(&n.to_string()),
            "verse {n} starts with its number: {text:?}"
        );
    }
}

#[test]
fn spans_for_one_verse_are_joined_with_a_space() {
    let html = r#"<div class="passage-text">
        <span class="text Gen-1-2">first part</span>
        <span class="text Gen-1-2">second part</span>
    </div>"#;
    assert_eq!(
        parse_chapter(html),
        vec![(2, "first part second part".to_string())]
    );
}

#[test]
fn footnote_and_versenum_markers_are_stripped_and_br_is_a_space() {
    let html = r#"<div class="passage-text">
        <span class="text Gen-1-1"><sup class="versenum">1 </sup>In<sup class="crossreference">(A)</sup> the<br/>beginning</span>
    </div>"#;
    assert_eq!(
        parse_chapter(html),
        vec![(1, "In the beginning".to_string())]
    );
}

#[test]
fn empty_verses_and_unnumbered_spans_are_skipped() {
    let html = r#"<div class="passage-text">
        <span class="text Gen-1-1">   </span>
        <span class="text">no verse number</span>
        <span class="text Gen-1-2">kept</span>
    </div>"#;
    assert_eq!(parse_chapter(html), vec![(2, "kept".to_string())]);
}

#[test]
fn headings_are_removed_with_their_spans() {
    let html = r#"<div class="passage-text">
        <h4><span class="text Ps-23-1">A Psalm of David.</span></h4>
        <span class="text Ps-23-1">The Lord</span>
    </div>"#;
    assert_eq!(parse_chapter(html), vec![(1, "The Lord".to_string())]);
}

#[test]
fn scrape_chapter_requests_passage_url_and_parses() {
    let fetcher = FakeFetcher::body(JOHN_3);
    let verses = scrape_chapter(&fetcher, "John", 3, "NKJV").unwrap();
    assert_eq!(verses.len(), 36);
    assert_eq!(
        fetcher.urls(),
        vec!["https://www.biblegateway.com/passage/?search=John+3&version=NKJV&interface=print"]
    );
}

#[test]
fn scrape_chapter_surfaces_http_error() {
    let fetcher = FakeFetcher::status(404);
    let err = scrape_chapter(&fetcher, "John", 3, "NKJV").unwrap_err();
    assert!(
        matches!(err, Error::Http { status: 404, .. }),
        "got {err:?}"
    );
}

#[test]
fn scrape_chapter_surfaces_network_failure() {
    let fetcher = FakeFetcher::network_failure();
    let err = scrape_chapter(&fetcher, "John", 3, "NKJV").unwrap_err();
    assert!(matches!(err, Error::Network { .. }), "got {err:?}");
}
