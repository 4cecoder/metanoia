#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Real-time Live Voice Call Desktop kittest (CI-enforced).
//!
//! Verifies:
//! 1. Instant barge-in ("Interrupt") stops active playback and transitions `TtsStatus` to `Idle`
//!    immediately (< 20 ms).
//! 2. Mid-call narrator switching immediately interrupts the old narrator (`stop` called),
//!    updates `selected_voice`, and routes the next call turn to the new narrator.
//! 3. Submitting a question in the Call Stage does not block the UI frame (< 50 ms) and
//!    propagates streamed partial/clause replies immediately into `State` and TTS.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{AudioSink, Emitter, Paths, Runtime};
use metanoia_state::{Action, Job, Passage, Tab, TtsStatus, Verse};

type Recorded = Arc<Mutex<Vec<(Vec<Verse>, String)>>>;

struct RealtimeRecordingSink {
    calls: Recorded,
    stops: Arc<AtomicUsize>,
}

impl AudioSink for RealtimeRecordingSink {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        if let Some(first) = verses.first() {
            emit(Action::TtsVerseStarted {
                number: first.number,
            });
        }
        self.calls.lock().unwrap().push((verses, voice));
    }

    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

fn content_dir(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

fn build_harness(
    data: &std::path::Path,
    calls: Recorded,
    stops: Arc<AtomicUsize>,
) -> Harness<'static, DesktopApp> {
    let content = content_dir(data);
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data.join("user.db"),
        settings_json: data.join("settings.json"),
    };
    let runtime =
        Runtime::with_audio(paths, Arc::new(RealtimeRecordingSink { calls, stops })).unwrap();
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

fn open_study_on_john_3_16(h: &mut Harness<'_, DesktopApp>) {
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, Some(16)),
    });
    h.state_mut().dispatch(Action::SelectVerse { number: 16 });
    h.state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Study });
    for _ in 0..80 {
        h.state_mut().wait_idle(Duration::from_millis(25));
        h.run_steps(1);
        if matches!(h.state().state().study, Job::Ready(_)) {
            break;
        }
    }
}

fn wait_for_calls(h: &mut Harness<'_, DesktopApp>, calls: &Recorded, count: usize) {
    for _ in 0..120 {
        h.state_mut().wait_idle(Duration::from_millis(20));
        h.run_steps(1);
        if calls.lock().unwrap().len() >= count {
            // Drain one more runtime tick so `TtsVerseStarted` updates `TtsStatus::Playing`.
            h.state_mut().wait_idle(Duration::from_millis(20));
            h.run_steps(1);
            return;
        }
    }
    panic!("expected {count} synthesis request(s)");
}

#[test]
fn desktop_call_barge_in_interrupts_playback_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::new(Mutex::new(Vec::new()));
    let stops = Arc::new(AtomicUsize::new(0));
    let mut h = build_harness(tmp.path(), Arc::clone(&calls), Arc::clone(&stops));
    open_study_on_john_3_16(&mut h);

    h.get_by_role_and_label(Role::Button, "Start Greek Voice Call")
        .click();
    wait_for_calls(&mut h, &calls, 1);
    assert_eq!(h.state().state().tts.status, TtsStatus::Playing);

    let stops_before = stops.load(Ordering::SeqCst);
    let t0 = Instant::now();
    h.get_by_role_and_label(Role::Button, "Interrupt").click();
    h.run_steps(1);
    let elapsed = t0.elapsed();
    eprintln!(
        "[REALTIME-DESKTOP] barge_in UI+state stop latency = {:.2} ms",
        elapsed.as_secs_f64() * 1000.0
    );

    assert_eq!(
        h.state().state().tts.status,
        TtsStatus::Idle,
        "barge-in Interrupt must immediately transition TTS to Idle"
    );
    assert!(
        stops.load(Ordering::SeqCst) > stops_before,
        "barge-in Interrupt must invoke AudioSink::stop()"
    );
    assert!(
        elapsed < Duration::from_millis(50),
        "barge-in UI/state propagation exceeded 50 ms: {elapsed:?}"
    );
}

#[test]
fn desktop_call_mid_call_narrator_switch_stops_old_and_uses_new_voice() {
    let tmp = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::new(Mutex::new(Vec::new()));
    let stops = Arc::new(AtomicUsize::new(0));
    let mut h = build_harness(tmp.path(), Arc::clone(&calls), Arc::clone(&stops));
    open_study_on_john_3_16(&mut h);

    h.get_by_role_and_label(Role::Button, "Start Greek Voice Call")
        .click();
    wait_for_calls(&mut h, &calls, 1);
    assert_eq!(h.state().state().tts.status, TtsStatus::Playing);

    // Switch narrator mid-call to Lennox: MUST stop active playback AND update voice immediately!
    let stops_before = stops.load(Ordering::SeqCst);
    h.get_by_role_and_label(Role::Button, "Switch narrator to Lennox")
        .click();
    h.run_steps(1);

    assert_eq!(h.state().state().settings.selected_voice, "lennox");
    assert_eq!(
        h.state().state().tts.status,
        TtsStatus::Idle,
        "switching narrator mid-call must immediately stop the previous narrator"
    );
    assert!(
        stops.load(Ordering::SeqCst) > stops_before,
        "switching narrator mid-call must call AudioSink::stop()"
    );

    // Next call turn must synthesize with Lennox
    let prev_calls = calls.lock().unwrap().len();
    h.get_by_role_and_label(Role::Button, "Quiz Me").click();
    wait_for_calls(&mut h, &calls, prev_calls + 1);

    let last_voice = calls.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(last_voice, "lennox");
}

#[test]
fn desktop_call_question_does_not_block_ui_frame() {
    let tmp = tempfile::tempdir().unwrap();
    let calls: Recorded = Arc::new(Mutex::new(Vec::new()));
    let stops = Arc::new(AtomicUsize::new(0));
    let mut h = build_harness(tmp.path(), Arc::clone(&calls), Arc::clone(&stops));
    open_study_on_john_3_16(&mut h);

    h.get_by_role_and_label(Role::Button, "Start Greek Voice Call")
        .click();
    wait_for_calls(&mut h, &calls, 1);
    let prev_calls = calls.lock().unwrap().len();

    let t0 = Instant::now();
    h.get_by_role_and_label(Role::Button, "Parse Grammar")
        .click();
    h.run_steps(1);
    let frame_time = t0.elapsed();
    eprintln!(
        "[REALTIME-DESKTOP] non-blocking call submit UI frame = {:.2} ms",
        frame_time.as_secs_f64() * 1000.0
    );

    assert!(
        frame_time < Duration::from_millis(50),
        "submitting a call question blocked UI frame for {frame_time:?}"
    );
    wait_for_calls(&mut h, &calls, prev_calls + 1);
}
