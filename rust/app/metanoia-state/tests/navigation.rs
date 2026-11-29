#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use std::collections::BTreeSet;

use metanoia_state::*;
use support::*;

/// Orthodox order around the OT/NT seam: Malachi, then the NT in its own order.
struct OrthodoxSeam;

impl Canon for OrthodoxSeam {
    fn chapter_count(&self, book: &str) -> Option<u16> {
        match book {
            "Malachi" => Some(4),
            "Matthew" => Some(28),
            "Mark" => Some(16),
            _ => None,
        }
    }
    fn next_book(&self, book: &str) -> Option<String> {
        match book {
            "Malachi" => Some("Matthew".to_string()),
            "Matthew" => Some("Mark".to_string()),
            _ => None,
        }
    }
    fn prev_book(&self, book: &str) -> Option<String> {
        match book {
            "Matthew" => Some("Malachi".to_string()),
            "Mark" => Some("Matthew".to_string()),
            _ => None,
        }
    }
}

fn ready(book: &str, chapter: u16, n: u16) -> State {
    State {
        passage: p(book, chapter, None),
        chapter: Job::Ready(verses(n)),
        ..Default::default()
    }
}

fn selected(state: &State) -> Vec<u16> {
    state.selection.iter().copied().collect()
}

fn move_by(state: &mut State, delta: i32) -> Vec<Effect> {
    reduce(state, Action::MoveVerse { delta }, &OrthodoxSeam)
}

#[test]
fn move_down_from_nothing_selects_first_verse() {
    let mut s = ready("John", 3, 5);
    move_by(&mut s, 1);
    assert_eq!(selected(&s), vec![1]);
}

#[test]
fn move_up_from_nothing_selects_last_verse() {
    let mut s = ready("John", 3, 5);
    move_by(&mut s, -1);
    assert_eq!(selected(&s), vec![5]);
}

#[test]
fn move_steps_one_verse_and_clamps_at_both_ends() {
    let mut s = ready("John", 3, 3);
    move_by(&mut s, 1);
    move_by(&mut s, 1);
    assert_eq!(selected(&s), vec![2]);
    move_by(&mut s, 1);
    assert_eq!(selected(&s), vec![3]);
    // At the last verse: no change and no effects.
    let before = s.clone();
    assert!(move_by(&mut s, 1).is_empty());
    assert_eq!(s, before);
    move_by(&mut s, -1);
    move_by(&mut s, -1);
    move_by(&mut s, -1);
    assert_eq!(selected(&s), vec![1]);
}

#[test]
fn move_with_several_selected_starts_from_the_edge_in_that_direction() {
    let mut s = ready("John", 3, 6);
    s.selection = BTreeSet::from([2, 4]);
    move_by(&mut s, 1);
    assert_eq!(
        selected(&s),
        vec![5],
        "down starts from the lowest-to-highest edge"
    );
    let mut s = ready("John", 3, 6);
    s.selection = BTreeSet::from([2, 4]);
    move_by(&mut s, -1);
    assert_eq!(selected(&s), vec![1], "up starts from the first selected");
}

#[test]
fn move_is_a_no_op_while_the_chapter_is_loading() {
    let mut s = State {
        passage: p("John", 3, None),
        chapter: Job::Loading,
        ..Default::default()
    };
    let before = s.clone();
    assert!(move_by(&mut s, 1).is_empty());
    assert_eq!(s, before);
}

#[test]
fn move_on_an_empty_chapter_is_a_no_op() {
    let mut s = ready("John", 3, 0);
    assert!(move_by(&mut s, 1).is_empty());
    assert!(s.selection.is_empty());
}

#[test]
fn next_chapter_at_a_book_end_crosses_into_the_next_book_in_orthodox_order() {
    let mut s = ready("Malachi", 4, 6);
    let effects = reduce(&mut s, Action::NextChapter, &OrthodoxSeam);
    assert_eq!(s.passage.book, "Matthew");
    assert_eq!(s.passage.chapter, 1);
    assert!(effects.contains(&Effect::LoadChapter(p("Matthew", 1, None))));
}

#[test]
fn prev_chapter_at_the_first_chapter_crosses_back_to_the_last_chapter_of_the_prior_book() {
    let mut s = ready("Matthew", 1, 6);
    let effects = reduce(&mut s, Action::PrevChapter, &OrthodoxSeam);
    assert_eq!(s.passage.book, "Malachi");
    assert_eq!(s.passage.chapter, 4);
    assert!(effects.contains(&Effect::LoadChapter(p("Malachi", 4, None))));
}

#[test]
fn move_verse_serializes_as_snake_case() {
    let json = serde_json::to_value(Action::MoveVerse { delta: -1 }).unwrap();
    assert_eq!(json["type"], "move_verse");
    assert_eq!(json["delta"], -1);
}
