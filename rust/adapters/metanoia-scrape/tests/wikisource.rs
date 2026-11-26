#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Wikisource tests. Ported from WikisourceApocryphaScraperTest.kt,
//! WikisourceEnochScraperTest.kt and BookOfWisdomScraperRoutingTest.kt.
//! Fixtures under tests/fixtures/wikisource are verbatim excerpts of the
//! real pages, as the Kotlin tests recorded them.

use metanoia_scrape::error::Error;
use metanoia_scrape::fetch::FakeFetcher;
use metanoia_scrape::wikisource::{
    apocrypha_url, enoch_url, parse_apocrypha_chapter, parse_enoch_chapter,
    scrape_apocrypha_chapter, scrape_enoch_chapter, WikisourceError,
};

const TOBIT_1: &str = include_str!("fixtures/wikisource/tobit_1_excerpt.html");
const WISDOM_1: &str = include_str!("fixtures/wikisource/wisdom_1_excerpt.html");
const ENOCH_1: &str = include_str!("fixtures/wikisource/enoch_1_excerpt.html");

#[test]
fn apocrypha_urls_use_wikisource_slugs() {
    assert_eq!(
        apocrypha_url("Tobit").as_deref(),
        Some("https://en.wikisource.org/wiki/Bible_(King_James)/Tobit")
    );
    assert_eq!(
        apocrypha_url("Wisdom").as_deref(),
        Some("https://en.wikisource.org/wiki/Bible_(King_James)/Wisdom_of_Solomon")
    );
    assert_eq!(
        apocrypha_url("Sirach").as_deref(),
        Some("https://en.wikisource.org/wiki/Bible_(King_James)/Ecclesiasticus")
    );
    assert_eq!(apocrypha_url("Genesis"), None);
}

#[test]
fn enoch_chapter_urls_are_zero_padded() {
    assert_eq!(
        enoch_url(7),
        "https://en.wikisource.org/wiki/The_Book_of_Enoch_(Charles)/Chapter_07"
    );
    assert_eq!(
        enoch_url(108),
        "https://en.wikisource.org/wiki/The_Book_of_Enoch_(Charles)/Chapter_108"
    );
}

#[test]
fn tobit_chapter_1_returns_only_chapter_1_verses() {
    let verses = parse_apocrypha_chapter(TOBIT_1, 1);
    assert_eq!(
        verses.iter().map(|v| v.0).collect::<Vec<_>>(),
        vec![1, 2, 3, 22]
    );
    assert!(verses[0].1.starts_with("The book of the words of Tobit"));
    assert!(!verses[0].1.starts_with('1'), "superscript number leaked");
    assert!(verses[3].1.contains("Achiacharus"));
    assert!(verses.iter().all(|v| !v.1.contains("Pentecost")));
}

#[test]
fn tobit_chapter_2_only_returns_chapter_2() {
    let verses = parse_apocrypha_chapter(TOBIT_1, 2);
    assert_eq!(verses.len(), 1);
    assert_eq!(verses[0].0, 1);
    assert!(verses[0].1.contains("Pentecost"));
}

#[test]
fn wisdom_chapter_1_parses_three_verses() {
    let verses = parse_apocrypha_chapter(WISDOM_1, 1);
    assert_eq!(verses.len(), 3);
    assert_eq!(verses[0].0, 1);
    assert!(verses[0].1.contains("Love righteousness"));
    assert_eq!(verses[1].0, 2);
    assert!(verses[1].1.contains("tempt him not"));
    assert_eq!(verses[2].0, 3);
    assert!(verses[2].1.contains("froward thoughts"));
}

#[test]
fn scrape_apocrypha_fetches_book_page_and_parses_chapter() {
    let fetcher = FakeFetcher::body(TOBIT_1);
    let verses = scrape_apocrypha_chapter(&fetcher, "Tobit", 1).unwrap();
    assert_eq!(verses.len(), 4);
    assert_eq!(
        fetcher.urls(),
        vec!["https://en.wikisource.org/wiki/Bible_(King_James)/Tobit"]
    );
}

#[test]
fn scrape_apocrypha_rejects_unsupported_book_without_fetching() {
    let fetcher = FakeFetcher::body(TOBIT_1);
    let err = scrape_apocrypha_chapter(&fetcher, "Genesis", 1).unwrap_err();
    assert!(
        matches!(&err, WikisourceError::UnsupportedBook(b) if b == "Genesis"),
        "got {err:?}"
    );
    assert!(err.to_string().contains("Genesis"));
    assert!(fetcher.urls().is_empty());
}

#[test]
fn scrape_apocrypha_propagates_network_failure() {
    let fetcher = FakeFetcher::network_failure();
    let err = scrape_apocrypha_chapter(&fetcher, "Wisdom", 1).unwrap_err();
    assert!(
        matches!(err, WikisourceError::Fetch(Error::Network { .. })),
        "got {err:?}"
    );
}

#[test]
fn enoch_chapter_1_splits_numbered_prose_into_verses() {
    let verses = parse_enoch_chapter(ENOCH_1);
    assert_eq!(
        verses.iter().map(|v| v.0).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
    assert!(verses[0]
        .1
        .starts_with("The words of the blessing of Enoch"));
    assert!(verses[1].1.starts_with("And he took up his parable"));
    // Verse 4's poetic continuation lines have no marker of their own and
    // must stay with verse 4.
    assert!(verses[3].1.contains("Mount Sinai"));
    assert!(verses[3].1.contains("appear from His camp"));
    assert!(verses[3].1.contains("heaven"));
    assert!(verses[4]
        .1
        .starts_with("And all shall be smitten with fear"));
    assert!(verses[4].1.contains("Watchers shall quake"));
}

#[test]
fn enoch_markers_need_one_to_three_digits_and_whitespace_before_them() {
    let html = r#"<div id="mw-content-text"><p>1. a 1234. b 2. c</p></div>"#;
    let verses = parse_enoch_chapter(html);
    assert_eq!(
        verses,
        vec![(1, "a 1234. b".to_string()), (2, "c".to_string())]
    );
}

#[test]
fn enoch_scrape_fetches_padded_chapter_url() {
    let fetcher = FakeFetcher::body(ENOCH_1);
    let verses = scrape_enoch_chapter(&fetcher, 7).unwrap();
    assert_eq!(verses.len(), 5);
    assert_eq!(
        fetcher.urls(),
        vec!["https://en.wikisource.org/wiki/The_Book_of_Enoch_(Charles)/Chapter_07"]
    );
}

#[test]
fn enoch_scrape_surfaces_network_failure() {
    let fetcher = FakeFetcher::network_failure();
    let err = scrape_enoch_chapter(&fetcher, 1).unwrap_err();
    assert!(matches!(err, Error::Network { .. }), "got {err:?}");
}
