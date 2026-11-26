//! Scripture references: parsing ("1 Jn 1:1-3", "Gen 1", "Jude 3") and Display.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::canon::{book_for_abbreviation, books, find_book, BibleBook};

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
