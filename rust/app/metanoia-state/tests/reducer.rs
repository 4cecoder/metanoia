#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

/// Effects of a navigation to `passage` from a default (Reader) state.
fn nav_effects(passage: Passage) -> Vec<Effect> {
    let session = Session {
        passage: passage.clone(),
        active_tab: Tab::Reader,
        inspector_open: false,
    };
    vec![
        Effect::LoadChapter(passage.clone()),
        Effect::LoadAnnotations(passage),
        Effect::PersistSession(session),
    ]
}

fn reduce_with(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

/// One row per action / behaviour: (name, starting state, action, expected effects, predicate on result).
type Case = (
    &'static str,
    fn() -> State,
    Action,
    Vec<Effect>,
    fn(&State) -> bool,
);

fn default_state() -> State {
    State::default()
}

fn ready_state() -> State {
    State {
        passage: p("John", 3, None),
        chapter: Job::Ready(verses(5)),
        ..Default::default()
    }
}

fn ready_with_tts_voice() -> State {
    let mut s = ready_state();
    s.settings.selected_voice = "voice_x".to_string();
    s.tts.voice = "voice_x".to_string();
    s
}

fn synthesizing_state() -> State {
    let mut s = ready_state();
    s.tts.status = TtsStatus::Synthesizing;
    s.tts.current_verse = Some(1);
    s
}

fn playing_state() -> State {
    let mut s = ready_state();
    s.tts.status = TtsStatus::Playing;
    s.tts.current_verse = Some(2);
    s
}

fn paused_state() -> State {
    let mut s = playing_state();
    s.tts.status = TtsStatus::Paused;
    s
}

fn loading_chapter_state() -> State {
    State {
        passage: p("John", 3, None),
        chapter: Job::Loading,
        ..Default::default()
    }
}

#[test]
fn table_one_case_per_action() {
    let cases: Vec<Case> = vec![
        (
            "navigate loads passage and clears selection",
            ready_state,
            Action::Navigate {
                passage: p("John", 3, Some(16)),
            },
            nav_effects(p("John", 3, Some(16))),
            |s| s.passage.verse == Some(16) && s.chapter == Job::Loading && s.selection.is_empty(),
        ),
        (
            "next_chapter inside book",
            default_state,
            Action::NextChapter,
            nav_effects(p("Genesis", 2, None)),
            |s| s.passage.chapter == 2 && s.passage.book == "Genesis",
        ),
        (
            "prev_chapter inside book",
            || {
                let mut s = default_state();
                s.passage = p("Genesis", 2, None);
                s
            },
            Action::PrevChapter,
            nav_effects(p("Genesis", 1, None)),
            |s| s.passage.chapter == 1,
        ),
        (
            "select_verse toggles on",
            ready_state,
            Action::SelectVerse { number: 3 },
            vec![],
            |s| s.selection.contains(&3),
        ),
        (
            "clear_selection empties set",
            || {
                let mut s = ready_state();
                s.selection.insert(1);
                s.selection.insert(2);
                s
            },
            Action::ClearSelection,
            vec![],
            |s| s.selection.is_empty(),
        ),
        (
            "set_search_query stores text without effects",
            default_state,
            Action::SetSearchQuery {
                query: "love".to_string(),
            },
            vec![],
            |s| s.search_query == "love" && s.search == Job::Idle,
        ),
        (
            "submit_search starts job",
            || {
                let mut s = default_state();
                s.search_query = "love".to_string();
                s
            },
            Action::SubmitSearch,
            vec![Effect::Search {
                query: "love".to_string(),
                version: "greek-bible".to_string(),
            }],
            |s| s.search == Job::Loading,
        ),
        (
            "submit_search with blank query is a no-op",
            || {
                let mut s = default_state();
                s.search_query = "   ".to_string();
                s
            },
            Action::SubmitSearch,
            vec![],
            |s| s.search == Job::Idle,
        ),
        (
            "chapter_loaded for current passage fills verses",
            loading_chapter_state,
            Action::ChapterLoaded {
                passage: p("John", 3, None),
                verses: verses(5),
            },
            vec![],
            |s| s.chapter == Job::Ready(verses(5)),
        ),
        (
            "chapter_failed for current passage sets failure",
            loading_chapter_state,
            Action::ChapterFailed {
                passage: p("John", 3, None),
                error: "boom".to_string(),
            },
            vec![],
            |s| s.chapter == Job::Failed("boom".to_string()),
        ),
        (
            "search_loaded for current query sets results",
            || {
                let mut s = default_state();
                s.search_query = "love".to_string();
                s.search = Job::Loading;
                s
            },
            Action::SearchLoaded {
                query: "love".to_string(),
                results: vec![SearchHit {
                    passage: p("John", 3, Some(16)),
                    text: "For God so loved".to_string(),
                }],
            },
            vec![],
            |s| matches!(&s.search, Job::Ready(h) if h.len() == 1),
        ),
        (
            "search_failed for current query sets failure",
            || {
                let mut s = default_state();
                s.search_query = "love".to_string();
                s.search = Job::Loading;
                s
            },
            Action::SearchFailed {
                query: "love".to_string(),
                error: "down".to_string(),
            },
            vec![],
            |s| s.search == Job::Failed("down".to_string()),
        ),
        (
            "tts_play from idle synthesizes from first verse",
            ready_with_tts_voice,
            Action::TtsPlay,
            vec![Effect::Synthesize {
                verses: verses(5),
                voice: "voice_x".to_string(),
            }],
            |s| s.tts.status == TtsStatus::Synthesizing && s.tts.current_verse == Some(1),
        ),
        (
            "tts_play while paused resumes audio",
            paused_state,
            Action::TtsPlay,
            vec![Effect::ResumeAudio],
            |s| s.tts.status == TtsStatus::Playing,
        ),
        (
            "tts_play without a loaded chapter is a no-op",
            default_state,
            Action::TtsPlay,
            vec![],
            |s| s.tts.status == TtsStatus::Idle,
        ),
        (
            "tts_pause while playing pauses audio",
            playing_state,
            Action::TtsPause,
            vec![Effect::PauseAudio],
            |s| s.tts.status == TtsStatus::Paused,
        ),
        (
            "tts_pause while idle is a no-op",
            ready_state,
            Action::TtsPause,
            vec![],
            |s| s.tts.status == TtsStatus::Idle,
        ),
        (
            "tts_stop while playing stops audio",
            playing_state,
            Action::TtsStop,
            vec![Effect::StopAudio],
            |s| s.tts.status == TtsStatus::Idle && s.tts.current_verse.is_none(),
        ),
        (
            "tts_verse_started marks playing and verse",
            synthesizing_state,
            Action::TtsVerseStarted { number: 4 },
            vec![],
            |s| s.tts.status == TtsStatus::Playing && s.tts.current_verse == Some(4),
        ),
        (
            "tts_finished returns to idle",
            playing_state,
            Action::TtsFinished,
            vec![],
            |s| s.tts.status == TtsStatus::Idle && s.tts.current_verse.is_none(),
        ),
        (
            "toggle_panel opens notes",
            default_state,
            Action::TogglePanel {
                panel: Panel::Notes,
            },
            vec![],
            |s| s.panels.notes && !s.panels.lexicon && !s.panels.interlinear,
        ),
    ];

    for (name, make, action, want_effects, check) in cases {
        let mut state = make();
        let effects = reduce_with(&mut state, action);
        assert_eq!(effects, want_effects, "effects for case: {name}");
        assert!(
            check(&state),
            "state check failed for case: {name}: {state:?}"
        );
    }
}

#[test]
fn tts_verse_started_after_stop_is_ignored() {
    let mut s = ready_state();
    let before = s.clone();
    let effects = reduce_with(&mut s, Action::TtsVerseStarted { number: 4 });
    assert!(effects.is_empty());
    assert_eq!(s, before);
}

#[test]
fn select_verse_twice_deselects() {
    let mut s = ready_state();
    reduce_with(&mut s, Action::SelectVerse { number: 3 });
    reduce_with(&mut s, Action::SelectVerse { number: 3 });
    assert!(s.selection.is_empty());
}

#[test]
fn toggle_panel_twice_closes() {
    let mut s = default_state();
    reduce_with(
        &mut s,
        Action::TogglePanel {
            panel: Panel::Lexicon,
        },
    );
    reduce_with(
        &mut s,
        Action::TogglePanel {
            panel: Panel::Lexicon,
        },
    );
    assert!(!s.panels.lexicon);
}

#[test]
fn next_chapter_at_last_chapter_wraps_to_next_book() {
    let mut s = default_state();
    s.passage = p("Genesis", 50, Some(3));
    let effects = reduce_with(&mut s, Action::NextChapter);
    assert_eq!(effects, nav_effects(p("Exodus", 1, None)));
    assert_eq!(s.passage.book, "Exodus");
    assert_eq!(s.passage.chapter, 1);
    assert_eq!(s.passage.verse, None);
}

#[test]
fn prev_chapter_at_first_chapter_wraps_to_last_chapter_of_prev_book() {
    let mut s = default_state();
    s.passage = p("Exodus", 1, None);
    let effects = reduce_with(&mut s, Action::PrevChapter);
    assert_eq!(effects, nav_effects(p("Genesis", 50, None)));
}

#[test]
fn next_chapter_at_end_of_canon_is_noop() {
    let mut s = default_state();
    s.passage = p("Revelation", 22, None);
    let before = s.clone();
    let effects = reduce_with(&mut s, Action::NextChapter);
    assert!(effects.is_empty());
    assert_eq!(s, before);
}

#[test]
fn prev_chapter_at_start_of_canon_is_noop() {
    let mut s = default_state();
    let before = s.clone();
    let effects = reduce_with(&mut s, Action::PrevChapter);
    assert!(effects.is_empty());
    assert_eq!(s, before);
}

#[test]
fn stale_chapter_loaded_for_other_passage_is_ignored() {
    let mut s = loading_chapter_state();
    let before = s.clone();
    let effects = reduce_with(
        &mut s,
        Action::ChapterLoaded {
            passage: p("Exodus", 20, None),
            verses: verses(3),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(s, before);
}

#[test]
fn stale_chapter_failed_for_other_passage_is_ignored() {
    let mut s = loading_chapter_state();
    let before = s.clone();
    reduce_with(
        &mut s,
        Action::ChapterFailed {
            passage: p("Exodus", 20, None),
            error: "x".to_string(),
        },
    );
    assert_eq!(s, before);
}

#[test]
fn stale_search_loaded_for_old_query_is_ignored() {
    let mut s = default_state();
    s.search_query = "faith".to_string();
    s.search = Job::Loading;
    let before = s.clone();
    reduce_with(
        &mut s,
        Action::SearchLoaded {
            query: "love".to_string(),
            results: vec![],
        },
    );
    assert_eq!(s, before);
}

#[test]
fn tts_play_from_selected_verse_only_synthesizes_remaining() {
    let mut s = ready_with_tts_voice();
    s.selection.insert(3);
    let effects = reduce_with(&mut s, Action::TtsPlay);
    assert_eq!(
        effects,
        vec![Effect::Synthesize {
            verses: verses(5)[2..].to_vec(),
            voice: "voice_x".to_string()
        }]
    );
    assert_eq!(s.tts.current_verse, Some(3));
}

#[test]
fn update_settings_clamps_ranges_and_persists() {
    let mut s = default_state();
    let patch = SettingsPatch {
        speech_speed: Some(5.0),
        speech_temperature: Some(0.0),
        english_font_size: Some(60),
        ancient_font_size: Some(5),
        ..Default::default()
    };
    let effects = reduce_with(&mut s, Action::UpdateSettings { patch });
    assert_eq!(s.settings.speech_speed, 2.0);
    assert_eq!(s.settings.speech_temperature, 0.1);
    assert_eq!(s.settings.english_font_size, 48);
    assert_eq!(s.settings.ancient_font_size, 10);
    assert_eq!(effects, vec![Effect::PersistSettings(s.settings.clone())]);
}

#[test]
fn update_settings_partial_keeps_other_fields() {
    let mut s = default_state();
    let before = s.settings.clone();
    let patch = SettingsPatch {
        theme_mode: Some("dark".to_string()),
        ..Default::default()
    };
    reduce_with(&mut s, Action::UpdateSettings { patch });
    assert_eq!(s.settings.theme_mode, "dark");
    assert_eq!(s.settings.selected_voice, before.selected_voice);
    assert_eq!(s.settings.speech_speed, before.speech_speed);
}

#[test]
fn update_settings_voice_change_updates_tts_voice() {
    let mut s = default_state();
    let patch = SettingsPatch {
        selected_voice: Some("voice_y".to_string()),
        ..Default::default()
    };
    reduce_with(&mut s, Action::UpdateSettings { patch });
    assert_eq!(s.tts.voice, "voice_y");
}
