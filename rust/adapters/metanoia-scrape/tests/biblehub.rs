#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! BibleHub tests. Ported from the Kotlin suites:
//! BibleScraperTest, BibleScraperInterlinearUrlTest, BibleScraperSlugTest,
//! BibleScraperSnapshotParseTest. No test touches the network: every page
//! comes from `FakeFetcher` or a checked-in fixture under tests/fixtures.

use metanoia_scrape::biblehub::{
    interlinear_slug, parse_chapter_text, parse_interlinear, parse_lexicon,
    strongs_language_prefix, BibleHub,
};
use metanoia_scrape::error::Error;
use metanoia_scrape::fetch::FakeFetcher;

const GENESIS_1: &str = include_str!("fixtures/biblehub/genesis_1.html");
const CORINTHIANS_1: &str = include_str!("fixtures/biblehub/1_corinthians_1.html");

/// Mirrors `BOOKS` in mobile/.../models/BibleConstants.kt: (name, testament, isApocrypha).
const BOOKS: &[(&str, &str, bool)] = &[
    ("Genesis", "Old", false),
    ("Exodus", "Old", false),
    ("Leviticus", "Old", false),
    ("Numbers", "Old", false),
    ("Deuteronomy", "Old", false),
    ("Joshua", "Old", false),
    ("Judges", "Old", false),
    ("Ruth", "Old", false),
    ("1Samuel", "Old", false),
    ("2Samuel", "Old", false),
    ("1Kings", "Old", false),
    ("2Kings", "Old", false),
    ("1Chronicles", "Old", false),
    ("2Chronicles", "Old", false),
    ("Ezra", "Old", false),
    ("Nehemiah", "Old", false),
    ("Esther", "Old", false),
    ("Tobit", "Old", true),
    ("Judith", "Old", true),
    ("Job", "Old", false),
    ("Psalms", "Old", false),
    ("Proverbs", "Old", false),
    ("Ecclesiastes", "Old", false),
    ("SongofSolomon", "Old", false),
    ("Wisdom", "Old", true),
    ("Sirach", "Old", true),
    ("Isaiah", "Old", false),
    ("Jeremiah", "Old", false),
    ("Lamentations", "Old", false),
    ("Ezekiel", "Old", false),
    ("Daniel", "Old", false),
    ("Hosea", "Old", false),
    ("Joel", "Old", false),
    ("Amos", "Old", false),
    ("Obadiah", "Old", false),
    ("Jonah", "Old", false),
    ("Micah", "Old", false),
    ("Nahum", "Old", false),
    ("Habakkuk", "Old", false),
    ("Zephaniah", "Old", false),
    ("Haggai", "Old", false),
    ("Zechariah", "Old", false),
    ("Malachi", "Old", false),
    ("Enoch", "Old", false),
    ("Jubilees", "Old", false),
    ("1Meqabyan", "Old", false),
    ("2Meqabyan", "Old", false),
    ("3Meqabyan", "Old", false),
    ("Tegsas", "Old", false),
    ("SirateTsion", "Eth", false),
    ("Tizaz", "Eth", false),
    ("Gitsiw", "Eth", false),
    ("Abtilis", "Eth", false),
    ("1Dominos", "Eth", false),
    ("2Dominos", "Eth", false),
    ("Qalementos", "Eth", false),
    ("Didasqalia", "Eth", false),
    ("Matthew", "New", false),
    ("Mark", "New", false),
    ("Luke", "New", false),
    ("John", "New", false),
    ("Acts", "New", false),
    ("Romans", "New", false),
    ("1Corinthians", "New", false),
    ("2Corinthians", "New", false),
    ("Galatians", "New", false),
    ("Ephesians", "New", false),
    ("Philippians", "New", false),
    ("Colossians", "New", false),
    ("1Thessalonians", "New", false),
    ("2Thessalonians", "New", false),
    ("1Timothy", "New", false),
    ("2Timothy", "New", false),
    ("Titus", "New", false),
    ("Philemon", "New", false),
    ("Hebrews", "New", false),
    ("James", "New", false),
    ("1Peter", "New", false),
    ("2Peter", "New", false),
    ("1John", "New", false),
    ("2John", "New", false),
    ("3John", "New", false),
    ("Jude", "New", false),
    ("Revelation", "New", false),
];

const NUMBERED: &[(&str, &str)] = &[
    ("1Corinthians", "1_corinthians"),
    ("2Corinthians", "2_corinthians"),
    ("1Samuel", "1_samuel"),
    ("2Samuel", "2_samuel"),
    ("1Kings", "1_kings"),
    ("2Kings", "2_kings"),
    ("1Chronicles", "1_chronicles"),
    ("2Chronicles", "2_chronicles"),
    ("1Thessalonians", "1_thessalonians"),
    ("2Thessalonians", "2_thessalonians"),
    ("1Timothy", "1_timothy"),
    ("2Timothy", "2_timothy"),
    ("1Peter", "1_peter"),
    ("2Peter", "2_peter"),
    ("1John", "1_john"),
    ("2John", "2_john"),
    ("3John", "3_john"),
];

const UNNUMBERED: &[(&str, &str)] = &[
    ("Matthew", "matthew"),
    ("Mark", "mark"),
    ("Luke", "luke"),
    ("John", "john"),
    ("Acts", "acts"),
    ("Romans", "romans"),
    ("Galatians", "galatians"),
    ("Ephesians", "ephesians"),
    ("Philippians", "philippians"),
    ("Colossians", "colossians"),
    ("Titus", "titus"),
    ("Philemon", "philemon"),
    ("Hebrews", "hebrews"),
    ("James", "james"),
    ("Jude", "jude"),
    ("Revelation", "revelation"),
    ("Genesis", "genesis"),
    ("Psalms", "psalms"),
];

fn verse_counts(
    words: &[metanoia_scrape::biblehub::InterlinearWord],
) -> std::collections::BTreeMap<u16, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for w in words {
        *counts.entry(w.verse).or_insert(0) += 1;
    }
    counts
}

// ---- Slug mapping (BibleScraperSlugTest) ----

#[test]
fn numbered_books_get_underscore() {
    for (book, slug) in NUMBERED {
        assert_eq!(interlinear_slug(book), *slug, "slug for {book}");
    }
}

#[test]
fn unnumbered_books_stay_plain() {
    for (book, slug) in UNNUMBERED {
        assert_eq!(interlinear_slug(book), *slug, "slug for {book}");
    }
}

#[test]
fn spaces_removed() {
    assert_eq!(interlinear_slug("1 Corinthians"), "1_corinthians");
    assert_eq!(interlinear_slug("2 Samuel"), "2_samuel");
}

#[test]
fn song_of_solomon_maps_to_songs() {
    assert_eq!(interlinear_slug("Song of Solomon"), "songs");
    assert_eq!(interlinear_slug("SongofSolomon"), "songs");
}

#[test]
fn strongs_prefix_is_h_for_masoretic_books_and_g_otherwise() {
    assert_eq!(strongs_language_prefix("Genesis"), 'H');
    assert_eq!(strongs_language_prefix("Malachi"), 'H');
    assert_eq!(strongs_language_prefix("Matthew"), 'G');
    assert_eq!(strongs_language_prefix("Enoch"), 'G');
    // Kotlin looks up the exact BOOKS name, so a spaced name falls back to Greek.
    assert_eq!(strongs_language_prefix("Genesis 1"), 'G');
}

// ---- URLs and failure propagation (BibleScraperInterlinearUrlTest, BibleScraperTest) ----

#[test]
fn interlinear_builds_correct_url_for_every_book() {
    let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
    for (book, testament, apocrypha) in BOOKS {
        let words = hub
            .interlinear(book, 1)
            .unwrap_or_else(|e| panic!("{book}: {e}"));
        let url = hub.fetcher().urls().last().cloned().unwrap_or_default();
        assert!(
            url.starts_with("https://biblehub.com/interlinear/"),
            "URL for {book} was {url}"
        );
        // Kotlin only requires words for canonical BibleHub books (Old/New, not apocrypha).
        let canonical = (*testament == "Old" || *testament == "New") && !apocrypha;
        if canonical {
            assert!(!words.is_empty(), "{book} should parse at least one word");
        }
    }
    assert_eq!(hub.fetcher().urls().len(), BOOKS.len());
}

#[test]
fn numbered_books_use_underscored_slug() {
    for (book, slug) in NUMBERED {
        let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
        hub.interlinear(book, 1).unwrap();
        assert_eq!(
            hub.fetcher().urls(),
            vec![format!("https://biblehub.com/interlinear/{slug}/1.htm")],
            "URL for {book}"
        );
    }
}

#[test]
fn unnumbered_books_use_plain_slug() {
    for (book, slug) in UNNUMBERED {
        let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
        hub.interlinear(book, 1).unwrap();
        assert_eq!(
            hub.fetcher().urls(),
            vec![format!("https://biblehub.com/interlinear/{slug}/1.htm")],
            "URL for {book}"
        );
    }
}

#[test]
fn song_of_solomon_url_uses_songs_slug() {
    let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
    hub.interlinear("Song of Solomon", 1).unwrap();
    assert_eq!(
        hub.fetcher().urls(),
        vec!["https://biblehub.com/interlinear/songs/1.htm".to_string()]
    );
}

#[test]
fn interlinear_surfaces_http_error() {
    let hub = BibleHub::new(FakeFetcher::status(404));
    let err = hub.interlinear("1Corinthians", 1).unwrap_err();
    assert!(
        matches!(err, Error::Http { status: 404, .. }),
        "got {err:?}"
    );
}

#[test]
fn interlinear_surfaces_network_failure() {
    let hub = BibleHub::new(FakeFetcher::network_failure());
    let err = hub.interlinear("Genesis", 1).unwrap_err();
    assert!(matches!(err, Error::Network { .. }), "got {err:?}");
}

#[test]
fn chapter_text_surfaces_network_failure() {
    let hub = BibleHub::new(FakeFetcher::network_failure());
    let err = hub.chapter_text("Genesis", 1).unwrap_err();
    assert!(matches!(err, Error::Network { .. }), "got {err:?}");
}

#[test]
fn lexicon_surfaces_network_failure() {
    // "Genesis" is Old Testament, so this exercises the Hebrew lookup path.
    let hub = BibleHub::new(FakeFetcher::network_failure());
    let err = hub.lexicon("H430", Some("Genesis")).unwrap_err();
    assert!(matches!(err, Error::Network { .. }), "got {err:?}");
}

#[test]
fn lexicon_picks_language_from_book_or_strongs_prefix() {
    let hub = BibleHub::new(FakeFetcher::body("<html></html>"));
    let _ = hub.lexicon("H430", Some("Genesis"));
    let _ = hub.lexicon("G3972", None);
    let _ = hub.lexicon("H430", None);
    assert_eq!(
        hub.fetcher().urls(),
        vec![
            "https://biblehub.com/hebrew/430.htm".to_string(),
            "https://biblehub.com/greek/3972.htm".to_string(),
            "https://biblehub.com/hebrew/430.htm".to_string(),
        ]
    );
}

#[test]
fn lexicon_without_definition_is_an_error() {
    let hub = BibleHub::new(FakeFetcher::body("<html><body></body></html>"));
    let err = hub.lexicon("G3972", None).unwrap_err();
    assert_eq!(err, Error::NoDefinition("G3972".to_string()));
}

// ---- Fixture parsing (BibleScraperSnapshotParseTest) ----

#[test]
fn genesis1_parses_all_31_verses() {
    let hub = BibleHub::new(FakeFetcher::body(GENESIS_1));
    let counts = verse_counts(&hub.interlinear("Genesis", 1).unwrap());
    assert_eq!(counts.len(), 31);
    assert!(
        counts.get(&1).copied().unwrap_or(0) > 0,
        "Genesis 1:1 should have words"
    );
    assert!(
        counts.get(&31).copied().unwrap_or(0) > 0,
        "Genesis 1:31 should have words"
    );
}

#[test]
fn genesis1_first_hebrew_word_has_text_and_strongs() {
    let words = parse_interlinear(GENESIS_1, 'H');
    let first = words.first().expect("Genesis 1:1 has words");
    assert_eq!(first.verse, 1);
    assert_eq!(first.position, 0);
    assert!(
        first.original.starts_with('\u{5D1}'),
        "first word is bet: {:?}",
        first.original
    );
    assert_eq!(first.strongs, "H7225");
    assert_eq!(first.english, "In the beginning");
}

#[test]
fn first_corinthians1_parses_all_31_verses() {
    let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
    let counts = verse_counts(&hub.interlinear("1Corinthians", 1).unwrap());
    assert_eq!(counts.len(), 31);
    assert!(
        counts.get(&1).copied().unwrap_or(0) > 0,
        "1 Corinthians 1:1 should have words"
    );
    assert!(
        counts.get(&31).copied().unwrap_or(0) > 0,
        "1 Corinthians 1:31 should have words"
    );
}

#[test]
fn interlinear_words_include_original_text_and_strongs() {
    let hub = BibleHub::new(FakeFetcher::body(CORINTHIANS_1));
    let words = hub.interlinear("1Corinthians", 1).unwrap();
    let first = &words[0];
    assert_eq!(first.verse, 1);
    assert!(!first.original.is_empty(), "first word should be Greek");
    assert!(
        first.strongs.starts_with('G'),
        "first word strongs: {}",
        first.strongs
    );
    assert_eq!(first.original, "Παῦλος");
    assert_eq!(first.transliteration, "Paulos");
    assert_eq!(first.english, "Paul");
    assert_eq!(first.strongs, "G3972");
    assert_eq!(first.morphology, "N-NMS");
}

// ---- Chapter text (BibleHubTextScraper; no Kotlin fixture exists for /text/ pages) ----

#[test]
fn chapter_text_parses_verse_numbers_and_strips_markers() {
    let html = r#"<html><body><div class="chapter">
        <p><a href="/x.htm">1</a> In the beginning</p>
        <p>God<sup>2</sup> created  the heavens</p>
        <p>continued words</p>
        <p><a href="/x.htm">x</a> no number here</p>
    </div></body></html>"#;
    assert_eq!(
        parse_chapter_text(html),
        vec![
            (1, "In the beginning".to_string()),
            (2, "God created the heavens".to_string()),
            (2, "continued words".to_string()),
            // Kotlin: a link with a non-numeric label is still removed and the
            // text stays under the current verse.
            (2, "no number here".to_string()),
        ]
    );
}

#[test]
fn chapter_text_client_fetches_text_url() {
    let hub = BibleHub::new(FakeFetcher::body("<html></html>"));
    assert!(hub.chapter_text("Song of Solomon", 2).unwrap().is_empty());
    assert_eq!(
        hub.fetcher().urls(),
        vec!["https://biblehub.com/text/songs/2.htm".to_string()]
    );
}

// ---- Lexicon (BibleScraperTest path; parse covered inline) ----

#[test]
fn lexicon_parses_greek_lemma_translit_and_definition() {
    let html = r#"<html><body><div id="leftbox">
        <span class="greek">Παῦλος</span><span class="translit">Paulos</span>
        <div class="strongsnt">Paul, the apostle</div></div></body></html>"#;
    let lex = parse_lexicon(html, "greek").expect("definition present");
    assert_eq!(lex.language, "greek");
    assert_eq!(lex.lemma, "Παῦλος");
    assert_eq!(lex.transliteration, "Paulos");
    assert_eq!(lex.definition, "Paul, the apostle");
}

#[test]
fn lexicon_falls_back_to_leftbox_text_without_scripts_or_headings() {
    let html = r#"<html><body><div id="leftbox">
        <div class="vheading">Heading</div><script>var x=1;</script>
        Plain   definition</div></body></html>"#;
    let lex = parse_lexicon(html, "hebrew").expect("leftbox definition");
    assert_eq!(lex.definition, "Plain definition");
}

#[test]
fn strongs_prefix_ignores_spaces_in_book_names() {
    // Kotlin bug: "Song of Solomon" fell through to 'G'. It is a Hebrew book.
    assert_eq!(strongs_language_prefix("Song of Solomon"), 'H');
    assert_eq!(strongs_language_prefix("SongofSolomon"), 'H');
    assert_eq!(strongs_language_prefix("1 Samuel"), 'H');
    assert_eq!(strongs_language_prefix("1 John"), 'G');
}
