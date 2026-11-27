//! Scripture references: parsing ("1 Jn 1:1-3", "Gen 1", "Jude 3") and Display.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::canon::{book_for_abbreviation, books, find_book, BibleBook, BIBLE_ABBREVIATIONS};

/// Inclusive verse range. A single verse has `start == end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerseRange {
    pub start: u32,
    pub end: u32,
}

/// A reference to a book, chapter and optionally verses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    /// Canonical book name, e.g. `"1John"` or `"SongofSolomon"`.
    pub book: String,
    pub chapter: u32,
    pub verses: Option<VerseRange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReferenceError {
    #[error("empty reference")]
    EmptyInput,
    #[error("unknown book: {0}")]
    UnknownBook(String),
    #[error("malformed reference: {0}")]
    Malformed(String),
    #[error("{book} has {max} chapters, not {chapter}")]
    ChapterOutOfRange {
        book: String,
        chapter: u32,
        max: u32,
    },
}

/// Lowercase with whitespace and dots removed, for lenient book matching.
fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn resolve_book(raw: &str) -> Option<&'static BibleBook> {
    let key = normalize(raw);
    if key.is_empty() {
        return None;
    }
    if let Some(b) = books().iter().find(|b| normalize(&b.name) == key) {
        return Some(b);
    }
    book_for_abbreviation(&key).and_then(find_book)
}

impl Reference {
    pub fn parse(input: &str) -> Result<Reference, ReferenceError> {
        let s = input.trim();
        if s.is_empty() {
            return Err(ReferenceError::EmptyInput);
        }
        let split = s
            .rfind(char::is_whitespace)
            .ok_or_else(|| ReferenceError::Malformed(s.to_string()))?;
        let (book_part, loc) = (s[..split].trim(), s[split..].trim());
        let book = resolve_book(book_part)
            .ok_or_else(|| ReferenceError::UnknownBook(book_part.to_string()))?;

        let (chapter, verses) = match loc.split_once(':') {
            Some((ch, vs)) => (parse_num(ch, s)?, Some(parse_range(vs, s)?)),
            None => {
                let n = parse_num(loc, s)?;
                if book.chapters == 1 {
                    // Single-chapter books: a bare number is a verse in chapter 1 ("Jude 3").
                    (1, Some(VerseRange { start: n, end: n }))
                } else {
                    (n, None)
                }
            }
        };

        if chapter == 0 || chapter > book.chapters {
            return Err(ReferenceError::ChapterOutOfRange {
                book: book.name.clone(),
                chapter,
                max: book.chapters,
            });
        }
        if let Some(v) = verses {
            if v.start == 0 || v.end < v.start {
                return Err(ReferenceError::Malformed(s.to_string()));
            }
        }
        Ok(Reference {
            book: book.name.clone(),
            chapter,
            verses,
        })
    }

    pub fn new(book: impl Into<String>, chapter: u32, verses: Option<VerseRange>) -> Self {
        Reference {
            book: book.into(),
            chapter,
            verses,
        }
    }
}

fn parse_num(s: &str, whole: &str) -> Result<u32, ReferenceError> {
    s.trim()
        .parse::<u32>()
        .map_err(|_| ReferenceError::Malformed(whole.to_string()))
}

fn parse_range(s: &str, whole: &str) -> Result<VerseRange, ReferenceError> {
    match s.split_once('-') {
        Some((a, b)) => Ok(VerseRange {
            start: parse_num(a, whole)?,
            end: parse_num(b, whole)?,
        }),
        None => {
            let n = parse_num(s, whole)?;
            Ok(VerseRange { start: n, end: n })
        }
    }
}

impl FromStr for Reference {
    type Err = ReferenceError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Reference::parse(s)
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = find_book(&self.book)
            .map(|b| b.display_name())
            .unwrap_or_else(|| self.book.clone());
        write!(f, "{} {}", name, self.chapter)?;
        if let Some(v) = self.verses {
            if v.start == v.end {
                write!(f, ":{}", v.start)?;
            } else {
                write!(f, ":{}-{}", v.start, v.end)?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Quick jump ("Go to" box): lenient parsing and live book suggestions.
// ---------------------------------------------------------------------------

/// Verse numbering a quick-jump reference is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Numbering {
    /// Septuagint / Orthodox numbering. The default.
    #[default]
    Lxx,
    /// Masoretic (Hebrew) numbering. Only Psalms differ, and they map to LXX.
    Mt,
}

/// A parsed quick-jump target in LXX numbering. `verse` is the first verse of a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickJump {
    /// Canonical book name, e.g. `"Psalms"` or `"1Samuel"`.
    pub book: String,
    pub chapter: u32,
    pub verse: Option<u32>,
}

/// One book offered by the live suggestion list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookSuggestion {
    /// Canonical book name.
    pub book: &'static str,
    /// 0 exact alias, 1 alias prefix, 2 alias contains, 3 near miss (typo).
    pub rank: u8,
}

/// Psalm numbers where the Hebrew and LXX chapter boundaries differ.
/// Returns the LXX chapter for a Masoretic chapter, and whether that LXX chapter
/// covers more than one Masoretic chapter (so a verse number cannot be mapped).
pub fn mt_psalm_to_lxx(mt: u32) -> (u32, bool) {
    match mt {
        9 | 10 => (9, true),
        11..=113 => (mt - 1, false),
        114 | 115 => (113, true),
        116 => (114, true),
        117..=146 => (mt - 1, false),
        147 => (146, true),
        _ => (mt, false),
    }
}

/// Parses a quick-jump string such as `"Gen 1"`, `"Jn 3:16"`, `"Ps 23 (Heb)"`,
/// `"Γεν 1"`, `"Ἰω 3:16"`, `"3 Kgdms 17"` or `"1 Kingdoms 2:4-6"`.
///
/// Numbers are LXX unless the input says `(Heb)`, `(MT)`, or starts with `MT `.
/// A book with no location goes to chapter 1. A bare number after a one-chapter
/// book is a verse in chapter 1 (`"Jude 3"`).
pub fn parse_quick_jump(input: &str) -> Result<QuickJump, ReferenceError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(ReferenceError::EmptyInput);
    }
    // "MT Ps 23" is Hebrew numbering, but "Mt 1" is Matthew: the prefix only counts
    // when what follows it names a book.
    let (stripped, numbering) = split_numbering(trimmed);
    let stripped = stripped.trim();
    let (text, numbering) = if numbering != Numbering::Lxx
        && resolve_parts(stripped).is_none()
        && resolve_parts(trimmed).is_some()
    {
        (trimmed, Numbering::Lxx)
    } else {
        (stripped, numbering)
    };

    let (book, loc) = match resolve_parts(text) {
        Some(found) => found,
        None => {
            let book_part = split_location(text).map_or(text, |(b, _)| b);
            return Err(ReferenceError::UnknownBook(book_part.trim().to_string()));
        }
    };
    let max = find_book(book).map_or(1, |b| b.chapters);

    let (mut chapter, mut verse) = match loc {
        None => (1, None),
        Some(loc) => parse_location(loc, max, text)?,
    };
    let mut verse_ok = true;
    if numbering == Numbering::Mt && book == "Psalms" {
        let (lxx, split) = mt_psalm_to_lxx(chapter);
        chapter = lxx;
        if split {
            verse_ok = false;
        }
    }
    if !verse_ok {
        verse = None;
    }
    if chapter == 0 || chapter > max {
        return Err(ReferenceError::ChapterOutOfRange {
            book: book.to_string(),
            chapter,
            max,
        });
    }
    if verse == Some(0) {
        return Err(ReferenceError::Malformed(text.to_string()));
    }
    Ok(QuickJump {
        book: book.to_string(),
        chapter,
        verse,
    })
}

/// Books matching the book part of `input`, best match first, at most `limit`.
/// Empty for blank input. The location after the book is ignored.
pub fn suggest_books(input: &str, limit: usize) -> Vec<BookSuggestion> {
    let (text, _) = split_numbering(input.trim());
    let text = text.trim();
    let query_part = match split_location(text) {
        Some((book_part, _)) => book_part,
        None => text,
    };
    let query = key_of(&normalize_ordinal(query_part));
    if query.is_empty() {
        return Vec::new();
    }
    let qlen = query.chars().count();
    // Per book: (rank, how much longer its closest spelling is than the query).
    let mut best: std::collections::BTreeMap<&'static str, (u8, usize)> = Default::default();
    for (key, book) in book_keys() {
        let rank = if *key == query {
            0
        } else if key.starts_with(&query) {
            1
        } else if qlen >= 3 && key.contains(&query) {
            2
        } else if near_miss(key, &query) {
            3
        } else {
            continue;
        };
        let extra = key.chars().count().abs_diff(qlen);
        let entry = best.entry(book).or_insert((rank, extra));
        *entry = (*entry).min((rank, extra));
    }
    let order = |b: &str| {
        books()
            .iter()
            .position(|x| x.name == b)
            .unwrap_or(usize::MAX)
    };
    // Sort by rank, then closest spelling, then canonical order.
    let mut rows: Vec<(u8, usize, usize, BookSuggestion)> = best
        .into_iter()
        .map(|(book, (rank, extra))| (rank, extra, order(book), BookSuggestion { book, rank }))
        .collect();
    rows.sort_by_key(|r| (r.0, r.1, r.2));
    let mut out: Vec<BookSuggestion> = rows.into_iter().map(|r| r.3).collect();
    out.truncate(limit);
    out
}

/// Splits `Ps 23 (Heb)` / `MT Ps 23` into the text and its numbering.
fn split_numbering(input: &str) -> (&str, Numbering) {
    for suffix in ["(heb)", "(mt)", "(hebrew)", "(masoretic)"] {
        let start = input.len().checked_sub(suffix.len());
        if let Some(head) = start.and_then(|i| input.get(..i)) {
            if input
                .get(head.len()..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
            {
                return (head.trim_end(), Numbering::Mt);
            }
        }
    }
    for prefix in ["mt ", "heb "] {
        if let Some(rest) = input.get(prefix.len()..) {
            if input
                .get(..prefix.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            {
                return (rest.trim_start(), Numbering::Mt);
            }
        }
    }
    (input, Numbering::Lxx)
}

/// Resolves a quick-jump text to its book and the location after it (`None` when there is
/// none). A whole canonical name wins, so `"Psalm151"` is not Psalms 151.
fn resolve_parts(text: &str) -> Option<(&'static str, Option<&str>)> {
    let key = key_of(text);
    if let Some(b) = books().iter().find(|b| key_of(&b.name) == key) {
        return Some((b.name.as_str(), None));
    }
    match split_location(text) {
        Some((book_part, loc)) => resolve_quick_book(book_part).map(|b| (b, Some(loc))),
        None => resolve_quick_book(text).map(|b| (b, None)),
    }
}

/// Splits `"Jn 3:16"` into `("Jn", "3:16")`. Returns `None` when there is no trailing
/// location, and `Some(("", loc))` when the whole text is a location.
fn split_location(text: &str) -> Option<(&str, &str)> {
    let cut = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == ':' || *c == '-')
        .last()
        .map(|(i, _)| i)?;
    let (book, loc) = (text.get(..cut)?, text.get(cut..)?);
    if loc.chars().any(|c| c.is_ascii_digit()) {
        Some((book.trim_end(), loc))
    } else {
        None
    }
}

/// Parses `3`, `3:16`, `3:16-18` into (chapter, first verse). A bare number in a
/// one-chapter book is the verse.
fn parse_location(loc: &str, max: u32, whole: &str) -> Result<(u32, Option<u32>), ReferenceError> {
    let bad = || ReferenceError::Malformed(whole.to_string());
    match loc.split_once(':') {
        Some((ch, vs)) => {
            let chapter = ch.trim().parse::<u32>().map_err(|_| bad())?;
            let verse = match vs.split_once('-') {
                Some((a, b)) => {
                    let start = a.trim().parse::<u32>().map_err(|_| bad())?;
                    let end = b.trim().parse::<u32>().map_err(|_| bad())?;
                    if end < start {
                        return Err(bad());
                    }
                    start
                }
                None => vs.trim().parse::<u32>().map_err(|_| bad())?,
            };
            Ok((chapter, Some(verse)))
        }
        None => {
            let n = loc.trim().parse::<u32>().map_err(|_| bad())?;
            if max == 1 {
                Ok((1, Some(n)))
            } else {
                Ok((n, None))
            }
        }
    }
}

/// Lowercase letters and digits only, with Greek diacritics folded to their base letters.
fn key_of(s: &str) -> String {
    s.chars()
        .map(fold_char)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Lowercase and diacritic-free form of one character.
fn fold_char(c: char) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match lower {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        'ς' => 'σ',
        '\u{1F00}'..='\u{1F6F}' => {
            const ROW: [char; 7] = ['α', 'ε', 'η', 'ι', 'ο', 'υ', 'ω'];
            let row = ((lower as u32 - 0x1F00) / 16) as usize;
            ROW.get(row).copied().unwrap_or(lower)
        }
        '\u{1F70}'..='\u{1F7D}' => {
            const PAIRS: [char; 7] = ['α', 'ε', 'η', 'ι', 'ο', 'υ', 'ω'];
            let pair = ((lower as u32 - 0x1F70) / 2) as usize;
            PAIRS.get(pair).copied().unwrap_or(lower)
        }
        '\u{1F80}'..='\u{1FAF}' => match (lower as u32 - 0x1F80) / 16 {
            0 => 'α',
            1 => 'η',
            _ => 'ω',
        },
        '\u{1FE4}' | '\u{1FE5}' | '\u{1FEC}' => 'ρ',
        '\u{1FB0}'..='\u{1FB7}' => 'α',
        '\u{1FC2}'..='\u{1FC7}' => 'η',
        '\u{1FD0}'..='\u{1FD7}' => 'ι',
        '\u{1FE0}'..='\u{1FE7}' => 'υ',
        '\u{1FF2}'..='\u{1FF7}' => 'ω',
        other => other,
    }
}

/// Turns a leading Greek ordinal token (`α'`, `β`, ...) into its digit: `"β Βασ"` becomes
/// `"2 Βασ"`. Only a separate first word counts, so `"Αμ"` (Amos) is left alone.
fn normalize_ordinal(s: &str) -> String {
    let mut words = s.split_whitespace();
    let Some(first) = words.next() else {
        return String::new();
    };
    let rest: Vec<&str> = words.collect();
    if rest.is_empty() {
        return s.trim().to_string();
    }
    let digit = match key_of(first).as_str() {
        "α" => "1",
        "β" => "2",
        "γ" => "3",
        "δ" => "4",
        _ => return s.trim().to_string(),
    };
    format!("{digit} {}", rest.join(" "))
}

/// Canonical book for a book part, matched on the normalized key.
fn resolve_quick_book(book_part: &str) -> Option<&'static str> {
    let key = key_of(&normalize_ordinal(book_part));
    if key.is_empty() {
        return None;
    }
    book_keys()
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, book)| *book)
}

/// Every accepted spelling of every book, as (normalized key, canonical name).
fn book_keys() -> &'static [(String, &'static str)] {
    static KEYS: std::sync::OnceLock<Vec<(String, &'static str)>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys: Vec<(String, &'static str)> = Vec::new();
        for b in books() {
            keys.push((key_of(&b.name), b.name.as_str()));
        }
        for (abbr, book) in BIBLE_ABBREVIATIONS {
            keys.push((key_of(abbr), book));
        }
        for (alias, book) in ORTHODOX_ALIASES.iter().chain(GREEK_NAMES) {
            keys.push((key_of(alias), book));
        }
        keys.retain(|(k, _)| !k.is_empty());
        keys
    })
}

/// Names the Orthodox / LXX tradition uses for books that the canon table names
/// differently.
const ORTHODOX_ALIASES: &[(&str, &str)] = &[
    ("1 Kingdoms", "1Samuel"),
    ("2 Kingdoms", "2Samuel"),
    ("3 Kingdoms", "1Kings"),
    ("4 Kingdoms", "2Kings"),
    ("1 Kgdms", "1Samuel"),
    ("2 Kgdms", "2Samuel"),
    ("3 Kgdms", "1Kings"),
    ("4 Kgdms", "2Kings"),
    ("1 Paralipomenon", "1Chronicles"),
    ("2 Paralipomenon", "2Chronicles"),
    ("Paralipomenon 1", "1Chronicles"),
    ("Paralipomenon 2", "2Chronicles"),
    ("Mt", "Matthew"),
    ("Psalter", "Psalms"),
    ("Psalm", "Psalms"),
    ("Canticles", "SongofSolomon"),
    ("Song of Songs", "SongofSolomon"),
    ("Jesus Nave", "Joshua"),
    ("Jesus son of Nave", "Joshua"),
    ("Sophonias", "Zephaniah"),
    ("Abdias", "Obadiah"),
    ("Osee", "Hosea"),
    ("Jonas", "Jonah"),
    ("Michaias", "Micah"),
    ("Naoum", "Nahum"),
    ("Abakkuk", "Habakkuk"),
    ("Aggaios", "Haggai"),
    ("Zacharias", "Zechariah"),
    ("Malachias", "Malachi"),
    ("Joel", "Joel"),
    ("Esaias", "Isaiah"),
    ("Ieremias", "Jeremiah"),
    ("Iezekiel", "Ezekiel"),
    ("Iob", "Job"),
    ("Apocalypse", "Revelation"),
    ("Acts of the Apostles", "Acts"),
];

/// Greek book names and abbreviations, accents ignored (`Γεν`, `Ψαλ`, `Ἰω`, `1 Κορ`).
const GREEK_NAMES: &[(&str, &str)] = &[
    ("Γένεσις", "Genesis"),
    ("Γεν", "Genesis"),
    ("Ἔξοδος", "Exodus"),
    ("Εξ", "Exodus"),
    ("Λευιτικόν", "Leviticus"),
    ("Λευ", "Leviticus"),
    ("Ἀριθμοί", "Numbers"),
    ("Αρ", "Numbers"),
    ("Δευτερονόμιον", "Deuteronomy"),
    ("Δευτ", "Deuteronomy"),
    ("Ἰησοῦς Ναυῆ", "Joshua"),
    ("Ιησ", "Joshua"),
    ("Κριταί", "Judges"),
    ("Κρι", "Judges"),
    ("Ῥούθ", "Ruth"),
    ("Ρθ", "Ruth"),
    ("Ἰώβ", "Job"),
    ("Ιωβ", "Job"),
    ("Ψαλμοί", "Psalms"),
    ("Ψαλ", "Psalms"),
    ("Παροιμίαι", "Proverbs"),
    ("Παροιμ", "Proverbs"),
    ("Ἐκκλησιαστής", "Ecclesiastes"),
    ("Εκκλ", "Ecclesiastes"),
    ("Ἆσμα ἀσμάτων", "SongofSolomon"),
    ("Ασμ", "SongofSolomon"),
    ("Ἠσαΐας", "Isaiah"),
    ("Ησ", "Isaiah"),
    ("Ἰερεμίας", "Jeremiah"),
    ("Ιερ", "Jeremiah"),
    ("Θρῆνοι", "Lamentations"),
    ("Θρην", "Lamentations"),
    ("Ἰεζεκιήλ", "Ezekiel"),
    ("Ιεζ", "Ezekiel"),
    ("Δανιήλ", "Daniel"),
    ("Δαν", "Daniel"),
    ("Ὠσηέ", "Hosea"),
    ("Ωσ", "Hosea"),
    ("Ἰωήλ", "Joel"),
    ("Ιωλ", "Joel"),
    ("Ἀμώς", "Amos"),
    ("Αμ", "Amos"),
    ("Ἀβδιού", "Obadiah"),
    ("Αβδ", "Obadiah"),
    ("Ἰωνᾶς", "Jonah"),
    ("Ιων", "Jonah"),
    ("Μιχαίας", "Micah"),
    ("Μιχ", "Micah"),
    ("Ναουμ", "Nahum"),
    ("Ἀμβακούμ", "Habakkuk"),
    ("Αββακ", "Habakkuk"),
    ("Σοφονίας", "Zephaniah"),
    ("Σοφ", "Zephaniah"),
    ("Ἀγγαῖος", "Haggai"),
    ("Αγγ", "Haggai"),
    ("Ζαχαρίας", "Zechariah"),
    ("Ζαχ", "Zechariah"),
    ("Μαλαχίας", "Malachi"),
    ("Μαλ", "Malachi"),
    ("Ματθαῖος", "Matthew"),
    ("Ματθ", "Matthew"),
    ("Μᾶρκος", "Mark"),
    ("Μαρκ", "Mark"),
    ("Λουκᾶς", "Luke"),
    ("Λουκ", "Luke"),
    ("Ἰωάννης", "John"),
    ("Ἰω", "John"),
    ("Ιωαν", "John"),
    ("Πράξεις", "Acts"),
    ("Πραξ", "Acts"),
    ("Ῥωμαίους", "Romans"),
    ("Ρωμ", "Romans"),
    ("1 Βασ", "1Samuel"),
    ("2 Βασ", "2Samuel"),
    ("3 Βασ", "1Kings"),
    ("4 Βασ", "2Kings"),
    ("1 Κορινθίους", "1Corinthians"),
    ("1 Κορ", "1Corinthians"),
    ("2 Κορινθίους", "2Corinthians"),
    ("2 Κορ", "2Corinthians"),
    ("Γαλάτας", "Galatians"),
    ("Γαλ", "Galatians"),
    ("Ἐφεσίους", "Ephesians"),
    ("Εφ", "Ephesians"),
    ("Φιλιππησίους", "Philippians"),
    ("Φιλιπ", "Philippians"),
    ("Κολοσσαεῖς", "Colossians"),
    ("Κολ", "Colossians"),
    ("1 Θεσσαλονικεῖς", "1Thessalonians"),
    ("1 Θεσσ", "1Thessalonians"),
    ("2 Θεσσαλονικεῖς", "2Thessalonians"),
    ("2 Θεσσ", "2Thessalonians"),
    ("1 Τιμόθεον", "1Timothy"),
    ("1 Τιμ", "1Timothy"),
    ("2 Τιμόθεον", "2Timothy"),
    ("2 Τιμ", "2Timothy"),
    ("Τίτος", "Titus"),
    ("Τιτ", "Titus"),
    ("Φιλήμων", "Philemon"),
    ("Φιλημ", "Philemon"),
    ("Ἑβραίους", "Hebrews"),
    ("Εβρ", "Hebrews"),
    ("Ἰάκωβος", "James"),
    ("Ιακ", "James"),
    ("1 Πέτρου", "1Peter"),
    ("1 Πετ", "1Peter"),
    ("2 Πέτρου", "2Peter"),
    ("2 Πετ", "2Peter"),
    ("1 Ἰωάννου", "1John"),
    ("1 Ιω", "1John"),
    ("2 Ἰωάννου", "2John"),
    ("3 Ἰωάννου", "3John"),
    ("Ἰούδας", "Jude"),
    ("Ιουδ", "Jude"),
    ("Ἀποκάλυψις", "Revelation"),
    ("Αποκ", "Revelation"),
];

/// True when `key` is one edit away from `query` (two for long queries).
fn near_miss(key: &str, query: &str) -> bool {
    let qlen = query.chars().count();
    if qlen < 4 {
        return false;
    }
    let limit = if qlen >= 7 { 2 } else { 1 };
    edit_distance(key, query) <= limit
}

/// Levenshtein distance over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}
