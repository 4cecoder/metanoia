#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest verification of the Whisper verifier in the clone wizard (fake ASR, no model):
//! - Auto-transcribe fills the transcript and shows the green verdict
//! - A transcript that ends early shows the red verdict, the trim hint, and gates Save behind
//!   "Save anyway"
//! - A near match shows amber and saves normally
//! - With no model on disk the check is explicit (button), never an automatic download
//! - "Check voices" verifies every registered clone and reports per voice

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use metanoia_asr::WordTimestamp;
use metanoia_desktop::asr_verify::{StaticProvider, DEBOUNCE};
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::tts::{DesktopAudioSink, VoiceCatalog, WorkerConfig};
use metanoia_desktop::voice_capture::LoadedClip;
use metanoia_desktop::voice_wizard::Step;
use metanoia_desktop::DesktopApp;
use metanoia_media::trim_and_write_wav;
use metanoia_runtime::{Paths, Runtime};

const SPOKEN: &str =
    "Look around and see what bugs you in your room. Do I like this room? No, it bugs me.";

fn words(text: &str) -> Vec<WordTimestamp> {
    text.split_whitespace()
        .enumerate()
        .map(|(i, w)| WordTimestamp {
            word: w.into(),
            start_s: 0.4 + i as f64 * 0.3,
            end_s: 0.65 + i as f64 * 0.3,
            prob: 0.9,
        })
        .collect()
}

fn build_app(data_dir: &Path) -> DesktopApp {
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
    let mut app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let voices = VoiceCatalog::load(None, data_dir.join("voices.json"), data_dir);
    let sink = Arc::new(DesktopAudioSink::new(WorkerConfig::default()));
    app.attach_voice(voices, sink);
    app.set_voice_data_dir(data_dir);
    app
}

fn harness(data_dir: &Path) -> Harness<'static, DesktopApp> {
    let app = build_app(data_dir);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 900.0))
        .build_ui_state(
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

fn wait_for(h: &mut Harness<'_, DesktopApp>, mut done: impl FnMut(&mut DesktopApp) -> bool) {
    for _ in 0..300 {
        std::thread::sleep(Duration::from_millis(15));
        h.run_steps(1);
        if done(h.state_mut()) {
            return;
        }
    }
    panic!("timed out");
}

fn is_disabled(h: &Harness<'_, DesktopApp>, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label)
        .accesskit_node()
        .is_disabled()
}

/// Opens the wizard on step 3 with a 12 s clip and the fake ASR hearing `heard`.
fn on_transcript_step(h: &mut Harness<'_, DesktopApp>, heard: &str, model_ready: bool) {
    h.get_by_role_and_label(Role::Button, "Clone a voice")
        .click();
    h.run_steps(2);
    let cap = h.state_mut().voice_capture_mut();
    cap.asr.set_provider(Arc::new(StaticProvider {
        words: words(heard),
        ready: model_ready,
    }));
    cap.set_loaded_clip(LoadedClip::from_samples(
        vec![0.1_f32; 24_000 * 12],
        "t".into(),
        None,
    ));
    let cap = h.state_mut().voice_capture_mut();
    cap.wizard.step = Step::Transcript;
    h.run_steps(2);
}

fn has_label(h: &Harness<'_, DesktopApp>, role: Role, label: &str) -> bool {
    h.query_by_role_and_label(role, label).is_some()
}

#[test]
fn auto_transcribe_fills_the_transcript_and_matches() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    on_transcript_step(&mut h, SPOKEN, true);

    assert!(!is_disabled(&h, Role::Button, "Auto-transcribe"));
    h.get_by_role_and_label(Role::Button, "Auto-transcribe")
        .click();
    wait_for(&mut h, |a| !a.voice_capture().transcript.is_empty());
    h.run_steps(3);
    assert_eq!(h.state().voice_capture().transcript, SPOKEN);
    wait_for(&mut h, |a| a.voice_capture().verification().is_some());
    h.run_steps(2);
    assert!(has_label(&h, Role::Label, "Transcript matches the audio"));
}

#[test]
fn transcript_that_ends_early_is_red_with_trim_hint_and_needs_save_anyway() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    let heard =
        format!("{SPOKEN} Why? It's dusty there and the carpet's dirty and that corner's ugly");
    on_transcript_step(&mut h, &heard, true);
    h.state_mut().voice_capture_mut().transcript = SPOKEN.into();
    // Debounce, then the automatic check runs.
    std::thread::sleep(DEBOUNCE + Duration::from_millis(50));
    wait_for(&mut h, |a| a.voice_capture().verification().is_some());
    h.run_steps(3);

    assert!(has_label(
        &h,
        Role::Label,
        "Audio and transcript don't match"
    ));
    let hint = h
        .state()
        .voice_capture()
        .verification()
        .unwrap()
        .hints
        .first()
        .unwrap()
        .message(0.0);
    assert!(
        hint.contains("keeps talking after your transcript ends - trim it at"),
        "{hint}"
    );
    assert!(has_label(&h, Role::Button, "Use what Whisper heard"));

    // Step 4: Save is explicit.
    h.get_by_role_and_label(Role::Button, "Next").click();
    h.run_steps(3);
    assert_eq!(h.state().voice_capture().wizard.step, Step::Save);
    h.state_mut().voice_capture_mut().voice_name = "Jordan Test".into();
    h.run_steps(2);
    h.get_by_role_and_label(Role::CheckBox, "I have permission to clone this voice")
        .click();
    h.run_steps(2);
    assert!(!has_label(&h, Role::Button, "Save voice"));
    assert!(!is_disabled(&h, Role::Button, "Save anyway"));
    h.get_by_role_and_label(Role::Button, "Save anyway").click();
    h.run_steps(3);
    assert!(h.state().voices().find("jordan test").is_some());
}

#[test]
fn use_what_whisper_heard_replaces_the_transcript_and_turns_green() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    on_transcript_step(&mut h, SPOKEN, true);
    h.state_mut().voice_capture_mut().transcript = "completely different words here".into();
    std::thread::sleep(DEBOUNCE + Duration::from_millis(50));
    wait_for(&mut h, |a| a.voice_capture().verification().is_some());
    h.run_steps(3);
    assert!(has_label(
        &h,
        Role::Label,
        "Audio and transcript don't match"
    ));
    h.get_by_role_and_label(Role::Button, "Use what Whisper heard")
        .click();
    h.run_steps(4);
    assert!(has_label(&h, Role::Label, "Transcript matches the audio"));
}

#[test]
fn near_match_is_amber_and_saves_without_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    let said = "one two three four five six seven eight nine ten";
    on_transcript_step(
        &mut h,
        "one two three for five six seven eight nine tin",
        true,
    );
    h.state_mut().voice_capture_mut().transcript = said.into();
    std::thread::sleep(DEBOUNCE + Duration::from_millis(50));
    wait_for(&mut h, |a| a.voice_capture().verification().is_some());
    h.run_steps(3);
    assert!(has_label(
        &h,
        Role::Label,
        "Transcript is close to the audio"
    ));
    h.get_by_role_and_label(Role::Button, "Next").click();
    h.run_steps(3);
    assert!(has_label(&h, Role::Button, "Save voice"));
    assert!(!has_label(&h, Role::Button, "Save anyway"));
}

#[test]
fn missing_model_asks_before_downloading() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    on_transcript_step(&mut h, SPOKEN, false);
    h.state_mut().voice_capture_mut().transcript = SPOKEN.into();
    std::thread::sleep(DEBOUNCE + Duration::from_millis(50));
    h.run_steps(4);
    // Nothing ran on its own; the explicit button is offered.
    assert!(!h.state().voice_capture().asr.is_busy());
    assert!(h.state().voice_capture().verification().is_none());
    h.get_by_role_and_label(Role::Button, "Check transcript")
        .click();
    wait_for(&mut h, |a| a.voice_capture().verification().is_some());
    h.run_steps(3);
    assert!(has_label(&h, Role::Label, "Transcript matches the audio"));
}

#[test]
fn check_voices_reports_each_registered_clone() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    // Two registered clones: one whose transcript matches, one that stops early.
    let wav = dir.path().join("clip.wav");
    trim_and_write_wav(&vec![0.0_f32; 24_000 * 12], 0.0, 12.0, &wav).unwrap();
    {
        let voices = h.state_mut().voices_mut();
        voices
            .register_clone("good", wav.clone(), Some(SPOKEN.to_string()))
            .unwrap();
        voices
            .register_clone(
                "short",
                wav.clone(),
                Some("Look around and see what bugs you".to_string()),
            )
            .unwrap();
        voices.register_clone("blank", wav.clone(), None).unwrap();
    }
    h.state_mut()
        .voice_capture_mut()
        .asr
        .set_provider(Arc::new(StaticProvider {
            words: words(SPOKEN),
            ready: true,
        }));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Tab, "Narrators").click();
    h.run_steps(2);
    assert!(!is_disabled(&h, Role::Button, "Check voices"));
    h.get_by_role_and_label(Role::Button, "Check voices")
        .click();
    wait_for(&mut h, |a| {
        a.voice_capture().voice_check.results.len() == 3
            && !a.voice_capture().voice_check.is_running()
    });
    h.run_steps(3);
    let lines: Vec<String> = h
        .state()
        .voice_capture()
        .voice_check
        .results
        .iter()
        .map(|r| r.summary())
        .collect();
    assert!(
        lines.iter().any(|l| l.starts_with("Good: Match")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.starts_with("Short: Mismatch")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("no transcript stored")),
        "{lines:?}"
    );
    // Rendered in the tab and registered for control.
    assert!(h
        .query_by_role_and_label(Role::ListItem, "Good: Match (WER 0%)")
        .is_some());
}
