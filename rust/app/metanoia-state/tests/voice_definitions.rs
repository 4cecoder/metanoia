#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

fn reduce_with(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

fn lexicon(strongs: &str, definition: &str) -> LexiconView {
    LexiconView {
        strongs: strongs.to_string(),
        lemma: "agape".to_string(),
        definition: definition.to_string(),
        ..Default::default()
    }
}

/// Study ready on verse 1 with one word (G26, selected), speak-on-tap set as given.
fn study_with_selected_word(speak_on_tap: bool) -> State {
    let mut s = State::default();
    s.tts.voice = "voice_x".to_string();
    s.settings.speak_definitions_on_tap = speak_on_tap;
    s.study = Job::Ready(StudyData {
        verse: 1,
        words: vec![StudyWord {
            original_text: "ἀγάπη".to_string(),
            strongs: "G26".to_string(),
            translation: "love".to_string(),
            lemma: "agape".to_string(),
            morph: String::new(),
        }],
        cross_refs: vec![],
        selected_word: Some(0),
        lexicon: None,
    });
    s
}

#[test]
fn tapping_a_lexicon_entry_speaks_its_definition_when_enabled() {
    let mut s = study_with_selected_word(true);
    let effects = reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "G26".to_string(),
            entry: Some(lexicon("G26", "unselfish love")),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::Synthesize {
            verses: vec![Verse {
                number: 0,
                text: "agape: unselfish love".to_string(),
            }],
            voice: "voice_x".to_string(),
        }]
    );
    assert_eq!(s.tts.status, TtsStatus::Synthesizing);
}

#[test]
fn lexicon_entry_is_silent_when_speak_definitions_is_off() {
    let mut s = study_with_selected_word(false);
    let effects = reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "G26".to_string(),
            entry: Some(lexicon("G26", "unselfish love")),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(s.tts.status, TtsStatus::Idle);
}

#[test]
fn stale_or_empty_lexicon_entries_are_not_spoken() {
    let mut s = study_with_selected_word(true);
    let effects = reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "G999".to_string(),
            entry: Some(lexicon("G999", "other")),
        },
    );
    assert!(effects.is_empty(), "entry for a different word");

    let mut s = study_with_selected_word(true);
    let effects = reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "G26".to_string(),
            entry: Some(lexicon("G26", "   ")),
        },
    );
    assert!(effects.is_empty(), "blank definition");
}
