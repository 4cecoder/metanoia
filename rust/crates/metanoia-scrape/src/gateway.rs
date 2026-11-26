//! BibleGateway passage scraper. Port of BibleGatewayScraper.kt.
//!
//! Verse text lives in `span.text` elements whose class ends in
//! `-<verse>` (e.g. `text John-3-16`). Footnote, cross-reference and
//! verse-number markers are stripped, headings are dropped, and multiple
//! spans for one verse are joined with a single space.

use std::collections::BTreeMap;

use scraper::{ElementRef, Html, Node, Selector};

use crate::error::Result;
use crate::fetch::Fetcher;

pub const HOST: &str = "www.biblegateway.com";

/// Books BibleGateway has no passage page for. Mirrors `supportsBook` in
/// BibleGatewayScraper.kt. Enoch is included here; it is served by Wikisource.
const UNSUPPORTED_BOOKS: &[&str] = &[
    "Tobit",
    "Judith",
    "Wisdom",
    "Sirach",
    "Enoch",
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

/// Passage URL, byte-for-byte what the Kotlin scraper requests (no encoding).
pub fn passage_url(book: &str, chapter: u16, version: &str) -> String {
    format!("https://{HOST}/passage/?search={book}+{chapter}&version={version}&interface=print")
}

/// False for apocryphal and Ethiopian-canon books that BibleGateway lacks.
pub fn supports_book(book: &str) -> bool {
    !UNSUPPORTED_BOOKS.contains(&book)
}

/// Fetches one passage page and returns `(verse, text)` pairs in verse order.
/// Verses with no text are omitted. Fetch errors propagate unchanged.
pub fn scrape_chapter(
    fetcher: &dyn Fetcher,
    book: &str,
    chapter: u16,
    version: &str,
) -> Result<Vec<(u16, String)>> {
    let html = fetcher.get(&passage_url(book, chapter, version))?;
    Ok(parse_chapter(&html))
}

/// Extracts verses from a BibleGateway print-passage page.
pub fn parse_chapter(html: &str) -> Vec<(u16, String)> {
    let doc = Html::parse_document(html);
    let mut verses: BTreeMap<u16, String> = BTreeMap::new();

    for span in doc.select(&passage_span_selector()) {
        if has_heading_ancestor(span) {
            continue;
        }
        let Some(verse) = verse_number(span) else {
            continue;
        };
        let text = text_of(span);
        if text.is_empty() {
            continue;
        }
        let entry = verses.entry(verse).or_default();
        if !entry.is_empty() {
            entry.push(' ');
        }
        entry.push_str(&text);
    }

    verses.into_iter().collect()
}

#[allow(
    clippy::expect_used,
    reason = "selector is a compile-time constant covered by tests"
)]
fn passage_span_selector() -> Selector {
    Selector::parse("div.passage-text span.text").expect("static CSS selector is valid")
}

/// Trailing `-<digits>` of the class attribute, as in Kotlin's `-(\d+)$`.
fn verse_number(span: ElementRef) -> Option<u16> {
    let class = span.value().attr("class")?;
    let idx = class.rfind('-')?;
    let digits = &class[idx + 1..];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn has_heading_ancestor(el: ElementRef) -> bool {
    el.ancestors().any(|node| {
        ElementRef::wrap(node)
            .is_some_and(|a| matches!(a.value().name(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6"))
    })
}

/// Elements whose text is dropped: `sup` (footnotes, cross-references) and
/// the chapter/verse number spans.
fn is_marker(el: ElementRef) -> bool {
    let name = el.value().name();
    name == "sup"
        || (name == "span"
            && el
                .value()
                .classes()
                .any(|c| c == "chapternum" || c == "versenum"))
}

/// Jsoup-style `text()`: descendant text with markers removed, `<br>` as a
/// space, all whitespace runs collapsed and the result trimmed.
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
                    if !is_marker(child_el) {
                        collect_text(child_el, out);
                    }
                }
            }
            _ => {}
        }
    }
}
