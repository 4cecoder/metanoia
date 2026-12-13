use serde::{Deserialize, Serialize};

use crate::model::{
    ChapterAnnotations, CrossRefView, LexiconView, LibraryData, NoteSummary, Panel, Passage,
    SearchHit, StatsSummary, StudyWord, Tab, Verse,
};
use crate::session::Session;
use crate::settings::SettingsPatch;

/// User intents and effect results. Wire format: `{"type": "snake_case_name", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // `UpdateSettings` carries the whole settings patch by design.
pub enum Action {
    Navigate {
        passage: Passage,
    },
    NextChapter,
    PrevChapter,
    /// Adds the chapter after (`forward`) or before the reader window's edge, loading it.
    /// Crosses book boundaries in canonical order and trims the far end to `MAX_WINDOW`.
    ExtendWindow {
        forward: bool,
    },
    /// The reader scrolled so another chapter of the window is mostly in view: it becomes
    /// `State::passage`. No reload and no scroll request.
    FocusChapter {
        passage: Passage,
    },
    /// The reader is idle on a loaded chapter: warm the cache with its neighbours.
    PrefetchNeighbours,
    /// Toggles the verse in the selection set.
    SelectVerse {
        number: u16,
    },
    /// Moves the single verse selection by one verse (`+1` next, `-1` previous). With no
    /// selection, `+1` selects the first verse and `-1` the last. Stops at the chapter ends.
    MoveVerse {
        delta: i32,
    },
    ClearSelection,
    SetSearchQuery {
        query: String,
    },
    SubmitSearch,
    SearchLoaded {
        query: String,
        results: Vec<SearchHit>,
    },
    SearchFailed {
        query: String,
        error: String,
    },
    ChapterLoaded {
        passage: Passage,
        verses: Vec<Verse>,
    },
    ChapterFailed {
        passage: Passage,
        error: String,
    },
    /// The chapter of `passage` in the parallel witness (`passage.version` is that witness).
    ParallelLoaded {
        passage: Passage,
        verses: Vec<Verse>,
    },
    ParallelFailed {
        passage: Passage,
        error: String,
    },
    TtsPlay,
    TtsPause,
    TtsStop,
    TtsVerseStarted {
        number: u16,
    },
    TtsFinished,
    /// Starts narration at `verse` of the loaded chapter (double-click). Restarts if already playing.
    TtsPlayFrom {
        verse: u16,
    },
    /// Synthesizes only verse `number` of the loaded chapter.
    TtsSpeakVerse {
        number: u16,
    },
    /// Re-synthesizes verse `number` (fresh render, no cached audio).
    TtsRerenderVerse {
        number: u16,
    },
    /// Plays a fixed sample sentence with the selected voice.
    TtsTestVoice,
    /// Synthesizes arbitrary text with the selected voice (Voice Lab).
    TtsSpeakText {
        text: String,
    },
    UpdateSettings {
        patch: SettingsPatch,
    },
    /// Configures the remote home GPU / Tailnet `metanoia-server` offload target.
    SetRemoteServer {
        enabled: bool,
        url: String,
    },
    /// Runs one study prompt against the configured LLM endpoint.
    RunLlm {
        kind: crate::model::LlmKind,
    },
    /// Checks GitHub for a newer release, at most once a day. `current` is the running version.
    CheckForUpdate {
        now_ms: i64,
        current: String,
    },
    DismissUpdate,
    /// Local clock for the daily reminder: minutes after midnight and the local day number.
    ReminderCheck {
        local_minute: u16,
        local_day: i64,
    },
    BackupNow {
        now_ms: i64,
    },
    /// Every editable setting back to its default; device state is kept.
    RestoreDefaultSettings,
    /// Discards every settings change made since the settings tab was opened.
    CancelSettings,
    /// Keeps the current settings and forgets the cancel point.
    SaveSettings,
    TogglePanel {
        panel: Panel,
    },
    /// Shows a left-rail tab. Entering Notes, Library or Stats loads its data.
    SwitchTab {
        tab: Tab,
    },
    ToggleInspector,
    /// Sets the highlight colour of every selected verse. `None` removes it.
    HighlightVerse {
        color: Option<String>,
    },
    /// Adds a note to the first selected verse. Blank text is ignored.
    SaveNote {
        text: String,
    },
    DeleteNote {
        id: i64,
    },
    /// Adds or removes a bookmark on the first selected verse.
    ToggleBookmark,
    /// Copies the selected verses, with references, to the clipboard.
    CopyVerse,
    AnnotationsLoaded {
        passage: Passage,
        annotations: ChapterAnnotations,
    },
    UserDataFailed {
        error: String,
    },
    StudyLoaded {
        passage: Passage,
        verse: u16,
        words: Vec<StudyWord>,
        cross_refs: Vec<CrossRefView>,
        lexicon: Option<LexiconView>,
    },
    StudyFailed {
        passage: Passage,
        verse: u16,
        error: String,
    },
    /// Selects an interlinear word of the study verse and looks up its Strong's entry.
    SelectWord {
        index: usize,
    },
    /// Saves the study lexicon entry as a favorite, or removes it when it already is one.
    ToggleLexiconFavorite,
    LexiconLoaded {
        strongs: String,
        entry: Option<LexiconView>,
    },
    LoadNotes,
    NotesLoaded {
        notes: Vec<NoteSummary>,
    },
    NotesFailed {
        error: String,
    },
    /// Navigates to a note from the notes list and selects its verse.
    OpenNote {
        id: i64,
    },
    LoadLibrary,
    LibraryLoaded {
        data: LibraryData,
    },
    LibraryFailed {
        error: String,
    },
    /// Opens a Bible link (`metanoia://bible/John/3/16`); see [`crate::parse_link`].
    OpenLink {
        uri: String,
    },
    /// Result of `Effect::ResolveLink`: the work id, or `None` when no book matched `book`.
    LinkResolved {
        book: String,
        work: Option<String>,
        chapter: u16,
        verse: Option<u16>,
    },
    /// Shows a passage with one verse selected (library entries, notes, search hits).
    OpenVerse {
        passage: Passage,
        verse: u16,
    },
    OpenSearch,
    CloseSearch,
    ClearSearch,
    /// Navigates to a search result and selects its verse.
    OpenSearchHit {
        index: usize,
    },
    LoadStats,
    /// Clears all reading progress and events, then reloads the stats. The UI asks for
    /// confirmation first.
    ResetHistory,
    StatsLoaded {
        summary: StatsSummary,
    },
    StatsFailed {
        error: String,
    },
    LlmFinished {
        id: u64,
        result: Result<String, String>,
    },
    UpdateChecked {
        result: Result<Option<crate::model::UpdateNotice>, String>,
        at_ms: i64,
    },
    BackupFinished {
        result: Result<(), String>,
        at_ms: i64,
    },
    /// Clock tick with epoch milliseconds. Records the chapter as read once it has stayed open long enough.
    Tick {
        now_ms: i64,
    },
}

/// Work requested by the reducer. The runtime runs these and feeds results back as `Action`s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // `PersistSettings` carries the whole settings struct by design.
pub enum Effect {
    LoadChapter(Passage),
    /// Loads the chapter of `passage` in the second pane's witness.
    LoadParallel(Passage),
    /// Loads these chapters into the runtime cache without reporting them (idle prefetch).
    Prefetch {
        passages: Vec<Passage>,
    },
    Search {
        query: String,
        version: String,
    },
    Synthesize {
        verses: Vec<Verse>,
        voice: String,
    },
    StopAudio,
    PauseAudio,
    ResumeAudio,
    PersistSettings(crate::settings::Settings),
    LoadAnnotations(Passage),
    SetHighlight {
        passage: Passage,
        verses: Vec<u16>,
        color: Option<String>,
    },
    SaveNote {
        passage: Passage,
        verse: u16,
        content: String,
    },
    DeleteNote {
        id: i64,
    },
    /// Removes `bookmark_id` when present, otherwise adds a bookmark on `verse`.
    ToggleBookmark {
        passage: Passage,
        verse: u16,
        bookmark_id: Option<i64>,
    },
    CopyToClipboard {
        text: String,
    },
    LoadStudy {
        passage: Passage,
        verse: u16,
    },
    LoadLexicon {
        strongs: String,
    },
    SaveFavorite {
        strongs: String,
        lemma: String,
        definition: String,
    },
    DeleteFavorite {
        strongs: String,
    },
    LoadNotes,
    LoadLibrary,
    LoadStats,
    ClearReadingHistory,
    RecordChapterRead {
        passage: Passage,
        at_ms: i64,
    },
    PersistSession(Session),
    /// Asks the LLM endpoint for a completion; the reply comes back as `LlmFinished { id }`.
    LlmChat {
        id: u64,
        endpoint: String,
        model: String,
        system: String,
        user: String,
    },
    /// Resolves a link's book name to a work id, then opens it (`OpenVerse` or `Navigate`)
    /// in the current witness. An unknown book sets `user_error`.
    ResolveLink {
        book: String,
        chapter: u16,
        verse: Option<u16>,
    },
    /// Asks GitHub for the latest release; the result comes back as `UpdateChecked`.
    CheckUpdate {
        current: String,
        nightly: bool,
    },
    /// Copies the user database into `dir`; the result comes back as `BackupFinished`.
    BackupUserDb {
        dir: String,
        at_ms: i64,
    },
    /// Shows a desktop notification. Fire and forget.
    Notify {
        title: String,
        body: String,
    },
}
