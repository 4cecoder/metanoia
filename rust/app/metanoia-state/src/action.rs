use serde::{Deserialize, Serialize};

use crate::model::{Panel, Passage, SearchHit, Verse};
use crate::settings::{Settings, SettingsPatch};

/// User intents and effect results. Wire format: `{"type": "snake_case_name", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Navigate {
        passage: Passage,
    },
    NextChapter,
    PrevChapter,
    /// Toggles the verse in the selection set.
    SelectVerse {
        number: u16,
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
    TtsPlay,
    TtsPause,
    TtsStop,
    TtsVerseStarted {
        number: u16,
    },
    TtsFinished,
    UpdateSettings {
        patch: SettingsPatch,
    },
    TogglePanel {
        panel: Panel,
    },
}

/// Work requested by the reducer. The runtime runs these and feeds results back as `Action`s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Effect {
    LoadChapter(Passage),
    Search { query: String, version: String },
    Synthesize { verses: Vec<Verse>, voice: String },
    StopAudio,
    PauseAudio,
    ResumeAudio,
    PersistSettings(Settings),
}
