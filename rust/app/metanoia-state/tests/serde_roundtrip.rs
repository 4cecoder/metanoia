#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

fn every_action() -> Vec<Action> {
    vec![
        Action::Navigate {
            passage: p("John", 3, Some(16)),
        },
        Action::NextChapter,
        Action::PrevChapter,
        Action::ExtendWindow { forward: true },
        Action::FocusChapter {
            passage: p("John", 4, None),
        },
        Action::PrefetchNeighbours,
        Action::SelectVerse { number: 2 },
        Action::ClearSelection,
        Action::SetSearchQuery {
            query: "love".into(),
        },
        Action::SubmitSearch,
        Action::SearchLoaded {
            query: "love".into(),
            results: vec![SearchHit {
                passage: p("John", 3, Some(16)),
                text: "t".into(),
            }],
        },
        Action::SearchFailed {
            query: "love".into(),
            error: "e".into(),
        },
        Action::ChapterLoaded {
            passage: p("John", 3, None),
            verses: verses(2),
        },
        Action::ChapterFailed {
            passage: p("John", 3, None),
            error: "e".into(),
        },
        Action::TtsPlay,
        Action::TtsPause,
        Action::TtsStop,
        Action::TtsVerseStarted { number: 4 },
        Action::TtsFinished,
        Action::UpdateSettings {
            patch: SettingsPatch {
                speech_speed: Some(1.5),
                ..Default::default()
            },
        },
        Action::TogglePanel {
            panel: Panel::Interlinear,
        },
    ]
}

#[test]
fn every_action_roundtrips_through_json() {
    for action in every_action() {
        let json = serde_json::to_string(&action).unwrap();
        let back: Action = serde_json::from_str(&json).unwrap();
        assert_eq!(back, action, "roundtrip failed for {json}");
    }
}

#[test]
fn action_uses_tagged_type_field() {
    let json = serde_json::to_value(Action::NextChapter).unwrap();
    assert_eq!(json, serde_json::json!({"type": "next_chapter"}));
    let json = serde_json::to_value(Action::TtsVerseStarted { number: 4 }).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"type": "tts_verse_started", "number": 4})
    );
}

#[test]
fn default_state_roundtrips_through_json() {
    let s = State::default();
    let json = serde_json::to_string(&s).unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(back, s);
}

#[test]
fn populated_state_roundtrips_through_json() {
    let mut s = State {
        passage: p("John", 3, Some(16)),
        chapter: Job::Ready(verses(3)),
        search_query: "love".into(),
        search: Job::Failed("nope".into()),
        ..Default::default()
    };
    s.selection.insert(2);
    s.panels.notes = true;
    s.tts.status = TtsStatus::Paused;
    s.tts.current_verse = Some(2);
    s.settings.theme_mode = "dark".into();
    let json = serde_json::to_string(&s).unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(back, s);
}
