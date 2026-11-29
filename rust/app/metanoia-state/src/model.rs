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

/// Which study prompt the LLM panel runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmKind {
    ChapterSummary,
    VerseStudy,
    WordStudy,
}

/// The LLM panel: the latest request only. Replies to older requests are ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmView {
    pub kind: Option<LlmKind>,
    pub job: Job<String>,
    /// Incremented per request; `LlmFinished` must carry the current value to apply.
    pub request_id: u64,
}

/// A newer release than the running app, shown until dismissed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateNotice {
    pub tag: String,
    pub url: String,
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
    /// The user saved this entry as a favorite.
    pub favorite: bool,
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
    /// Chapter reads per day for the last seven days, oldest first, ending today (UTC).
    #[serde(default)]
    pub week_reads: [i64; 7],
    /// Reads by weekday and hour of day.
    #[serde(default)]
    pub habits: ReadingHabits,
    /// Row counts of the user's library.
    #[serde(default)]
    pub library: LibraryCounts,
}

/// When the user reads: reads per weekday (Sunday = 0) and per UTC hour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingHabits {
    pub weekday_reads: [i64; 7],
    pub hour_reads: [i64; 24],
}

/// How much the user has saved in their library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryCounts {
    pub bookmarks: i64,
    pub highlights: i64,
    pub notes: i64,
    pub favorites: i64,
    pub vocab: i64,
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

/// Most chapters the reader keeps on screen at once (the focused one plus its neighbours).
pub const MAX_WINDOW: usize = 7;

/// A canonical position the reader should scroll to: a chapter top, or one verse of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrollAnchor {
    pub book: String,
    pub chapter: u16,
    pub verse: Option<u16>,
}

/// One extra chapter shown beside the focused one in the continuous reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterBlock {
    /// Primary witness, book and chapter (`verse` is always `None`).
    pub passage: Passage,
    pub verses: Job<Vec<Verse>>,
    /// The same chapter in the parallel witness, loaded while parallel is on.
    pub parallel: Job<Vec<Verse>>,
}

/// The chapters around `State::passage` that the reader shows as one scroll.
/// `State::chapter` and `State::parallel` hold the focused chapter itself; `before` and
/// `after` hold its neighbours in reading order (`before` ends with the chapter just above
/// the focused one, `after` starts with the one just below).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderWindow {
    pub before: Vec<ChapterBlock>,
    pub after: Vec<ChapterBlock>,
    /// Where the view should jump after the last navigation (verse or chapter top).
    pub anchor: Option<ScrollAnchor>,
    /// Bumped each time `anchor` is set, so the view can tell a new request from an old one.
    pub anchor_seq: u64,
    /// Focused chapter (and parallel flag) whose neighbours were already prefetched.
    pub prefetched: Option<(Passage, bool)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub passage: Passage,
    pub chapter: Job<Vec<Verse>>,
    /// The same chapter in `settings.parallel_witness`, loaded while parallel is on.
    pub parallel: Job<Vec<Verse>>,
    /// Neighbouring chapters shown above and below `chapter` (continuous reading).
    pub reader: ReaderWindow,
    pub selection: BTreeSet<u16>,
    pub search_query: String,
    pub search: Job<Vec<SearchHit>>,
    pub panels: Panels,
    pub tts: Tts,
    pub settings: Settings,
    /// Settings as they were when the settings tab was opened; `CancelSettings` restores them.
    pub settings_draft: Option<Settings>,
    pub llm: LlmView,
    pub update_notice: Option<UpdateNotice>,
    /// Local day (days since epoch) the reminder last fired on.
    pub reminder_day: Option<i64>,
    pub backup_busy: bool,
    pub backup_error: Option<String>,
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
            reader: ReaderWindow::default(),
            selection: BTreeSet::new(),
            search_query: String::new(),
            search: Job::Idle,
            panels: Panels::default(),
            tts: Tts::default(),
            settings: Settings::default(),
            settings_draft: None,
            llm: LlmView::default(),
            update_notice: None,
            reminder_day: None,
            backup_busy: false,
            backup_error: None,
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
