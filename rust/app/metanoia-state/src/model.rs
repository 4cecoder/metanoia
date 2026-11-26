use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// A position in the Bible. `version` is e.g. "NKJV" or "LXX".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    pub version: String,
    pub book: String,
    pub chapter: u16,
    pub verse: Option<u16>,
}

impl Passage {
    pub fn new(version: &str, book: &str, chapter: u16, verse: Option<u16>) -> Self {
        Self {
            version: version.to_string(),
            book: book.to_string(),
            chapter,
            verse,
        }
    }

    /// True when both point at the same version, book and chapter (ignores verse).
    pub fn same_chapter(&self, other: &Passage) -> bool {
        self.version == other.version && self.book == other.book && self.chapter == other.chapter
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verse {
    pub number: u16,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub passage: Passage,
    pub text: String,
}

/// Async job state for anything that loads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Interlinear,
    Lexicon,
    Notes,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panels {
    pub interlinear: bool,
    pub lexicon: bool,
    pub notes: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TtsStatus {
    #[default]
    Idle,
    Synthesizing,
    Playing,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tts {
    pub status: TtsStatus,
    pub voice: String,
    pub current_verse: Option<u16>,
}

impl Default for Tts {
    fn default() -> Self {
        Self {
            status: TtsStatus::Idle,
            voice: Settings::default().selected_voice,
            current_verse: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub passage: Passage,
    pub chapter: Job<Vec<Verse>>,
    pub selection: BTreeSet<u16>,
    pub search_query: String,
    pub search: Job<Vec<SearchHit>>,
    pub panels: Panels,
    pub tts: Tts,
    pub settings: Settings,
}

impl Default for State {
    fn default() -> Self {
        Self {
            passage: Passage::new("NKJV", "Genesis", 1, None),
            chapter: Job::Idle,
            selection: BTreeSet::new(),
            search_query: String::new(),
            search: Job::Idle,
            panels: Panels::default(),
            tts: Tts::default(),
            settings: Settings::default(),
        }
    }
}
