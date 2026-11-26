//! Plain data types shared by all clients. Port of `BibleModels.kt`
//! (Android-specific pieces such as NarrationState are not ported).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterlinearWord {
    pub original: String,
    pub strongs: String,
    pub translation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    pub strongs: String,
    pub lemma: String,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub color: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub content: String,
    /// Epoch milliseconds.
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub book: String,
    pub chapter: u32,
    pub verse: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verse {
    pub number: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconEntry {
    pub lemma: String,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryStats {
    pub verses_ot: u32,
    pub verses_nt: u32,
    pub lexicon_heb: u32,
    pub lexicon_gk: u32,
    pub notes_count: u32,
    pub highlights_count: u32,
    pub interlinear_count: u32,
    pub db_size_mb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterlinearWordWithVerse {
    pub verse: u32,
    pub word_index: u32,
    pub original: String,
    pub translation: String,
    pub strongs: String,
}

/// One row of ReadingAnalyticsDao.getHotChapters(): a chapter's view count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotChapter {
    pub book: String,
    pub chapter: u32,
    pub views: u32,
}
