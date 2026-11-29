#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Quick jump, Books popover, keyboard navigation and verse selection, driven through the real
//! `DesktopApp` over the fixture shards.

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Passage};

const WITNESS: &str = "eng-web";

fn build_app(data_dir: &Path) -> DesktopApp {
    let content: PathBuf = data_dir.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    DesktopApp::new(runtime, catalog, &egui::Context::default())
}

fn harness(data_dir: &Path) -> Harness<'static, DesktopApp> {
    Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            build_app(data_dir),
        )
}

/// Runs frames and runtime work until `book` `chapter` is ready.
fn settle(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(100));
        harness.run_steps(1);
        let state = harness.state().state();
        if state.passage.book == book
            && state.passage.chapter == chapter
            && matches!(state.chapter, Job::Ready(_))
        {
            return;
        }
    }
    panic!("chapter {book} {chapter} did not load");
}

/// Runs frames until the passage (not necessarily its text) is `book` `chapter`. Some
/// fixture chapters have no text, so their loads never finish.
fn await_passage(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    for _ in 0..200 {
        harness.run_steps(1);
        let passage = &harness.state().state().passage;
        if passage.book == book && passage.chapter == chapter {
            return;
        }
        harness.state_mut().wait_idle(Duration::from_millis(20));
    }
    panic!("passage {book} {chapter} was not reached");
}

fn navigate(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new(WITNESS, book, chapter, None),
    });
    settle(harness, book, chapter);
}

/// Types into the "Go to" box and presses Enter, then lets the chapter load.
fn go_to(harness: &mut Harness<'_, DesktopApp>, text: &str) {
    harness.get_by_label("Go to").click();
    harness.run_steps(1);
    harness.get_by_label("Go to").type_text(text);
    harness.run_steps(1);
    harness.key_press(Key::Enter);
    harness.run_steps(1);
}

#[test]
fn go_to_box_navigates_to_a_typed_reference() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    go_to(&mut h, "Ps 22");
    settle(&mut h, "Psalms", 22);
    assert_eq!(h.state().state().passage.book, "Psalms");
}

#[test]
fn go_to_box_selects_the_verse_in_a_verse_reference() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    go_to(&mut h, "Ps 22:3");
    settle(&mut h, "Psalms", 22);
    let selection: Vec<u16> = h.state().state().selection.iter().copied().collect();
    assert_eq!(selection, vec![3]);
}

#[test]
fn go_to_box_accepts_greek_and_orthodox_names() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    go_to(&mut h, "Ἰω 3");
    settle(&mut h, "John", 3);
    assert_eq!(h.state().state().passage.book, "John");
}

#[test]
fn go_to_box_shows_book_suggestions_while_typing() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_label("Go to").click();
    h.run_steps(1);
    h.get_by_label("Go to").type_text("Psal");
    h.run_steps(2);
    h.get_by_label("Go to Psalms");
}

#[test]
fn books_popover_opens_a_book_then_a_chapter() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_label("Books").click();
    h.run_steps(2);
    h.get_by_label_contains("Psalms,").click();
    h.run_steps(2);
    h.get_by_label("Chapter 22").click();
    settle(&mut h, "Psalms", 22);
    assert_eq!(h.state().state().passage.book, "Psalms");
    // The popover closes after a chapter is chosen, so its chapter grid is gone.
    h.run_steps(1);
    assert!(h.query_by_label("Chapter 22").is_none());
}

#[test]
fn right_arrow_crosses_the_book_boundary_in_orthodox_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = build_app(dir.path());
    let order = app.catalog().book_names();
    let john_pos = order.iter().position(|b| b == "John").unwrap();
    let next = order[john_pos + 1].clone();
    let last = app.catalog().chapter_count("John").unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    navigate(&mut h, "John", last);
    h.key_press(Key::ArrowRight);
    h.run_steps(1);
    await_passage(&mut h, &next, 1);
}

#[test]
fn command_down_moves_to_the_next_book() {
    let dir = tempfile::tempdir().unwrap();
    let app = build_app(dir.path());
    let order = app.catalog().book_names();
    let psalms_pos = order.iter().position(|b| b == "Psalms").unwrap();
    let next = order[psalms_pos + 1].clone();
    let mut h = Harness::builder().build_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    );
    navigate(&mut h, "Psalms", 22);
    h.key_press_modifiers(Modifiers::COMMAND, Key::ArrowDown);
    h.run_steps(1);
    await_passage(&mut h, &next, 1);
}

#[test]
fn j_and_k_move_the_verse_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    let selected = |h: &Harness<'_, DesktopApp>| -> Vec<u16> {
        h.state().state().selection.iter().copied().collect()
    };
    h.key_press(Key::J);
    h.run_steps(1);
    assert_eq!(selected(&h), vec![1]);
    h.key_press(Key::J);
    h.run_steps(1);
    assert_eq!(selected(&h), vec![2]);
    h.key_press(Key::K);
    h.run_steps(1);
    assert_eq!(selected(&h), vec![1]);
}

#[test]
fn home_and_end_select_the_first_and_last_verse() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    let verses = match &h.state().state().chapter {
        Job::Ready(v) => v.clone(),
        other => panic!("chapter not ready: {other:?}"),
    };
    let first = verses.first().unwrap().number;
    let last = verses.last().unwrap().number;
    h.key_press(Key::End);
    h.run_steps(1);
    assert_eq!(
        h.state()
            .state()
            .selection
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![last]
    );
    h.key_press(Key::Home);
    h.run_steps(1);
    assert_eq!(
        h.state()
            .state()
            .selection
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        vec![first]
    );
}

#[test]
fn slash_focuses_the_go_to_box() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.key_press(Key::Slash);
    h.run_steps(2);
    let focused = h
        .state()
        .ui_nodes()
        .iter()
        .any(|n| n.label == "Go to" && n.focused);
    assert!(focused, "'/' focuses the Go to box");
}
