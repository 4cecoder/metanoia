//! Shared app state: one `State`, pure `reduce`, and a `Store` that wraps both.
//!
//! UIs send `Action`s and render `State`. `reduce` returns `Effect`s (load,
//! search, synthesize, persist, user-data writes) which the runtime executes; their
//! results come back as `Action`s. This crate has no IO and no other metanoia
//! dependencies.

mod action;
mod integrations;
mod link;
mod model;
mod reducer;
mod session;
mod settings;
mod store;

pub use action::{Action, Effect};
pub use link::{parse_link, LinkRef};
pub use model::{
    BookCount, BookmarkEntry, ChapterAnnotations, ChapterBlock, ChapterCount, CrossRefView,
    HighlightEntry, Job, LexiconView, LibraryCounts, LibraryData, LlmKind, LlmView, NoteSummary,
    Panel, Panels, Passage, ReaderWindow, ReadingClock, ReadingHabits, ScrollAnchor, SearchHit,
    State, StatsSummary, StudyData, StudyWord, Tab, Tts, TtsStatus, UpdateNotice, Verse,
    MAX_WINDOW,
};
pub use reducer::{reduce, Canon, CHAPTER_READ_AFTER_MS, PREFETCH_REACH};
pub use session::Session;
pub use settings::{GlassQuality, Settings, SettingsPatch, WindowGeometry};
pub use store::Store;
