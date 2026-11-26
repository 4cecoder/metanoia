//! Normalized activity events and the mapping from telemetry records.
//!
//! Assumptions about what the runtime emits (see [`names`]):
//! - a chapter becoming the reading view is a `Screen` record named `chapter_view`;
//! - the reader's active time is reported as `Metric` records named `active_dwell` with `dur_ms`,
//!   roughly every 60 s while reading (a heartbeat);
//! - `Lifecycle` records `idle` and `app_background` end the active span;
//! - dispatched study actions are `Action` records named after the action tag (`select_word`,
//!   `compare`, `save_note`, ...), or an explicit `study` record carrying a `kind` field.
//!   `navigate` is not an activity by itself: the `chapter_view` record covers reading.

use metanoia_telemetry::{Event, EventKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Telemetry names the runtime must emit for insights to see them.
pub mod names {
    /// `Screen`. Fields: `work` (canonical book, e.g. `"Psalms"`), `chapter`, `witness`,
    /// `language` (e.g. `"en"`, `"grc"`, `"gez"`), `layer` (see [`super::Layer`] keys), `author`?.
    pub const CHAPTER_VIEW: &str = "chapter_view";
    /// `Metric` with `dur_ms`: active reading time that ended at this record. Credited
    /// up to [`crate::session::DWELL_CAP_MS`].
    pub const DWELL: &str = "active_dwell";
    /// `Lifecycle`: no input for a while.
    pub const IDLE: &str = "idle";
    /// `Lifecycle`: the app moved to the background.
    pub const APP_BACKGROUND: &str = "app_background";
    /// `Action`: explicit study record. Field `kind` (a [`super::StudyKind`] key), `lemma`?,
    /// `work`?, `chapter`?, `verse`?, `witness`?.
    pub const STUDY: &str = "study";
    /// `Action` (`select_word`): interlinear word lookup. Field `strongs`? is the lemma.
    pub const SELECT_WORD: &str = "select_word";
    /// `Action` (`compare`): another tradition compared. Fields `work`, `chapter`, `verse`, `witness`.
    pub const COMPARE: &str = "compare";
    /// `Action` (`save_note`): fields `work`, `chapter`, `verse`.
    pub const SAVE_NOTE: &str = "save_note";
    /// `Action` (`toggle_bookmark`): fields `work`, `chapter`, `verse`.
    pub const TOGGLE_BOOKMARK: &str = "toggle_bookmark";
    /// `Action` (`highlight_verse`): fields `work`, `chapter`, `verse`.
    pub const HIGHLIGHT_VERSE: &str = "highlight_verse";
}

/// The layers of the canon shown in the heatmap and mixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Orthodox,
    Ethiopian,
    SecondTemple,
    Fathers,
}

impl Layer {
    pub const ALL: [Layer; 4] = [
        Layer::Orthodox,
        Layer::Ethiopian,
        Layer::SecondTemple,
        Layer::Fathers,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Layer::Orthodox => "orthodox",
            Layer::Ethiopian => "ethiopian",
            Layer::SecondTemple => "second_temple",
            Layer::Fathers => "fathers",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layer| layer.key() == text)
    }
}

/// Kind of study action (depth ring and achievements count these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyKind {
    Lexicon,
    Interlinear,
    Compare,
    Note,
    Highlight,
    Bookmark,
}

impl StudyKind {
    pub const ALL: [StudyKind; 6] = [
        StudyKind::Lexicon,
        StudyKind::Interlinear,
        StudyKind::Compare,
        StudyKind::Note,
        StudyKind::Highlight,
        StudyKind::Bookmark,
    ];

    pub fn key(self) -> &'static str {
        match self {
            StudyKind::Lexicon => "lexicon",
            StudyKind::Interlinear => "interlinear",
            StudyKind::Compare => "compare",
            StudyKind::Note => "note",
            StudyKind::Highlight => "highlight",
            StudyKind::Bookmark => "bookmark",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == text)
    }
}

/// The chapter being read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterRef {
    pub work: String,
    pub chapter: u16,
    /// Translation or text version (e.g. `"NKJV"`, `"LXX"`). Empty when unknown.
    pub witness: String,
    pub layer: Option<Layer>,
    /// Language code (e.g. `"en"`, `"grc"`). Empty when unknown.
    pub language: String,
    /// Patristic author, when the work has one.
    pub author: Option<String>,
}

/// A verse location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub work: String,
    pub chapter: u16,
    pub verse: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActivityKind {
    /// A chapter became the reading view.
    Read(ChapterRef),
    /// Active reading time (ms) that ended at this event.
    Dwell { ms: u64 },
    /// A study action.
    Study {
        kind: StudyKind,
        lemma: Option<String>,
        at: Option<Location>,
        witness: Option<String>,
    },
    /// No input for a while: ends the active span.
    Idle,
    /// The app went to the background: ends the active span.
    AppBackground,
}

/// One normalized activity event. `ts_ms` is UTC epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub ts_ms: i64,
    pub kind: ActivityKind,
}

impl ActivityEvent {
    pub fn new(ts_ms: i64, kind: ActivityKind) -> Self {
        Self { ts_ms, kind }
    }
}

/// Normalizes a telemetry record. Returns `None` for records that are not reading or study
/// activity, and for records missing the fields they need (a read without a work or chapter).
pub fn from_telemetry(event: &Event) -> Option<ActivityEvent> {
    let ts_ms = i64::try_from(event.ts_ms).ok()?;
    let kind = match (event.kind, event.name.as_str()) {
        (EventKind::Screen, names::CHAPTER_VIEW) => ActivityKind::Read(ChapterRef {
            work: text(event, "work")?,
            chapter: number(event, "chapter")?,
            witness: text(event, "witness").unwrap_or_default(),
            layer: text(event, "layer").as_deref().and_then(Layer::parse),
            language: text(event, "language").unwrap_or_default(),
            author: text(event, "author"),
        }),
        (EventKind::Metric, names::DWELL) => ActivityKind::Dwell {
            ms: dwell_ms(event.dur_ms?)?,
        },
        (EventKind::Lifecycle, names::IDLE) => ActivityKind::Idle,
        (EventKind::Lifecycle, names::APP_BACKGROUND) => ActivityKind::AppBackground,
        (EventKind::Action, names::STUDY) => ActivityKind::Study {
            kind: StudyKind::parse(&text(event, "kind")?)?,
            lemma: text(event, "lemma"),
            at: location(event),
            witness: text(event, "witness"),
        },
        (EventKind::Action, names::SELECT_WORD) => {
            study(StudyKind::Lexicon, text(event, "strongs"), event)
        }
        (EventKind::Action, names::COMPARE) => ActivityKind::Study {
            kind: StudyKind::Compare,
            lemma: None,
            at: location(event),
            witness: text(event, "witness"),
        },
        (EventKind::Action, names::SAVE_NOTE) => study(StudyKind::Note, None, event),
        (EventKind::Action, names::TOGGLE_BOOKMARK) => study(StudyKind::Bookmark, None, event),
        (EventKind::Action, names::HIGHLIGHT_VERSE) => study(StudyKind::Highlight, None, event),
        _ => return None,
    };
    Some(ActivityEvent::new(ts_ms, kind))
}

fn study(kind: StudyKind, lemma: Option<String>, event: &Event) -> ActivityKind {
    ActivityKind::Study {
        kind,
        lemma,
        at: location(event),
        witness: None,
    }
}

fn text(event: &Event, key: &str) -> Option<String> {
    event
        .fields
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn number(event: &Event, key: &str) -> Option<u16> {
    event
        .fields
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
}

fn location(event: &Event) -> Option<Location> {
    Some(Location {
        work: text(event, "work")?,
        chapter: number(event, "chapter")?,
        verse: number(event, "verse"),
    })
}

fn dwell_ms(dur_ms: f64) -> Option<u64> {
    if dur_ms.is_finite() && dur_ms >= 0.0 {
        // Float-to-int `as` saturates, which is what we want for absurd values.
        Some(dur_ms.round() as u64)
    } else {
        None
    }
}
