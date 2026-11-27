use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// A position in the Bible. `chapter` and `verse` use the canonical (LXX) numbering.
/// `version` holds a witness id (`eng-web`, `grc-rp2018`) or a composite such as
/// `greek-bible`; the field keeps its old wire name so saved sessions and the Android
/// bridge still parse.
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

impl Default for Passage {
    /// Genesis 1 in the Greek Bible, the app's starting position.
    fn default() -> Self {
        Self::new("greek-bible", "Genesis", 1, None)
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

/// The left-rail tabs, in rail order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Reader,
    Search,
    Study,
    Notes,
    Library,
    Voice,
    Stats,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    Interlinear,
    Lexicon,
    Notes,
    CrossRefs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panels {
    pub interlinear: bool,
    pub lexicon: bool,
    pub notes: bool,
    pub cross_refs: bool,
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

/// User annotations on the chapter in `State::passage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChapterAnnotations {
    /// Verse number to highlight colour.
    pub highlights: BTreeMap<u16, String>,
    /// Verse number to its notes, newest first.
    pub notes: BTreeMap<u16, Vec<NoteSummary>>,
    /// Verse number to the id of its bookmark.
    pub bookmarks: BTreeMap<u16, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteSummary {
    pub id: i64,
    pub book: String,
    pub chapter: u16,
    pub verse: u16,
    pub content: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StudyWord {
    pub original_text: String,
    pub strongs: String,
    pub translation: String,
    pub lemma: String,
    pub morph: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossRefView {
    pub to_book: String,
    pub to_chapter: u16,
    pub to_verse: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LexiconView {
    pub strongs: String,
    pub language: String,
    pub lemma: String,
    pub transliteration: String,
    pub definition: String,
    pub usage: String,
    /// License of the lexicon source (shown in the inspector footer).
    pub license: String,
    /// Attribution line the license requires.
    pub attribution: String,
}

/// Study context for one verse: interlinear, cross references, and the lexicon
/// entry for the selected word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyData {
    pub verse: u16,
    pub words: Vec<StudyWord>,
    pub cross_refs: Vec<CrossRefView>,
    pub selected_word: Option<usize>,
    pub lexicon: Option<LexiconView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkEntry {
    pub id: i64,
    pub book: String,
    pub chapter: u16,
    pub verse: u16,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightEntry {
    pub book: String,
    pub chapter: u16,
    pub verse: u16,
    pub color: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryData {
    pub bookmarks: Vec<BookmarkEntry>,
    pub highlights: Vec<HighlightEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookCount {
    pub book: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterCount {
    pub book: String,
    pub chapter: u16,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatsSummary {
    /// Recorded chapter reads, all time.
    pub total_reads: i64,
    /// Distinct chapters read at least once.
    pub chapters_read: u32,
    /// Distinct books with at least one chapter read.
    pub books_read: u32,
    pub current_streak_days: u32,
    pub longest_streak_days: u32,
    pub reads_last_7_days: i64,
    pub reads_last_30_days: i64,
    pub most_read_books: Vec<BookCount>,
    pub hot_chapters: Vec<ChapterCount>,
    /// Epoch milliseconds of the first recorded read.
    pub first_read_ms: Option<i64>,
}

/// Tracks how long the current chapter has been open, for read recording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingClock {
    /// Epoch milliseconds of the first tick while the chapter was ready.
    pub started_ms: Option<i64>,
    /// True once this chapter visit has been recorded.
    pub recorded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub passage: Passage,
    pub chapter: Job<Vec<Verse>>,
    /// The same chapter in `settings.parallel_witness`, loaded while parallel is on.
    pub parallel: Job<Vec<Verse>>,
    pub selection: BTreeSet<u16>,
    pub search_query: String,
    pub search: Job<Vec<SearchHit>>,
    pub panels: Panels,
    pub tts: Tts,
    pub settings: Settings,
    pub active_tab: Tab,
    /// Right-hand inspector (study context) open or closed.
    pub inspector_open: bool,
    /// Search results are shown.
    pub search_open: bool,
    pub annotations: ChapterAnnotations,
    pub study: Job<StudyData>,
    pub notes_list: Job<Vec<NoteSummary>>,
    pub library: Job<LibraryData>,
    pub stats: Job<StatsSummary>,
    pub reading: ReadingClock,
    /// Most recent failed user-data write or read.
    pub user_error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            passage: Passage::default(),
            chapter: Job::Idle,
            parallel: Job::Idle,
            selection: BTreeSet::new(),
            search_query: String::new(),
            search: Job::Idle,
            panels: Panels::default(),
            tts: Tts::default(),
            settings: Settings::default(),
            active_tab: Tab::default(),
            inspector_open: false,
            search_open: false,
            annotations: ChapterAnnotations::default(),
            study: Job::Idle,
            notes_list: Job::Idle,
            library: Job::Idle,
            stats: Job::Idle,
            reading: ReadingClock::default(),
            user_error: None,
        }
    }
}
