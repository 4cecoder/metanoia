#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Drives the real `DesktopApp` through egui_kittest, using the tracked `data/bible.db`.

use std::path::PathBuf;
use std::time::Duration;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Passage};

fn content_db() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../data/bible.db"
    ))
}

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
    let content = content_db();
    let paths = Paths {
        content_db: content.clone(),
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content).expect("catalog loads");
    DesktopApp::new(runtime, catalog, &egui::Context::default())
}

/// Alternates runtime completion with UI frames until the chapter is ready.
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

#[test]
fn next_chapter_button_opens_john_3_and_verse_16_is_labelled() {
    let data_dir = tempfile::tempdir().unwrap();
    let app = build_app(data_dir.path());
    let mut harness = Harness::new_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    );

    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("NKJV", "John", 2, None),
    });
    settle(&mut harness, "John", 2);

    harness.get_by_label("Next chapter").click();
    harness.run_steps(1);
    settle(&mut harness, "John", 3);

    let verse = harness.get_by_label("Verse 16");
    let value = verse.value().unwrap_or_default();
    assert!(
        value.contains("For God so loved"),
        "verse 16 text was {value:?}"
    );
}
