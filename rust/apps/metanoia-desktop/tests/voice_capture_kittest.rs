#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest verification of the Voice capture & clone workflow:
//! - File import loads waveform clip editor
//! - Consent checkbox gates the "Save clone" button
//! - "Suggest clip" trims to the speech span
//! - Saving a clone writes a 24 kHz WAV and adds it to the narrator/clone library

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::tts::{DesktopAudioSink, VoiceCatalog, WorkerConfig};
use metanoia_desktop::DesktopApp;
use metanoia_media::{trim_and_write_wav, TARGET_SAMPLE_RATE};
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::Tab;
use std::sync::Arc;

fn content_dir(root: &Path) -> PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

fn build_voice_app(data_dir: &Path) -> DesktopApp {
    let content = content_dir(data_dir);
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    let mut app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let voices = VoiceCatalog::load(None, data_dir.join("voices.json"), data_dir);
    let sink = Arc::new(DesktopAudioSink::new(WorkerConfig::default()));
    app.attach_voice(voices, sink);
    app.set_voice_data_dir(data_dir);
    app
}

fn write_speech_fixture_wav(path: &Path) {
    // 6s silence + 12s speech tone + 6s silence = 24s at 24 kHz.
    let sr = TARGET_SAMPLE_RATE as f32;
    let mut samples = vec![0.0_f32; (6.0 * sr).round() as usize];
    let speech_n = (12.0 * sr).round() as usize;
    for i in 0..speech_n {
        let t = i as f32 / sr;
        samples.push((t * 260.0 * std::f32::consts::TAU).sin() * 0.35);
    }
    samples.extend(std::iter::repeat_n(0.0_f32, (6.0 * sr).round() as usize));
    trim_and_write_wav(&samples, 0.0, 24.0, path).expect("write fixture wav");
}

#[test]
fn voice_capture_import_suggest_consent_and_save_clone() {
    let data_dir = tempfile::tempdir().unwrap();
    let fixture_wav = data_dir.path().join("sermon_sample.wav");
    write_speech_fixture_wav(&fixture_wav);

    let app = build_voice_app(data_dir.path());
    let mut h = Harness::builder()
        // Tall enough that the whole Voice tab (capture, clip editor, logs) is on screen.
        .with_size(egui::vec2(1280.0, 2400.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );

    // Switch to Voice tab.
    h.get_by_role_and_label(Role::Tab, "Voice").click();
    h.run_steps(2);
    assert_eq!(h.state().state().active_tab, Tab::Voice);

    // Before loading a clip and checking consent, "Save clone" is disabled.
    assert!(
        h.get_by_role_and_label(Role::Button, "Save clone")
            .accesskit_node()
            .is_disabled(),
        "Save clone should be disabled before clip + consent"
    );

    // Populate file path and click Import (runs MediaService::import_bytes off-thread).
    h.state_mut().voice_capture_mut().file_path_input = fixture_wav.display().to_string();
    h.run_steps(1);
    h.get_by_role_and_label(Role::Button, "Import").click();

    // Wait for background import to complete.
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(15));
        h.run_steps(1);
        if h.state().voice_capture().loaded_clip.is_some() {
            break;
        }
    }
    assert!(
        h.state().voice_capture().loaded_clip.is_some(),
        "expected imported clip to load"
    );

    // Manually widen trim to full clip, then click "Suggest clip" to verify it narrows to speech.
    {
        let clip = h
            .state_mut()
            .voice_capture_mut()
            .loaded_clip
            .as_mut()
            .unwrap();
        clip.trim_start = 0.0;
        clip.trim_end = clip.duration_secs;
    }
    h.run_steps(1);
    h.get_by_role_and_label(Role::Button, "Suggest clip")
        .click();
    h.run_steps(1);

    {
        let clip = h.state().voice_capture().loaded_clip.as_ref().unwrap();
        let dur = clip.trimmed_duration();
        assert!(
            (10.0..=20.0).contains(&dur),
            "suggested clip duration {dur}s outside [10, 20]"
        );
        assert!(
            clip.trim_start >= 4.5 && clip.trim_end <= 19.5,
            "expected suggested span inside speech region, got {}..{}",
            clip.trim_start,
            clip.trim_end
        );
    }

    // Set voice name + transcript; Save clone must STILL be disabled until consent is checked.
    {
        let cap = h.state_mut().voice_capture_mut();
        cap.voice_name = "Elder Joseph".into();
        cap.transcript = "Lord have mercy.".into();
    }
    h.run_steps(1);
    assert!(
        h.get_by_role_and_label(Role::Button, "Save clone")
            .accesskit_node()
            .is_disabled(),
        "Save clone must remain disabled without consent checkbox"
    );

    // Check consent checkbox -> Save clone becomes enabled.
    h.get_by_role_and_label(Role::CheckBox, "I have permission to clone this voice")
        .click();
    h.run_steps(1);
    assert!(
        !h.get_by_role_and_label(Role::Button, "Save clone")
            .accesskit_node()
            .is_disabled(),
        "Save clone should be enabled after consent is checked"
    );

    // Click Save clone -> persists trimmed 24 kHz WAV and adds clone to VoiceCatalog.
    h.get_by_role_and_label(Role::Button, "Save clone").click();
    h.run_steps(2);

    let feedback = h.state().voice_capture().feedback.clone();
    let saved = h
        .state()
        .voices()
        .find("elder joseph")
        .unwrap_or_else(|| panic!("clone registered in VoiceCatalog (feedback={feedback:?})"));
    let wav_path = saved.reference_audio.as_ref().expect("clone has wav path");
    assert!(wav_path.is_file(), "trimmed WAV file must exist on disk");
    assert_eq!(saved.reference_text.as_deref(), Some("Lord have mercy."));
    let saved_label = saved.label.clone();
    assert_eq!(
        h.state().state().settings.selected_voice,
        "elder joseph",
        "newly saved clone should become active voice"
    );

    // Clone appears as a selectable button in the Voice Clones section.
    assert!(
        h.query_by_role_and_label(Role::Button, &saved_label)
            .is_some(),
        "saved clone button '{saved_label}' should appear in the Voice tab"
    );
}
