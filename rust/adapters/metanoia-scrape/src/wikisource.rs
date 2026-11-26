//! Wikisource scrapers for the deuterocanonical books (Tobit, Judith, Wisdom,
//! Sirach) and the Book of Enoch. Port of WikisourceApocryphaScraper.kt and
//! WikisourceEnochScraper.kt.

use scraper::{ElementRef, Html, Node, Selector};
use thiserror::Error;

use crate::error::Error as FetchError;
use crate::fetch::Fetcher;

const BASE: &str = "https://en.wikisource.org/wiki";

/// Books served from the KJV Apocrypha page, paired with their Wikisource slug.
const APOCRYPHA_SLUGS: &[(&str, &str)] = &[
    ("Tobit", "Tobit"),
    ("Judith", "Judith"),
    ("Wisdom", "Wisdom_of_Solomon"),
    ("Sirach", "Ecclesiasticus"),
];

/// Book name for the Book of Enoch (R.H. Charles, one page per chapter).
pub const ENOCH_BOOK: &str = "Enoch";

/// Books this module can source from the KJV Apocrypha page.
pub fn apocrypha_books() -> impl Iterator<Item = &'static str> {
    APOCRYPHA_SLUGS.iter().map(|(book, _)| *book)
}

#[derive(Debug, Error)]
pub enum WikisourceError {
    #[error("Wikisource apocrypha scraper does not support book '{0}'")]
    UnsupportedBook(String),
    #[error(transparent)]
    Fetch(#[from] FetchError),
}

/// KJV Apocrypha page for `book`, or `None` if this module does not serve it.
/// The page holds the whole book, so no chapter parameter is needed.
pub fn apocrypha_url(book: &str) -> Option<String> {
    APOCRYPHA_SLUGS
        .iter()
        .find(|(name, _)| *name == book)
        .map(|(_, slug)| format!("{BASE}/Bible_(King_James)/{slug}"))
}

/// Chapter page for Enoch, zero-padded to two digits as Wikisource names them.
pub fn enoch_url(chapter: u16) -> String {
    format!("{BASE}/The_Book_of_Enoch_(Charles)/Chapter_{chapter:02}")
}

/// Fetches the KJV Apocrypha page and returns the verses of `chapter`.
pub fn scrape_apocrypha_chapter(
    fetcher: &dyn Fetcher,
    book: &str,
    chapter: u16,
) -> Result<Vec<(u16, String)>, WikisourceError> {
    let url =
        apocrypha_url(book).ok_or_else(|| WikisourceError::UnsupportedBook(book.to_string()))?;
    let html = fetcher.get(&url)?;
    Ok(parse_apocrypha_chapter(&html, chapter))
}

/// Fetches one Enoch chapter page and returns its `(verse, text)` pairs.
pub fn scrape_enoch_chapter(
    fetcher: &dyn Fetcher,
    chapter: u16,
) -> Result<Vec<(u16, String)>, FetchError> {
    let html = fetcher.get(&enoch_url(chapter))?;
    Ok(parse_enoch_chapter(&html))
}

/// Verses of `chapter` from a KJV Apocrypha page. Each verse is a
/// `span.wst-verse` whose id is `chapter:verse`, and the verse text is the
/// first paragraph containing it, minus the leading superscript number.
pub fn parse_apocrypha_chapter(html: &str, chapter: u16) -> Vec<(u16, String)> {
    let doc = Html::parse_document(html);
    let verse_span = selector("span.wst-verse");
    let prefix = format!("{chapter}:");
    let mut out = Vec::new();

    for p in doc.select(&selector("p")) {
        let Some(span) = p.select(&verse_span).next() else {
            continue;
        };
        let Some(id) = span.value().attr("id") else {
            continue;
        };
        if !id.starts_with(&prefix) {
            continue;
        }
        let Some(verse) = id.rsplit(':').next().and_then(|v| v.parse::<u16>().ok()) else {
            continue;
        };
        let sup = span
            .select(&selector("sup"))
            .next()
            .map(text_of)
            .unwrap_or_default();
        let full = text_of(p);
        let text = full.strip_prefix(sup.as_str()).unwrap_or(&full).trim();
        if !text.is_empty() {
            out.push((verse, text.to_string()));
        }
    }

    out
}

/// Verses of one Enoch chapter. Verse numbers are plain text ("1. ...", "2. ..."),
/// so the paragraph text is joined and split on `<digits>. ` markers.
pub fn parse_enoch_chapter(html: &str) -> Vec<(u16, String)> {
    let doc = Html::parse_document(html);
    let paragraphs = selector("div#mw-content-text p");
    let full = doc
        .select(&paragraphs)
        .map(text_of)
        .collect::<Vec<_>>()
        .join(" ");

    let markers = verse_markers(&full);
    let mut out = Vec::new();
    for (i, &(_, text_start, verse)) in markers.iter().enumerate() {
        let text_end = markers.get(i + 1).map_or(full.len(), |next| next.0);
        if text_start >= text_end {
            continue;
        }
        let text = full[text_start..text_end].trim();
        if !text.is_empty() {
            out.push((verse, text.to_string()));
        }
    }
    out
}

/// Finds `(?:^|\s)(\d{1,3})\.\s+` matches, left to right and non-overlapping.
/// Returns `(match_start, match_end, verse)` for each match. `match_end` is the
/// first byte after the trailing whitespace. Markers are ASCII, so every index
/// returned is a char boundary.
fn verse_markers(s: &str) -> Vec<(usize, usize, u16)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    while start <= b.len() {
        let mut found = None;
        // `^` alternative: the digits begin at the start of the string.
        if start == 0 {
            found = marker_at(b, 0);
        }
        // `\s` alternative: the whitespace at `start` is consumed, digits follow.
        if found.is_none() && start < b.len() && b[start].is_ascii_whitespace() {
            found = marker_at(b, start + 1);
        }
        match found {
            Some((end, verse)) => {
                out.push((start, end, verse));
                start = end;
            }
            None => start += 1,
        }
    }
    out
}

/// Tries `\d{1,3}\.\s+` with the digits starting at `digits_at`. Returns the
/// end of the match and the verse number.
fn marker_at(b: &[u8], digits_at: usize) -> Option<(usize, u16)> {
    let run = b[digits_at.min(b.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if !(1..=3).contains(&run) {
        return None;
    }
    let dot = digits_at + run;
    if b.get(dot) != Some(&b'.') {
        return None;
    }
    let mut end = dot + 1;
    while b.get(end).is_some_and(u8::is_ascii_whitespace) {
        end += 1;
    }
    if end == dot + 1 {
        return None;
    }
    let verse = std::str::from_utf8(&b[digits_at..dot]).ok()?.parse().ok()?;
    Some((end, verse))
}

#[allow(
    clippy::expect_used,
    reason = "selectors are compile-time constants covered by tests"
)]
fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("static CSS selector is valid")
}

/// Jsoup-style `text()`: all descendant text, `<br>` as a space, whitespace
/// collapsed and trimmed. Nothing is skipped here, so `sup` text is kept.
fn text_of(el: ElementRef) -> String {
    let mut raw = String::new();
    collect_text(el, &mut raw);
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_text(el: ElementRef, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) if e.name() == "br" => out.push(' '),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_text(child_el, out);
                }
            }
            _ => {}
        }
    }
}
