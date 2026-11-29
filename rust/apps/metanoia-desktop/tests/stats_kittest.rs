#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Stats tab driven through the real `DesktopApp`: reset history asks first.

use std::time::Duration;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_db::user::UserDb;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Tab};

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
    let content = data_dir.join("content");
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

/// Event count in the user DB, read through a fresh connection.
fn read_events(data_dir: &std::path::Path) -> i64 {
    let db = UserDb::open(data_dir.join("user.db")).unwrap();
    db.reading_event_count_since(i64::MIN).unwrap()
}

fn wait_stats_ready(harness: &mut Harness<'_, DesktopApp>) {
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if matches!(harness.state().state().stats, Job::Ready(_)) {
            return;
        }
    }
    panic!("stats did not load");
}

#[test]
fn reset_history_asks_first_and_cancel_keeps_data() {
    let data_dir = tempfile::tempdir().unwrap();
    {
        let db = UserDb::open(data_dir.path().join("user.db")).unwrap();
        db.record_chapter_read("John", 3, 1_000).unwrap();
    }
    let app = build_app(data_dir.path());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness
        .state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Stats });
    wait_stats_ready(&mut harness);

    harness.get_by_label("Reset history").click();
    harness.run_steps(2);
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("Cancel").is_none());
    assert_eq!(read_events(data_dir.path()), 1);
}

#[test]
fn reset_history_confirmed_clears_reading_events() {
    let data_dir = tempfile::tempdir().unwrap();
    {
        let db = UserDb::open(data_dir.path().join("user.db")).unwrap();
        db.record_chapter_read("John", 3, 1_000).unwrap();
    }
    let app = build_app(data_dir.path());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness
        .state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Stats });
    wait_stats_ready(&mut harness);

    harness.get_by_label("Reset history").click();
    harness.run_steps(2);
    harness.get_by_label("Reset").click();
    for _ in 0..50 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if read_events(data_dir.path()) == 0 {
            break;
        }
    }
    assert_eq!(read_events(data_dir.path()), 0);
}
