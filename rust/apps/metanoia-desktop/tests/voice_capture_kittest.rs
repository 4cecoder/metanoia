#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest verification of the Voice capture & clone workflow:
//! - File import loads waveform clip editor
//! - The "Clone a voice" wizard walks Source, Trim, Transcript, Save, then the success screen
//! - Next / Save are gated on audio, selection length, name and consent
//! - Saving writes a 24 kHz WAV, registers the clone, and export writes a WAV

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::tts::{DesktopAudioSink, VoiceCatalog, WorkerConfig};
use metanoia_desktop::voice_capture::LoadedClip;
use metanoia_desktop::voice_wizard::Step;
use metanoia_desktop::DesktopApp;
use metanoia_media::{trim_and_write_wav, TARGET_SAMPLE_RATE};
use metanoia_runtime::{Paths, Runtime};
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

fn wait_for(h: &mut Harness<'_, DesktopApp>, mut done: impl FnMut(&DesktopApp) -> bool) {
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(15));
        h.run_steps(1);
        if done(h.state()) {
            return;
        }
    }
    panic!("timed out waiting for background job");
}

fn is_disabled(h: &Harness<'_, DesktopApp>, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label)
        .accesskit_node()
        .is_disabled()
}

fn wizard_harness(data_dir: &Path, size: egui::Vec2) -> Harness<'static, DesktopApp> {
    let app = build_voice_app(data_dir);
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    );
    h.get_by_role_and_label(Role::Tab, "Voice").click();
    h.run_steps(2);
    h
}

#[test]
fn clone_wizard_walks_all_four_steps_and_saves_a_voice() {
    let fixture_dir = tempfile::tempdir().unwrap();
    let fixture_wav = fixture_dir.path().join("sermon_sample.wav");
    write_speech_fixture_wav(&fixture_wav);

    for size in [egui::vec2(1280.0, 800.0), egui::vec2(900.0, 600.0)] {
        let data_dir = tempfile::tempdir().unwrap();
        let export_dir = data_dir.path().join("exports");
        let mut h = wizard_harness(data_dir.path(), size);
        h.state_mut().voice_capture_mut().export_dir = Some(export_dir.clone());

        // The old long form is gone; one button opens the wizard.
        assert!(h
            .query_by_role_and_label(Role::Button, "Save clone")
            .is_none());
        h.get_by_role_and_label(Role::Button, "Clone a voice")
            .click();
        h.run_steps(2);
        assert!(
            h.state().voice_capture().wizard.open,
            "wizard did not open at {size:?}"
        );

        // Step 1: three big choices, Next locked until there is audio.
        for label in ["Paste a link", "Choose an audio file", "Record from mic"] {
            assert!(
                h.query_by_role_and_label(Role::Button, label).is_some(),
                "{label}"
            );
        }
        assert!(is_disabled(&h, Role::Button, "Next"));
        assert!(is_disabled(&h, Role::Button, "Back"));
        // The link card is open by default, with Paste and Start near.
        assert!(h.query_by_role_and_label(Role::Button, "Paste").is_some());
        assert!(h
            .query_by_role_and_label(Role::TextInput, "Start near")
            .is_some());

        // Choose a file, load it: the wizard jumps straight to the trimmer.
        h.get_by_role_and_label(Role::Button, "Choose an audio file")
            .click();
        h.run_steps(2);
        assert!(is_disabled(&h, Role::Button, "Load file"));
        h.state_mut().voice_capture_mut().file_path_input = fixture_wav.display().to_string();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Load file").click();
        wait_for(&mut h, |a| a.voice_capture().loaded_clip.is_some());
        h.run_steps(3);
        assert_eq!(h.state().voice_capture().wizard.step, Step::Trim);

        // Step 2: handles, fields, nudges, suggest, play controls.
        for (role, label) in [
            (Role::Slider, "Start handle"),
            (Role::Slider, "End handle"),
            (Role::TextInput, "Start time"),
            (Role::TextInput, "End time"),
            (Role::Button, "Play selection"),
            (Role::Button, "Suggest"),
            (Role::Button, "Start -0.1 s"),
            (Role::Button, "End +0.1 s"),
        ] {
            assert!(h.query_by_role_and_label(role, label).is_some(), "{label}");
        }
        {
            let c = h.state_mut().voice_capture_mut();
            let clip = c.loaded_clip.as_mut().unwrap();
            clip.trim_start = 0.0;
            clip.trim_end = clip.duration_secs;
        }
        h.run_steps(1);
        h.get_by_role_and_label(Role::Button, "Suggest").click();
        h.run_steps(2);
        let (s0, e0) = {
            let c = h.state().voice_capture().loaded_clip.as_ref().unwrap();
            assert!((8.0..=20.0).contains(&c.trimmed_duration()));
            (c.trim_start, c.trim_end)
        };
        h.get_by_role_and_label(Role::Button, "Start +0.1 s")
            .click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "End -0.1 s").click();
        h.run_steps(2);
        {
            let c = h.state().voice_capture().loaded_clip.as_ref().unwrap();
            assert!(
                (c.trim_start - (s0 + 0.1)).abs() < 1e-3,
                "{} vs {s0}",
                c.trim_start
            );
            assert!((c.trim_end - (e0 - 0.1)).abs() < 1e-3);
        }
        // Play must never crash, with or without an audio device; then stop.
        h.get_by_role_and_label(Role::Button, "Play selection")
            .click();
        h.run_steps(3);
        h.state_mut().voice_capture_mut().stop_playback();
        h.run_steps(2);

        // A selection under 1 s blocks Next.
        {
            let clip = h
                .state_mut()
                .voice_capture_mut()
                .loaded_clip
                .as_mut()
                .unwrap();
            clip.trim_start = 8.0;
            clip.trim_end = 8.5;
        }
        h.run_steps(2);
        assert!(is_disabled(&h, Role::Button, "Next"));
        h.get_by_role_and_label(Role::Button, "Suggest").click();
        h.run_steps(2);
        assert!(!is_disabled(&h, Role::Button, "Next"));
        h.get_by_role_and_label(Role::Button, "Next").click();
        h.run_steps(2);

        // Step 3: transcript.
        assert_eq!(h.state().voice_capture().wizard.step, Step::Transcript);
        assert!(h
            .query_by_role_and_label(Role::MultilineTextInput, "Transcript")
            .is_some());
        h.state_mut().voice_capture_mut().transcript = "Lord have mercy.".into();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Next").click();
        h.run_steps(2);

        // Step 4: needs name + consent.
        assert_eq!(h.state().voice_capture().wizard.step, Step::Save);
        h.state_mut().voice_capture_mut().voice_name = "Elder Joseph".into();
        h.run_steps(2);
        assert!(is_disabled(&h, Role::Button, "Save voice"));
        h.get_by_role_and_label(Role::CheckBox, "I have permission to clone this voice")
            .click();
        h.run_steps(2);
        assert!(!is_disabled(&h, Role::Button, "Save voice"));
        h.get_by_role_and_label(Role::Button, "Save voice").click();
        h.run_steps(3);

        let entry = h
            .state()
            .voices()
            .find("elder joseph")
            .expect("clone registered")
            .clone();
        assert!(entry.reference_audio.as_ref().unwrap().is_file());
        assert_eq!(entry.reference_text.as_deref(), Some("Lord have mercy."));

        // Success screen: export, test, use.
        h.get_by_role_and_label(Role::Button, "Export clip (WAV)")
            .click();
        h.run_steps(3);
        assert!(
            export_dir.join("elder_joseph.wav").is_file(),
            "exported wav missing: {:?}",
            h.state().voice_capture().wizard.export_note
        );
        h.get_by_role_and_label(Role::Button, "Test voice").click();
        h.run_steps(3);
        assert_eq!(h.state().state().settings.selected_voice, "elder joseph");
        h.get_by_role_and_label(Role::Button, "Use this voice")
            .click();
        h.run_steps(3);
        assert!(!h.state().voice_capture().wizard.open);
        assert!(h
            .query_by_role_and_label(Role::Button, "Clone a voice")
            .is_some());
    }
}

#[test]
fn clone_wizard_back_keeps_audio_and_close_works() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = wizard_harness(data_dir.path(), egui::vec2(1280.0, 800.0));
    h.get_by_role_and_label(Role::Button, "Clone a voice")
        .click();
    h.run_steps(2);
    // Fetch is gated on a link.
    assert!(is_disabled(&h, Role::Button, "Fetch audio"));

    let samples = vec![0.1_f32; 24_000 * 12];
    h.state_mut()
        .voice_capture_mut()
        .set_loaded_clip(LoadedClip::from_samples(samples, "t".into(), None));
    h.run_steps(3);
    assert_eq!(h.state().voice_capture().wizard.step, Step::Trim);
    h.get_by_role_and_label(Role::Button, "Back").click();
    h.run_steps(2);
    assert_eq!(h.state().voice_capture().wizard.step, Step::Source);
    // Audio is kept, so Next works again.
    assert!(!is_disabled(&h, Role::Button, "Next"));
    h.get_by_role_and_label(Role::Button, "Close wizard")
        .click();
    h.run_steps(2);
    assert!(!h.state().voice_capture().wizard.open);
}
