#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Kittest for the Voice tab's narration controls: play from verse, speak one verse,
//! re-render a verse, test voice, and Voice Lab synthesis. A recording sink stands in
//! for the TTS worker and captures each synthesis request.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{AudioSink, Emitter, Paths, Runtime};
use metanoia_state::{Action, Job, Passage, Tab, Verse};

type Recorded = Arc<Mutex<Vec<(Vec<Verse>, String)>>>;

/// Records every synthesis request and reports the first verse as started.
struct RecordingSink {
    calls: Recorded,
}

impl AudioSink for RecordingSink {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        if let Some(first) = verses.first() {
            emit(Action::TtsVerseStarted {
                number: first.number,
            });
        }
        self.calls.lock().unwrap().push((verses, voice));
    }
}

fn content_dir(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

fn build_harness(data: &std::path::Path, calls: Recorded) -> Harness<'static, DesktopApp> {
    let content = content_dir(data);
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data.join("user.db"),
        settings_json: data.join("settings.json"),
    };
    let runtime = Runtime::with_audio(paths, Arc::new(RecordingSink { calls })).unwrap();
    let catalog = Catalog::load(&content, "orthodox").unwrap();
    let app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        )
}

fn wait_for_calls(h: &mut Harness<'_, DesktopApp>, calls: &Recorded, count: usize) {
    for _ in 0..200 {
        h.state_mut().wait_idle(Duration::from_millis(25));
        h.run_steps(1);
        if calls.lock().unwrap().len() >= count {
            return;
        }
    }
    panic!("expected {count} synthesis request(s)");
}

fn open_voice_tab_on_john_3(h: &mut Harness<'_, DesktopApp>) {
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    for _ in 0..200 {
        h.state_mut().wait_idle(Duration::from_millis(100));
        h.run_steps(1);
        if matches!(h.state().state().chapter, Job::Ready(_)) {
            break;
        }
    }
    h.get_by_role_and_label(Role::Tab, "Voice").click();
    h.run_steps(2);
    assert_eq!(h.state().state().active_tab, Tab::Voice);
}

#[test]
fn speak_verse_and_play_from_verse_use_the_selected_verse() {
    let data = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::default();
    let mut h = build_harness(data.path(), calls.clone());
    open_voice_tab_on_john_3(&mut h);

    // Nothing selected: the verse actions are disabled.
    assert!(h
        .get_by_role_and_label(Role::Button, "Speak verse")
        .accesskit_node()
        .is_disabled());
    assert!(h
        .get_by_role_and_label(Role::Button, "Play from verse")
        .accesskit_node()
        .is_disabled());

    h.state_mut().dispatch(Action::SelectVerse { number: 2 });
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Speak verse").click();
    wait_for_calls(&mut h, &calls, 1);
    {
        let recorded = calls.lock().unwrap();
        let (verses, voice) = &recorded[0];
        assert_eq!(verses.len(), 1, "speak verse must synthesize one verse");
        assert_eq!(verses[0].number, 2);
        assert!(!voice.is_empty());
    }

    h.state_mut().dispatch(Action::TtsStop);
    h.state_mut().dispatch(Action::ClearSelection);
    h.state_mut().dispatch(Action::SelectVerse { number: 3 });
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Play from verse")
        .click();
    wait_for_calls(&mut h, &calls, 2);
    let recorded = calls.lock().unwrap();
    let numbers: Vec<u16> = recorded[1].0.iter().map(|v| v.number).collect();
    assert_eq!(numbers.first(), Some(&3));
    assert!(
        numbers.len() > 1,
        "play from verse continues to the chapter end"
    );
}

#[test]
fn rerender_test_voice_and_voice_lab_synthesize() {
    let data = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::default();
    let mut h = build_harness(data.path(), calls.clone());
    open_voice_tab_on_john_3(&mut h);

    // Re-render needs a selected verse.
    h.state_mut().dispatch(Action::SelectVerse { number: 1 });
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Re-render verse")
        .click();
    wait_for_calls(&mut h, &calls, 1);
    assert_eq!(calls.lock().unwrap()[0].0[0].number, 1);

    h.state_mut().dispatch(Action::TtsStop);
    h.run_steps(1);
    h.get_by_role_and_label(Role::Button, "Test voice").click();
    wait_for_calls(&mut h, &calls, 2);
    assert!(!calls.lock().unwrap()[1].0[0].text.trim().is_empty());

    h.state_mut().dispatch(Action::TtsStop);
    h.run_steps(1);
    h.get_by_role_and_label(Role::TextInput, "Voice Lab text")
        .click();
    h.run_steps(1);
    h.get_by_role_and_label(Role::TextInput, "Voice Lab text")
        .type_text("In the beginning was the Word.");
    h.run_steps(1);
    h.get_by_role_and_label(Role::Button, "Synthesize").click();
    wait_for_calls(&mut h, &calls, 3);
    assert_eq!(
        calls.lock().unwrap()[2].0[0].text,
        "In the beginning was the Word."
    );
}

#[test]
fn reader_right_click_plays_one_verse_or_from_here() {
    let data = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::default();
    let mut h = build_harness(data.path(), calls.clone());
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    for _ in 0..200 {
        h.state_mut().wait_idle(Duration::from_millis(25));
        h.run_steps(1);
        if matches!(h.state().state().chapter, Job::Ready(_)) {
            break;
        }
    }

    // Founder ask (2026-11-29): the verse menu should play a single verse.
    h.get_by_label("Verse 2").click_secondary();
    h.run();
    h.get_by_label("Play this verse").click();
    wait_for_calls(&mut h, &calls, 1);
    let numbers: Vec<u16> = calls.lock().unwrap()[0]
        .0
        .iter()
        .map(|v| v.number)
        .collect();
    assert_eq!(numbers, vec![2]);

    h.get_by_label("Verse 3").click_secondary();
    h.run();
    h.get_by_label("Play from here").click();
    wait_for_calls(&mut h, &calls, 2);
    let numbers: Vec<u16> = calls.lock().unwrap()[1]
        .0
        .iter()
        .map(|v| v.number)
        .collect();
    assert_eq!(numbers.first(), Some(&3));
    assert!(
        numbers.len() > 1,
        "plays on to the end of the chapter: {numbers:?}"
    );
}
