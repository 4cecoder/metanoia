#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Saving a Strong's entry as a lexicon favorite: toggling flips the flag and persists.

use metanoia_state::{
    reduce, Action, Canon, Effect, Job, LexiconView, State, StudyData, StudyWord,
};

struct NoBooks;

impl Canon for NoBooks {
    fn chapter_count(&self, _book: &str) -> Option<u16> {
        None
    }
    fn next_book(&self, _book: &str) -> Option<String> {
        None
    }
    fn prev_book(&self, _book: &str) -> Option<String> {
        None
    }
}

fn study_with(lexicon: Option<LexiconView>) -> State {
    State {
        study: Job::Ready(StudyData {
            verse: 1,
            words: vec![StudyWord {
                strongs: "G2316".into(),
                ..StudyWord::default()
            }],
            cross_refs: vec![],
            selected_word: Some(0),
            lexicon,
        }),
        ..State::default()
    }
}

fn theos() -> LexiconView {
    LexiconView {
        strongs: "G2316".into(),
        lemma: "theos".into(),
        definition: "God".into(),
        ..LexiconView::default()
    }
}

#[test]
fn toggle_favorite_saves_then_deletes_and_flips_the_flag() {
    let mut s = study_with(Some(theos()));
    let saved = reduce(&mut s, Action::ToggleLexiconFavorite, &NoBooks);
    assert_eq!(
        saved,
        vec![Effect::SaveFavorite {
            strongs: "G2316".into(),
            lemma: "theos".into(),
            definition: "God".into(),
        }]
    );
    assert!(matches!(&s.study, Job::Ready(d) if d.lexicon.as_ref().is_some_and(|l| l.favorite)));

    let removed = reduce(&mut s, Action::ToggleLexiconFavorite, &NoBooks);
    assert_eq!(
        removed,
        vec![Effect::DeleteFavorite {
            strongs: "G2316".into()
        }]
    );
    assert!(matches!(&s.study, Job::Ready(d) if d.lexicon.as_ref().is_some_and(|l| !l.favorite)));
}

#[test]
fn toggle_favorite_without_an_entry_does_nothing() {
    let mut s = study_with(None);
    assert!(reduce(&mut s, Action::ToggleLexiconFavorite, &NoBooks).is_empty());
}
