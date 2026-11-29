#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

fn reduce_with(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

fn ready_with_voice() -> State {
    let mut s = State {
        passage: p("John", 3, None),
        chapter: Job::Ready(verses(5)),
        ..Default::default()
    };
    s.settings.selected_voice = "voice_x".to_string();
    s.tts.voice = "voice_x".to_string();
    s
}

fn playing_with_voice() -> State {
    let mut s = ready_with_voice();
    s.tts.status = TtsStatus::Playing;
    s.tts.current_verse = Some(2);
    s
}

#[test]
fn play_from_verse_idle_synthesizes_from_that_verse() {
    let mut s = ready_with_voice();
    let effects = reduce_with(&mut s, Action::TtsPlayFrom { verse: 3 });
    assert_eq!(
        effects,
        vec![Effect::Synthesize {
            verses: verses(5)[2..].to_vec(),
            voice: "voice_x".to_string(),
        }]
    );
    assert_eq!(s.tts.status, TtsStatus::Synthesizing);
    assert_eq!(s.tts.current_verse, Some(3));
}

#[test]
fn play_from_verse_while_playing_restarts_from_that_verse() {
    let mut s = playing_with_voice();
    let effects = reduce_with(&mut s, Action::TtsPlayFrom { verse: 4 });
    assert_eq!(
        effects,
        vec![
            Effect::StopAudio,
            Effect::Synthesize {
                verses: verses(5)[3..].to_vec(),
                voice: "voice_x".to_string(),
            },
        ]
    );
    assert_eq!(s.tts.current_verse, Some(4));
}

#[test]
fn play_from_unknown_verse_is_noop() {
    let mut s = ready_with_voice();
    let before = s.clone();
    assert!(reduce_with(&mut s, Action::TtsPlayFrom { verse: 99 }).is_empty());
    assert_eq!(s, before);
}

#[test]
fn speak_verse_synthesizes_only_that_verse() {
    let mut s = ready_with_voice();
    let effects = reduce_with(&mut s, Action::TtsSpeakVerse { number: 2 });
    assert_eq!(
        effects,
        vec![Effect::Synthesize {
            verses: vec![verses(5)[1].clone()],
            voice: "voice_x".to_string(),
        }]
    );
    assert_eq!(s.tts.status, TtsStatus::Synthesizing);
    assert_eq!(s.tts.current_verse, Some(2));
}

#[test]
fn speak_verse_unknown_number_is_noop() {
    let mut s = ready_with_voice();
    let before = s.clone();
    assert!(reduce_with(&mut s, Action::TtsSpeakVerse { number: 42 }).is_empty());
    assert_eq!(s, before);
}

#[test]
fn rerender_verse_while_playing_stops_then_synthesizes_that_verse_again() {
    let mut s = playing_with_voice();
    let effects = reduce_with(&mut s, Action::TtsRerenderVerse { number: 2 });
    assert_eq!(
        effects,
        vec![
            Effect::StopAudio,
            Effect::Synthesize {
                verses: vec![verses(5)[1].clone()],
                voice: "voice_x".to_string(),
            },
        ]
    );
    assert_eq!(s.tts.status, TtsStatus::Synthesizing);
}

#[test]
fn test_voice_plays_sample_with_selected_voice_without_a_chapter() {
    let mut s = State::default();
    s.tts.voice = "voice_x".to_string();
    let effects = reduce_with(&mut s, Action::TtsTestVoice);
    assert_eq!(effects.len(), 1);
    match &effects[0] {
        Effect::Synthesize { verses, voice } => {
            assert_eq!(voice, "voice_x");
            assert_eq!(verses.len(), 1);
            assert!(!verses[0].text.trim().is_empty());
        }
        other => panic!("expected Synthesize, got {other:?}"),
    }
    assert_eq!(s.tts.status, TtsStatus::Synthesizing);
}

#[test]
fn speak_text_synthesizes_typed_text() {
    let mut s = State::default();
    s.tts.voice = "voice_x".to_string();
    let effects = reduce_with(
        &mut s,
        Action::TtsSpeakText {
            text: "  In the beginning.  ".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::Synthesize {
            verses: vec![Verse {
                number: 0,
                text: "In the beginning.".to_string(),
            }],
            voice: "voice_x".to_string(),
        }]
    );
}

#[test]
fn speak_text_blank_is_noop() {
    let mut s = State::default();
    let before = s.clone();
    assert!(
        reduce_with(
            &mut s,
            Action::TtsSpeakText {
                text: "   ".to_string()
            }
        )
        .is_empty()
    );
    assert_eq!(s, before);
}

#[test]
fn speech_pitch_defaults_to_one_and_clamps() {
    assert!((Settings::default().speech_pitch - 1.0).abs() < f32::EPSILON);
    let mut s = State::default();
    reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                speech_pitch: Some(9.0),
                ..Default::default()
            },
        },
    );
    assert!((s.settings.speech_pitch - 2.0).abs() < f32::EPSILON);
}

#[test]
fn auto_scroll_during_tts_defaults_on_and_toggles() {
    assert!(Settings::default().auto_scroll_during_tts);
    let mut s = State::default();
    reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                auto_scroll_during_tts: Some(false),
                ..Default::default()
            },
        },
    );
    assert!(!s.settings.auto_scroll_during_tts);
}
