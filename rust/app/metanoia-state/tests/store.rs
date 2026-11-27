#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use std::cell::Cell;
use std::rc::Rc;

use metanoia_state::*;
use support::*;

#[test]
fn dispatch_returns_effects_and_updates_state() {
    let mut store = Store::new(State::default(), Box::new(TestCanon::new()));
    let effects = store.dispatch(Action::Navigate {
        passage: p("John", 3, None),
    });
    assert_eq!(effects[0], Effect::LoadChapter(p("John", 3, None)));
    assert!(effects.contains(&Effect::LoadAnnotations(p("John", 3, None))));
    assert_eq!(store.state().passage.book, "John");
}

#[test]
fn subscribers_notified_only_when_state_changes() {
    let mut store = Store::new(State::default(), Box::new(TestCanon::new()));
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    store.subscribe(move |_| c.set(c.get() + 1));

    store.dispatch(Action::ClearSelection); // no change
    assert_eq!(calls.get(), 0);
    store.dispatch(Action::SelectVerse { number: 1 });
    assert_eq!(calls.get(), 1);
}

#[test]
fn snapshot_json_parses_back_to_state() {
    let mut store = Store::new(State::default(), Box::new(TestCanon::new()));
    store.dispatch(Action::SetSearchQuery {
        query: "grace".into(),
    });
    let json = store.snapshot_json().unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, store.state());
}

#[test]
fn dispatch_json_applies_action_and_returns_effects_json() {
    let mut store = Store::new(State::default(), Box::new(TestCanon::new()));
    let out = store.dispatch_json(r#"{"type":"next_chapter"}"#).unwrap();
    let effects: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        effects[0],
        serde_json::json!({"type": "load_chapter", "version": "greek-bible", "book": "Genesis", "chapter": 2, "verse": null})
    );
    assert_eq!(store.state().passage.chapter, 2);
}

#[test]
fn dispatch_json_rejects_malformed_action() {
    let mut store = Store::new(State::default(), Box::new(TestCanon::new()));
    assert!(store.dispatch_json(r#"{"type":"nope"}"#).is_err());
}
