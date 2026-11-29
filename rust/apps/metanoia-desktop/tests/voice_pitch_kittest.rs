#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest for narration pitch and auto-scroll: the Voice tab's pitch setting must reach the
//! real audio sink (headless), and the auto-scroll checkbox must persist to settings.

use std::sync::Arc;

use egui::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::tts::{DesktopAudioSink, VoiceCatalog, WorkerConfig};
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Passage, SettingsPatch, Tab};

fn content_dir(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

#[test]
fn pitch_reaches_the_audio_sink_and_auto_scroll_checkbox_persists() {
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
    let sink = Arc::new(DesktopAudioSink::new(WorkerConfig {
        headless_audio: true,
        ..WorkerConfig::default()
    }));
    let voices = VoiceCatalog::load(None, data.path().join("voices.json"), data.path());
    app.attach_voice(voices, sink.clone());

    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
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
    h.get_by_role_and_label(Role::Tab, "Voice").click();
    h.run_steps(2);
    assert_eq!(h.state().state().active_tab, Tab::Voice);

    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            speech_pitch: Some(1.5),
            ..SettingsPatch::default()
        },
    });
    h.run_steps(2);
    assert!(
        (sink.pitch() - 1.5).abs() < 1e-6,
        "sink pitch {}",
        sink.pitch()
    );

    assert!(h.state().state().settings.auto_scroll_during_tts);
    h.get_by_role_and_label(Role::CheckBox, "Auto-scroll during narration")
        .click();
    h.run_steps(2);
    assert!(!h.state().state().settings.auto_scroll_during_tts);

    assert!(!h.state().state().settings.speak_definitions_on_tap);
    h.get_by_role_and_label(Role::CheckBox, "Speak definitions on tap")
        .click();
    h.run_steps(2);
    assert!(h.state().state().settings.speak_definitions_on_tap);
}
