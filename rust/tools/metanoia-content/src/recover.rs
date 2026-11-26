//! DB-side part of `tools/bible/recover_missing.py` and `cache_all.py`: finds
//! books whose chapters are absent from `verses` for a version (checked against
//! the canon chapter counts) and chapters whose verse numbers have gaps. No
//! network: the scraper is a later task, this only produces the work list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use metanoia_core::canon::{self, Canon};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;

use crate::error::{ContentError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChapterGap {
    pub chapter: u32,
    pub missing_verses: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BookGap {
    pub book: String,
    pub expected_chapters: u32,
    pub missing_chapters: Vec<u32>,
    pub incomplete_chapters: Vec<ChapterGap>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoverReport {
    pub version: String,
    pub canon: Option<String>,
    pub books: Vec<BookGap>,
    pub missing_chapter_total: usize,
    pub incomplete_verse_total: usize,
}

fn canon_name(c: Canon) -> &'static str {
    match c {
        Canon::Protestant => "protestant",
        Canon::Catholic => "catholic",
        Canon::Orthodox => "orthodox",
        Canon::Ethiopian => "ethiopian",
    }
}

/// Checks every book of `canon` (all books when `None`) for `version`.
pub fn recover_missing(db: &Path, version: &str, canon: Option<Canon>) -> Result<RecoverReport> {
    if !db.exists() {
        return Err(ContentError::SourceNotFound(db.display().to_string()));
    }
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut books = Vec::new();
    for book in canon::books() {
        if let Some(c) = canon {
            if !book.canons.contains(&c) {
                continue;
            }
        }
        let mut stmt = conn.prepare(
            "SELECT chapter, verse FROM verses WHERE book=?1 AND version=?2 ORDER BY chapter, verse",
        )?;
        let mut by_chapter: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for row in stmt.query_map([&book.name, version], |r| {
            Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?))
        })? {
            let (chapter, verse) = row?;
            by_chapter.entry(chapter).or_default().insert(verse);
        }
        let missing_chapters: Vec<u32> = (1..=book.chapters)
            .filter(|c| !by_chapter.contains_key(c))
            .collect();
        let mut incomplete_chapters = Vec::new();
        for (chapter, verses) in &by_chapter {
            let Some(&max) = verses.iter().next_back() else {
                continue;
            };
            let missing_verses: Vec<u32> = (1..=max).filter(|v| !verses.contains(v)).collect();
            if !missing_verses.is_empty() {
                incomplete_chapters.push(ChapterGap {
                    chapter: *chapter,
                    missing_verses,
                });
            }
        }
        books.push(BookGap {
            book: book.name.clone(),
            expected_chapters: book.chapters,
            missing_chapters,
            incomplete_chapters,
        });
    }
    let missing_chapter_total = books.iter().map(|b| b.missing_chapters.len()).sum();
    let incomplete_verse_total = books
        .iter()
        .flat_map(|b| b.incomplete_chapters.iter())
        .map(|c| c.missing_verses.len())
        .sum();
    Ok(RecoverReport {
        version: version.to_string(),
        canon: canon.map(|c| canon_name(c).to_string()),
        books,
        missing_chapter_total,
        incomplete_verse_total,
    })
}
