#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The app-control target drives the real `DesktopApp`: dispatch, registry, and injected clicks.

use std::path::PathBuf;
use std::time::Duration;

use egui_kittest::Harness;
use metanoia_control::ControlTarget;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::control::DesktopControl;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Passage};
use serde_json::json;

fn content_dir(root: &std::path::Path) -> PathBuf {
    let dir = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    dir
}

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
    let content = content_dir(data_dir);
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

fn harness_for(data_dir: &std::path::Path) -> Harness<'static, DesktopApp> {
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

/// Frames run until the passage is loaded and ready. Injected control input is applied each frame.
fn settle(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    for _ in 0..300 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        pump_input(harness);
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

/// Applies the next queued control input batch, as `raw_input_hook` does in the real window.
fn pump_input(harness: &mut Harness<'_, DesktopApp>) {
    let mut raw = std::mem::take(harness.input_mut());
    harness.state_mut().apply_control_input(&mut raw);
    *harness.input_mut() = raw;
}

fn navigate(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    let ctx = egui::Context::default();
    let action = serde_json::to_value(Action::Navigate {
        passage: Passage::new("eng-web", book, chapter, None),
    })
    .unwrap();
    DesktopControl::new(harness.state_mut(), &ctx)
        .dispatch_json(action)
        .expect("navigate dispatches");
}

#[test]
fn dispatch_navigate_moves_the_passage_in_state() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();
    navigate(&mut harness, "John", 3);
    settle(&mut harness, "John", 3);

    let ctx = egui::Context::default();
    let state = DesktopControl::new(harness.state_mut(), &ctx).state_json();
    assert_eq!(state["passage"]["chapter"], json!(3));
    assert_eq!(state["passage"]["book"], json!("John"));
}

#[test]
fn dispatch_rejects_malformed_actions() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();
    let ctx = egui::Context::default();
    let result = DesktopControl::new(harness.state_mut(), &ctx).dispatch_json(json!({"Nope": 1}));
    assert!(result.is_err());
}

#[test]
fn registry_lists_rail_top_bar_and_verse_widgets() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    navigate(&mut harness, "John", 3);
    settle(&mut harness, "John", 3);
    // Let async loads finish first: run() fails if the app keeps repainting (flaky under load).
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();

    let ctx = egui::Context::default();
    let tree = DesktopControl::new(harness.state_mut(), &ctx).tree();
    let labels: Vec<&str> = tree.iter().filter_map(|n| n.label.as_deref()).collect();
    for expected in ["Next chapter", "Reader", "Settings", "Verse 16"] {
        assert!(
            labels.contains(&expected),
            "missing `{expected}` in {labels:?}"
        );
    }
    let verse = tree
        .iter()
        .find(|n| n.label.as_deref() == Some("Verse 16"))
        .unwrap();
    assert!(verse
        .value
        .as_deref()
        .unwrap_or_default()
        .contains("For God so loved"));
    assert!(tree
        .iter()
        .any(|n| n.label.as_deref() == Some("Highlight verse 16")));
}

#[test]
fn click_next_chapter_through_injected_input_advances_the_chapter() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    navigate(&mut harness, "John", 2);
    settle(&mut harness, "John", 2);
    // Let async loads finish first: run() fails if the app keeps repainting (flaky under load).
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();

    let ctx = egui::Context::default();
    DesktopControl::new(harness.state_mut(), &ctx)
        .click("Next chapter")
        .expect("next chapter is in the registry");
    // Move, press and release each take one frame.
    for _ in 0..3 {
        pump_input(&mut harness);
        harness.run_steps(1);
    }
    settle(&mut harness, "John", 3);
    assert_eq!(harness.state().state().passage.chapter, 3);
}

#[test]
fn click_on_unknown_label_is_an_error() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    // Let async loads finish first: run() fails if the app keeps repainting (flaky under load).
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();
    let ctx = egui::Context::default();
    let err = DesktopControl::new(harness.state_mut(), &ctx)
        .click("No such widget")
        .unwrap_err();
    assert!(err.contains("No such widget"), "{err}");
}
