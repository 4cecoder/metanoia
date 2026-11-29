//! Decides which scraper serves a book. Port of the routing rules in
//! DeuterocanonRouting.kt, BookOfWisdomScraperRoutingTest and the default
//! BibleGateway selection in ScraperManager.kt.
//!
//! BibleHub is the secondary fallback for books BibleGateway serves. That
//! fallback chain is not modelled here yet.

use crate::gateway;
use crate::wikisource;

/// Books with no known free English source. Fetching one should report
/// "no source" rather than a generic network failure.
pub const NO_SOURCE_BOOKS: &[&str] = &[
    "Jubilees",
    "1Meqabyan",
    "2Meqabyan",
    "3Meqabyan",
    "Tegsas",
    "SirateTsion",
    "Tizaz",
    "Gitsiw",
    "Abtilis",
    "1Dominos",
    "2Dominos",
    "Qalementos",
    "Didasqalia",
];

/// The scraper that serves a book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// BibleGateway passage pages.
    BibleGateway,
    /// Wikisource KJV Apocrypha page (Tobit, Judith, Wisdom, Sirach).
    WikisourceApocrypha,
    /// Wikisource R.H. Charles Enoch, one page per chapter.
    WikisourceEnoch,
    /// No known source.
    NoSource,
}

/// Source for `book`. The version does not affect routing; Kotlin's
/// `supportsBook` ignores it too. It is kept so callers pass the full request.
pub fn source_for(book: &str, _version: &str) -> Source {
    if wikisource::apocrypha_books().any(|b| b == book) {
        Source::WikisourceApocrypha
    } else if book == wikisource::ENOCH_BOOK {
        Source::WikisourceEnoch
    } else if NO_SOURCE_BOOKS.contains(&book) || !gateway::supports_book(book) {
        Source::NoSource
    } else {
        Source::BibleGateway
    }
}

/// Message shown for a book in `NO_SOURCE_BOOKS`.
pub fn no_source_message(book: &str) -> String {
    format!(
        "No source available for {book}: this book has no known, freely accessible English translation online."
    )
}
