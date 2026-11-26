//! BibleHub scraper: interlinear word tables, chapter text and Strong's
//! lexicon pages. Selectors mirror BibleScraper.kt / BibleHubTextScraper.kt.

use scraper::{ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::fetch::Fetcher;

const BASE: &str = "https://biblehub.com";

/// Books whose Strong's numbers use the Hebrew prefix "H". Mirrors
/// `textTradition == Masoretic` in BibleConstants.kt. Every other name,
/// including unknown ones, maps to Greek "G".
const MASORETIC_BOOKS: &[&str] = &[
    "Genesis",
    "Exodus",
    "Leviticus",
    "Numbers",
    "Deuteronomy",
    "Joshua",
    "Judges",
    "Ruth",
    "1Samuel",
    "2Samuel",
    "1Kings",
    "2Kings",
    "1Chronicles",
    "2Chronicles",
    "Ezra",
    "Nehemiah",
    "Esther",
    "Job",
    "Psalms",
    "Proverbs",
    "Ecclesiastes",
    "SongofSolomon",
    "Isaiah",
    "Jeremiah",
    "Lamentations",
    "Ezekiel",
    "Daniel",
    "Hosea",
    "Joel",
    "Amos",
    "Obadiah",
    "Jonah",
    "Micah",
    "Nahum",
    "Habakkuk",
    "Zephaniah",
    "Haggai",
    "Zechariah",
    "Malachi",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterlinearWord {
    pub verse: u16,
    /// Index of the word within its verse, starting at 0.
    pub position: usize,
    pub original: String,
    pub transliteration: String,
    pub english: String,
    pub strongs: String,
    pub morphology: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lexicon {
    /// "greek" or "hebrew".
    pub language: String,
    pub lemma: String,
    pub transliteration: String,
    pub definition: String,
}

pub fn strongs_language_prefix(book: &str) -> char {
    let key: String = book.chars().filter(|c| !c.is_whitespace()).collect();
    if MASORETIC_BOOKS
        .iter()
        .any(|b| b.chars().filter(|c| !c.is_whitespace()).eq(key.chars()))
    {
        'H'
    } else {
        'G'
    }
}

/// BibleHub slug: lowercase, spaces removed, numbered books get an underscore
/// after the digit, and "Song of Solomon" becomes "songs".
pub fn interlinear_slug(book: &str) -> String {
    let normalized: String = book.to_lowercase().chars().filter(|c| *c != ' ').collect();
    match normalized.as_str() {
        "songofsolomon" | "songofsongs" | "songofsong" => "songs".to_string(),
        _ => underscore_numbered(&normalized),
    }
}

/// Turns `^(\d+)([a-z]+)$` into `\1_\2`; any other input is returned unchanged.
fn underscore_numbered(s: &str) -> String {
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &s[digits..];
    if digits > 0 && !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase()) {
        format!("{}_{rest}", &s[..digits])
    } else {
        s.to_string()
    }
}

pub fn interlinear_url(book: &str, chapter: u16) -> String {
    format!(
        "{BASE}/interlinear/{}/{chapter}.htm",
        interlinear_slug(book)
    )
}

pub fn text_url(book: &str, chapter: u16) -> String {
    format!("{BASE}/text/{}/{chapter}.htm", interlinear_slug(book))
}

#[allow(
    clippy::expect_used,
    reason = "selectors are compile-time constants covered by tests"
)]
fn sel(css: &str) -> Selector {
    Selector::parse(css).expect("static CSS selector is valid")
}

fn keep(_: ElementRef) -> bool {
    false
}

/// Collapses all whitespace runs (including U+00A0) to single spaces and trims.
fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Jsoup-style `text()`: descendant text, skipping any element `skip` accepts
/// (and its subtree). `<br>` contributes a space.
fn text_of(el: ElementRef, skip: &dyn Fn(ElementRef) -> bool) -> String {
    let mut out = String::new();
    collect_text(el, skip, &mut out);
    normalize(&out)
}

fn collect_text(el: ElementRef, skip: &dyn Fn(ElementRef) -> bool, out: &mut String) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) => {
                let Some(child_el) = ElementRef::wrap(child) else {
                    continue;
                };
                if skip(child_el) {
                    continue;
                }
                if e.name() == "br" {
                    out.push(' ');
                }
                collect_text(child_el, skip, out);
            }
            _ => {}
        }
    }
}

/// Jsoup `select(...).first()?.text()` for a selector list, in document order.
fn first_text(scope: ElementRef, css: &str) -> Option<String> {
    scope.select(&sel(css)).next().map(|el| text_of(el, &keep))
}

fn digits_of(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn morphology(table: ElementRef) -> String {
    // Greek grammar links use /grammar/; Hebrew ones use /hebrewparse.htm.
    for span in table.select(&sel("span.strongsnt2, span.strongsnt")) {
        let has_parse = span
            .select(&sel("a[href*='/grammar/'], a[href*='hebrewparse']"))
            .next()
            .is_some();
        if has_parse {
            return text_of(span, &keep);
        }
    }
    String::new()
}

/// Strong's number for a word table. Greek tables carry it in `span.pos`
/// (Kotlin's selector). Hebrew tables only link `/hebrew/N.htm` inside
/// `span.strongsnt`, so that is used as a fallback.
fn word_strongs(table: ElementRef, prefix: char) -> String {
    let raw = first_text(table, "span.pos, span.strongs, a[href*='/strongs/']").unwrap_or_default();
    if !raw.is_empty() {
        return format!("{prefix}{}", digits_of(&raw));
    }
    for a in table.select(&sel("span.strongsnt a[href*='/hebrew/']")) {
        let digits = digits_of(&text_of(a, &keep));
        if !digits.is_empty() {
            return format!("{prefix}{digits}");
        }
    }
    String::new()
}

/// Parses one BibleHub interlinear chapter page into per-word rows.
pub fn parse_interlinear(html: &str, prefix: char) -> Vec<InterlinearWord> {
    let doc = Html::parse_document(html);
    let root = doc.root_element();
    let mut words = Vec::new();
    let mut current_verse: u16 = 0;
    let mut position: usize = 0;

    for table in root.select(&sel("table[class*=tablefloat], div.interlinear")) {
        if let Some(vspan) = table
            .select(&sel("span.reftop3, span.reftop, a.vref"))
            .next()
        {
            let digits = digits_of(&text_of(vspan, &keep));
            if let Ok(verse) = digits.parse::<u16>() {
                if verse != current_verse {
                    current_verse = verse;
                    position = 0;
                }
            }
        }
        if current_verse == 0 {
            continue;
        }
        let original = first_text(table, "span.greek, span.heb, span.hebrew").unwrap_or_default();
        if original.is_empty() {
            continue;
        }
        words.push(InterlinearWord {
            verse: current_verse,
            position,
            original,
            transliteration: first_text(table, "span.translit").unwrap_or_default(),
            english: first_text(table, "span.eng").unwrap_or_default(),
            strongs: word_strongs(table, prefix),
            morphology: morphology(table),
        });
        position += 1;
    }
    words
}

/// Parses a BibleHub /text/ chapter page into (verse, text) pairs. A paragraph
/// without a verse marker continues the previous verse.
pub fn parse_chapter_text(html: &str) -> Vec<(u16, String)> {
    let doc = Html::parse_document(html);
    let mut out = Vec::new();
    let mut current: u16 = 0;
    for p in doc.root_element().select(&sel("div.chapter p")) {
        let marker = if let Some(link) = p.select(&sel("a[href*='.htm']")).next() {
            Some(link)
        } else {
            p.select(&sel("sup")).next()
        };
        if let Some(el) = marker {
            if let Ok(n) = digits_of(&text_of(el, &keep)).parse::<u16>() {
                current = n;
            }
        }
        let skip_id = marker.map(|el| el.id());
        let text = text_of(p, &|el: ElementRef| skip_id == Some(el.id()));
        if current > 0 && !text.is_empty() {
            out.push((current, text));
        }
    }
    out
}

/// Parses a Strong's lexicon page. `language` is "greek" or "hebrew".
/// Returns None when no definition is present.
pub fn parse_lexicon(html: &str, language: &str) -> Option<Lexicon> {
    let doc = Html::parse_document(html);
    let root = doc.root_element();
    let lemma_css = if language == "greek" {
        "span.greek"
    } else {
        "span.hebrew"
    };
    let lemma = first_text(root, lemma_css).unwrap_or_default();
    let transliteration = first_text(root, "span.translit").unwrap_or_default();

    let parts: Vec<String> = root
        .select(&sel("div.strongsnt"))
        .map(|el| text_of(el, &keep))
        .collect();
    let mut definition = normalize(&parts.join(" "));
    if definition.is_empty() {
        if let Some(leftbox) = root.select(&sel("div#leftbox")).next() {
            let skip = |el: ElementRef| {
                matches!(el.value().name(), "iframe" | "script" | "ins")
                    || el.value().classes().any(|c| c == "vheading")
            };
            definition = text_of(leftbox, &skip).chars().take(3000).collect();
        }
    }
    if definition.is_empty() {
        return None;
    }
    Some(Lexicon {
        language: language.to_string(),
        lemma,
        transliteration,
        definition,
    })
}

#[derive(Debug)]
pub struct BibleHub<F: Fetcher> {
    fetcher: F,
}

impl<F: Fetcher> BibleHub<F> {
    pub fn new(fetcher: F) -> Self {
        Self { fetcher }
    }

    pub fn fetcher(&self) -> &F {
        &self.fetcher
    }

    pub fn interlinear(&self, book: &str, chapter: u16) -> Result<Vec<InterlinearWord>> {
        let body = self.fetcher.get(&interlinear_url(book, chapter))?;
        Ok(parse_interlinear(&body, strongs_language_prefix(book)))
    }

    pub fn chapter_text(&self, book: &str, chapter: u16) -> Result<Vec<(u16, String)>> {
        let body = self.fetcher.get(&text_url(book, chapter))?;
        Ok(parse_chapter_text(&body))
    }

    /// Looks up a Strong's number. Greek when `book` maps to G (or, without a
    /// book, when the number starts with G); otherwise Hebrew.
    pub fn lexicon(&self, strongs: &str, book: Option<&str>) -> Result<Lexicon> {
        let is_greek = match book {
            Some(b) => strongs_language_prefix(b) == 'G',
            None => strongs.starts_with('G'),
        };
        let (language, path) = if is_greek {
            ("greek", "greek")
        } else {
            ("hebrew", "hebrew")
        };
        let url = format!("{BASE}/{path}/{}.htm", digits_of(strongs));
        let body = self.fetcher.get(&url)?;
        parse_lexicon(&body, language).ok_or_else(|| Error::NoDefinition(strongs.to_string()))
    }
}
