#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Routing tests. Ported from DeuterocanonRoutingTest.kt and the routing
//! half of BookOfWisdomScraperRoutingTest.kt. ScraperManagerTest is not
//! ported here; see the routing module docs.

use std::collections::BTreeSet;

use metanoia_scrape::gateway;
use metanoia_scrape::routing::{no_source_message, source_for, Source, NO_SOURCE_BOOKS};
use metanoia_scrape::wikisource;

/// The 18 deuterocanonical/Ethiopian books with no verse text in bible.db.
const GAP_BOOKS: &[&str] = &[
    "Tobit",
    "Judith",
    "1Meqabyan",
    "2Meqabyan",
    "3Meqabyan",
    "Tegsas",
    "Wisdom",
    "Sirach",
    "Enoch",
    "Jubilees",
    "SirateTsion",
    "Tizaz",
    "Gitsiw",
    "Abtilis",
    "1Dominos",
    "2Dominos",
    "Qalementos",
    "Didasqalia",
];

#[test]
fn no_source_books_are_thirteen_distinct_names() {
    let set: BTreeSet<&str> = NO_SOURCE_BOOKS.iter().copied().collect();
    assert_eq!(NO_SOURCE_BOOKS.len(), 13);
    assert_eq!(set.len(), 13);
}

#[test]
fn scraped_books_and_no_source_books_cover_all_gap_books_exactly() {
    let mut covered: BTreeSet<&str> = NO_SOURCE_BOOKS.iter().copied().collect();
    covered.extend(wikisource::apocrypha_books());
    covered.insert(wikisource::ENOCH_BOOK);
    let gap: BTreeSet<&str> = GAP_BOOKS.iter().copied().collect();
    assert_eq!(covered, gap);
}

#[test]
fn no_source_books_are_not_scraped_by_wikisource() {
    for book in NO_SOURCE_BOOKS {
        assert_eq!(source_for(book, "NKJV"), Source::NoSource, "{book}");
        assert_eq!(wikisource::apocrypha_url(book), None, "{book}");
    }
}

#[test]
fn gateway_rejects_exactly_the_gap_books() {
    for book in GAP_BOOKS {
        assert!(
            !gateway::supports_book(book),
            "{book} should not be on gateway"
        );
    }
    for book in ["Genesis", "Psalms", "Matthew", "Romans", "Revelation"] {
        assert!(gateway::supports_book(book), "{book} should be on gateway");
    }
}

#[test]
fn apocrypha_books_route_to_wikisource() {
    for book in ["Tobit", "Judith", "Wisdom", "Sirach"] {
        assert_eq!(
            source_for(book, "NKJV"),
            Source::WikisourceApocrypha,
            "{book}"
        );
    }
}

#[test]
fn wisdom_is_wikisource_and_not_no_source() {
    assert!(wikisource::apocrypha_books().any(|b| b == "Wisdom"));
    assert!(!NO_SOURCE_BOOKS.contains(&"Wisdom"));
    assert_eq!(source_for("Wisdom", "NKJV"), Source::WikisourceApocrypha);
}

#[test]
fn enoch_routes_to_wikisource_enoch() {
    assert_eq!(source_for("Enoch", "NKJV"), Source::WikisourceEnoch);
}

#[test]
fn canonical_books_route_to_gateway() {
    for book in ["Genesis", "Psalms", "John", "Romans"] {
        assert_eq!(source_for(book, "NKJV"), Source::BibleGateway, "{book}");
    }
}

#[test]
fn routing_does_not_depend_on_version() {
    for book in ["Wisdom", "Enoch", "Jubilees", "John"] {
        assert_eq!(source_for(book, "NKJV"), source_for(book, "KJV"), "{book}");
    }
}

#[test]
fn no_source_message_names_the_book_and_says_no_known_source() {
    let message = no_source_message("Jubilees");
    assert!(message.contains("Jubilees"));
    assert!(message.contains("no known"));
}
