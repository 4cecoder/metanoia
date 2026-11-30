#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

fn link(book: &str, chapter: u16, verse: Option<u16>) -> Option<LinkRef> {
    Some(LinkRef {
        book: book.to_string(),
        chapter,
        verse,
    })
}

#[test]
fn custom_scheme_with_verse() {
    assert_eq!(
        parse_link("metanoia://bible/John/3/16"),
        link("John", 3, Some(16))
    );
}

#[test]
fn web_link_without_verse_and_with_trailing_slash_and_query() {
    assert_eq!(
        parse_link("https://metanoia.bytecats.codes/bible/Genesis/1/?ref=share#top"),
        link("Genesis", 1, None)
    );
}

#[test]
fn numbered_and_spaced_books_are_decoded() {
    assert_eq!(
        parse_link("metanoia://bible/1Corinthians/13/4"),
        link("1Corinthians", 13, Some(4))
    );
    assert_eq!(
        parse_link("metanoia://bible/Song%20of%20Solomon/2"),
        link("Song of Solomon", 2, None)
    );
}

#[test]
fn anything_else_is_rejected() {
    for bad in [
        "",
        "https://example.com/bible/John/3/16",
        "metanoia://bible/John",
        "metanoia://bible/John/0",
        "metanoia://bible/John/three",
        "metanoia://bible/John/3/16/2",
        "metanoia://bible/%ZZ/1",
    ] {
        assert_eq!(parse_link(bad), None, "{bad}");
    }
}

#[test]
fn open_link_asks_the_runtime_to_resolve_the_book() {
    let mut state = State::default();
    let effects = reduce(
        &mut state,
        Action::OpenLink {
            uri: "metanoia://bible/John/3/16".into(),
        },
        &TestCanon::new(),
    );
    assert_eq!(
        effects,
        vec![Effect::ResolveLink {
            book: "John".into(),
            chapter: 3,
            verse: Some(16)
        }]
    );
    assert_eq!(state.user_error, None);
}

#[test]
fn a_bad_link_is_reported_not_ignored() {
    let mut state = State::default();
    let effects = reduce(
        &mut state,
        Action::OpenLink {
            uri: "metanoia://bible/John".into(),
        },
        &TestCanon::new(),
    );
    assert!(effects.is_empty());
    assert!(state
        .user_error
        .as_deref()
        .unwrap()
        .contains("metanoia://bible/John"));
}

#[test]
fn a_resolved_link_opens_the_verse_in_the_current_witness() {
    let mut state = State {
        passage: p("Genesis", 1, None),
        ..Default::default()
    };
    let version = state.passage.version.clone();
    let effects = reduce(
        &mut state,
        Action::LinkResolved {
            book: "jn".into(),
            work: Some("John".into()),
            chapter: 3,
            verse: Some(16),
        },
        &TestCanon::new(),
    );
    assert_eq!(state.passage.book, "John");
    assert_eq!(state.passage.chapter, 3);
    assert_eq!(state.passage.version, version);
    assert!(state.selection.contains(&16));
    assert!(effects.iter().any(|e| matches!(e, Effect::LoadChapter(_))));
}

#[test]
fn an_unknown_book_is_reported() {
    let mut state = State::default();
    let effects = reduce(
        &mut state,
        Action::LinkResolved {
            book: "Hezekiah".into(),
            work: None,
            chapter: 1,
            verse: None,
        },
        &TestCanon::new(),
    );
    assert!(effects.is_empty());
    assert!(state.user_error.as_deref().unwrap().contains("Hezekiah"));
}
