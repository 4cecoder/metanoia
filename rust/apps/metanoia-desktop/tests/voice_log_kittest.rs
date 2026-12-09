#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest for the Voice tab's log panel: navigation is recorded into telemetry, the panel
//! lists the newest events, and "Clear log" hides them without touching the journal.

use egui::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Passage};
use metanoia_telemetry::{Config, Filter, Telemetry, Versions};

fn content_dir(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

#[test]
fn log_panel_shows_navigation_and_clear_hides_it() {
    let data = tempfile::tempdir().unwrap();
    let content = content_dir(data.path());
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data.path().join("user.db"),
        settings_json: data.path().join("settings.json"),
    };
    let runtime = Runtime::new(paths).unwrap();
    let catalog = Catalog::load(&content, "orthodox").unwrap();
    let mut app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let telemetry = Telemetry::init(Config::new(
        data.path().join("telemetry"),
        Versions::default(),
    ))
    .unwrap();
    app.attach_telemetry(telemetry.clone());

    // Tall enough that the log section, at the bottom of the Voice tab, is on screen.
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 3200.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    h.run_steps(3);

    // The navigation is in the journal-backed ring, and the panel lists it.
    let logged = telemetry.recent(200, &Filter::default());
    assert!(
        logged
            .iter()
            .any(|e| e.name == "nav.passage" && e.fields.get("book").is_some()),
        "navigation not recorded: {logged:?}"
    );

    h.get_by_role_and_label(Role::Tab, "Voice").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Tab, "Models & LAN").click();
    h.run_steps(2);
    h.get_by_label("nav.passage book=John chapter=3  ok");

    h.get_by_role_and_label(Role::Button, "Clear log").click();
    h.run_steps(2);
    assert!(h
        .query_by_label("nav.passage book=John chapter=3  ok")
        .is_none());

    // Clearing hides rows only; the telemetry ring still has the event.
    assert!(telemetry
        .recent(200, &Filter::default())
        .iter()
        .any(|e| e.name == "nav.passage"));
}
