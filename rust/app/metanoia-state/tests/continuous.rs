#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Continuous reading: the window of chapters around the focused one.
mod support;

use metanoia_state::*;
use support::*;

fn ready_at(book: &str, chapter: u16) -> State {
    State {
        passage: p(book, chapter, None),
        chapter: Job::Ready(verses(3)),
        ..Default::default()
    }
}

fn run(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

/// Extends and completes the load, as the runtime would.
fn extend(state: &mut State, forward: bool) -> Vec<Effect> {
    let effects = run(state, Action::ExtendWindow { forward });
    for e in &effects {
        if let Effect::LoadChapter(passage) = e {
            run(
                state,
                Action::ChapterLoaded {
                    passage: passage.clone(),
                    verses: verses(2),
                },
            );
        }
    }
    effects
}

fn chapters(blocks: &[ChapterBlock]) -> Vec<(String, u16)> {
    blocks
        .iter()
        .map(|b| (b.passage.book.clone(), b.passage.chapter))
        .collect()
}

#[test]
fn extend_forward_appends_the_next_chapter_and_loads_it() {
    let mut s = ready_at("John", 3);
    let effects = run(&mut s, Action::ExtendWindow { forward: true });
    assert_eq!(effects, vec![Effect::LoadChapter(p("John", 4, None))]);
    assert_eq!(chapters(&s.reader.after), vec![("John".into(), 4)]);
    assert_eq!(s.reader.after[0].verses, Job::Loading);
}

#[test]
fn extend_backward_prepends_the_previous_chapter() {
    let mut s = ready_at("John", 3);
    let effects = run(&mut s, Action::ExtendWindow { forward: false });
    assert_eq!(effects, vec![Effect::LoadChapter(p("John", 2, None))]);
    assert_eq!(chapters(&s.reader.before), vec![("John".into(), 2)]);
}

#[test]
fn extend_crosses_book_boundaries_in_canon_order() {
    let mut s = ready_at("Genesis", 50);
    extend(&mut s, true);
    assert_eq!(chapters(&s.reader.after), vec![("Exodus".into(), 1)]);
    let mut s = ready_at("Exodus", 1);
    extend(&mut s, false);
    assert_eq!(chapters(&s.reader.before), vec![("Genesis".into(), 50)]);
}

#[test]
fn extend_stops_at_the_ends_of_the_canon() {
    let mut s = ready_at("Revelation", 22);
    assert!(run(&mut s, Action::ExtendWindow { forward: true }).is_empty());
    let mut s = ready_at("Genesis", 1);
    assert!(run(&mut s, Action::ExtendWindow { forward: false }).is_empty());
}

#[test]
fn extend_waits_while_the_edge_is_loading_and_for_the_focused_chapter() {
    let mut s = ready_at("John", 3);
    run(&mut s, Action::ExtendWindow { forward: true });
    assert!(run(&mut s, Action::ExtendWindow { forward: true }).is_empty());
    let mut s = State {
        passage: p("John", 3, None),
        chapter: Job::Loading,
        ..Default::default()
    };
    assert!(run(&mut s, Action::ExtendWindow { forward: true }).is_empty());
}

#[test]
fn loaded_chapters_fill_their_blocks() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    assert_eq!(s.reader.after[0].verses, Job::Ready(verses(2)));
    run(
        &mut s,
        Action::ChapterFailed {
            passage: p("John", 5, None),
            error: "stale".into(),
        },
    );
    assert_eq!(s.reader.after[0].verses, Job::Ready(verses(2)));
}

#[test]
fn window_is_trimmed_to_the_maximum_from_the_far_side() {
    let mut s = ready_at("John", 3);
    // Scroll forward: extend, then focus the new chapter, so the focused one moves along.
    for _ in 0..12 {
        extend(&mut s, true);
        let last = s.reader.after.last().unwrap().passage.clone();
        run(&mut s, Action::FocusChapter { passage: last });
        assert!(
            s.reader.before.len() + s.reader.after.len() < MAX_WINDOW,
            "window grew to {}",
            s.reader.before.len() + s.reader.after.len() + 1
        );
    }
    assert_eq!(s.passage.chapter, 15);
    assert_eq!(s.reader.before.first().unwrap().passage.chapter, 15 - 6);
}

#[test]
fn extension_stops_when_the_window_is_full_on_one_side() {
    let mut s = ready_at("John", 3);
    for _ in 0..10 {
        extend(&mut s, true);
    }
    assert_eq!(s.reader.after.len(), MAX_WINDOW - 1);
}

#[test]
fn focus_chapter_moves_focus_without_reloading() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    let effects = run(
        &mut s,
        Action::FocusChapter {
            passage: p("John", 4, None),
        },
    );
    assert_eq!(s.passage, p("John", 4, None));
    assert_eq!(s.chapter, Job::Ready(verses(2)));
    assert_eq!(chapters(&s.reader.before), vec![("John".into(), 3)]);
    assert_eq!(s.reader.before[0].verses, Job::Ready(verses(3)));
    assert!(effects.contains(&Effect::LoadAnnotations(p("John", 4, None))));
    assert!(effects
        .iter()
        .any(|e| matches!(e, Effect::PersistSession(sess) if sess.passage == p("John", 4, None))));
    assert!(!effects.iter().any(|e| matches!(e, Effect::LoadChapter(_))));
    assert!(s.selection.is_empty());
}

#[test]
fn focus_chapter_ignores_unknown_chapters_and_the_current_one() {
    let mut s = ready_at("John", 3);
    let before = s.clone();
    assert!(run(
        &mut s,
        Action::FocusChapter {
            passage: p("John", 9, None)
        }
    )
    .is_empty());
    assert!(run(
        &mut s,
        Action::FocusChapter {
            passage: p("John", 3, None)
        }
    )
    .is_empty());
    assert_eq!(s, before);
}

#[test]
fn focus_chapter_does_not_interrupt_narration() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    s.tts.status = TtsStatus::Playing;
    assert!(run(
        &mut s,
        Action::FocusChapter {
            passage: p("John", 4, None)
        }
    )
    .is_empty());
    assert_eq!(s.passage.chapter, 3);
}

#[test]
fn next_chapter_inside_the_window_is_a_focus_change_with_an_anchor() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    let seq = s.reader.anchor_seq;
    let effects = run(&mut s, Action::NextChapter);
    assert_eq!(s.passage, p("John", 4, None));
    assert!(!effects.iter().any(|e| matches!(e, Effect::LoadChapter(_))));
    assert_eq!(s.reader.anchor_seq, seq + 1);
    assert_eq!(
        s.reader.anchor,
        Some(ScrollAnchor {
            book: "John".into(),
            chapter: 4,
            verse: None
        })
    );
    assert_eq!(s.chapter, Job::Ready(verses(2)));
}

#[test]
fn navigating_outside_the_window_resets_it() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    extend(&mut s, false);
    let effects = run(
        &mut s,
        Action::Navigate {
            passage: p("Genesis", 5, Some(2)),
        },
    );
    assert!(effects.contains(&Effect::LoadChapter(p("Genesis", 5, Some(2)))));
    assert!(s.reader.before.is_empty() && s.reader.after.is_empty());
    assert_eq!(s.reader.anchor.as_ref().unwrap().verse, Some(2));
}

#[test]
fn open_verse_in_the_window_selects_it_without_reloading() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    let effects = run(
        &mut s,
        Action::OpenVerse {
            passage: p("John", 4, Some(2)),
            verse: 2,
        },
    );
    assert_eq!(s.passage.chapter, 4);
    assert!(s.selection.contains(&2));
    assert!(!effects.iter().any(|e| matches!(e, Effect::LoadChapter(_))));
}

#[test]
fn prefetch_asks_for_the_neighbours_once_per_chapter() {
    let mut s = ready_at("John", 3);
    let effects = run(&mut s, Action::PrefetchNeighbours);
    let Effect::Prefetch { passages } = &effects[0] else {
        panic!("expected prefetch, got {effects:?}");
    };
    assert_eq!(
        passages,
        &vec![
            p("John", 4, None),
            p("John", 5, None),
            p("John", 2, None),
            p("John", 1, None)
        ]
    );
    assert!(run(&mut s, Action::PrefetchNeighbours).is_empty());
}

#[test]
fn prefetch_includes_the_parallel_witness_and_crosses_books() {
    let mut s = ready_at("Genesis", 50);
    s.settings.parallel = true;
    s.settings.parallel_witness = "eng-web".into();
    let effects = run(&mut s, Action::PrefetchNeighbours);
    let Effect::Prefetch { passages } = &effects[0] else {
        panic!("expected prefetch");
    };
    assert!(passages.contains(&p("Exodus", 1, None)));
    assert!(passages.contains(&Passage::new("eng-web", "Exodus", 1, None)));
    assert!(passages.contains(&p("Genesis", 49, None)));
}

#[test]
fn prefetch_waits_for_a_ready_chapter() {
    let mut s = State {
        passage: p("John", 3, None),
        chapter: Job::Loading,
        ..Default::default()
    };
    assert!(run(&mut s, Action::PrefetchNeighbours).is_empty());
}

#[test]
fn parallel_loads_follow_the_window_blocks() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    let patch = SettingsPatch {
        parallel: Some(true),
        parallel_witness: Some("eng-web".into()),
        ..SettingsPatch::default()
    };
    let effects = run(&mut s, Action::UpdateSettings { patch });
    let neighbour = Passage::new("eng-web", "John", 4, None);
    assert!(effects.contains(&Effect::LoadParallel(neighbour.clone())));
    assert_eq!(s.reader.after[0].parallel, Job::Loading);
    run(
        &mut s,
        Action::ParallelLoaded {
            passage: neighbour,
            verses: verses(2),
        },
    );
    assert_eq!(s.reader.after[0].parallel, Job::Ready(verses(2)));
}

#[test]
fn extension_loads_the_parallel_chapter_when_parallel_is_on() {
    let mut s = ready_at("John", 3);
    s.settings.parallel = true;
    s.settings.parallel_witness = "eng-web".into();
    let effects = run(&mut s, Action::ExtendWindow { forward: true });
    assert!(effects.contains(&Effect::LoadParallel(Passage::new(
        "eng-web", "John", 4, None
    ))));
}

#[test]
fn window_state_roundtrips_through_json() {
    let mut s = ready_at("John", 3);
    extend(&mut s, true);
    let json = serde_json::to_string(&s).unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(back, s);
}
