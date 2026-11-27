#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use metanoia_runtime::{AudioSink, Emitter, Paths, Runtime};
use metanoia_state::{Action, Job, Passage, Settings, SettingsPatch, TtsStatus, Verse};

const IDLE: Duration = Duration::from_secs(20);

fn content_dir(root: &std::path::Path) -> PathBuf {
    let dir = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    dir
}

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Paths,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        content_dir: content_dir(dir.path()),
        content_db: None,
        user_db: dir.path().join("user.db"),
        settings_json: dir.path().join("settings.json"),
    };
    Fixture { _dir: dir, paths }
}

fn navigate(version: &str, book: &str, chapter: u16) -> Action {
    Action::Navigate {
        passage: Passage::new(version, book, chapter, None),
    }
}

#[test]
fn navigate_john_3_loads_chapter_with_verse_16() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "John", 3));
    assert!(rt.run_until_idle(IDLE));

    let state = rt.state();
    assert_eq!(state.passage, Passage::new("eng-web", "John", 3, None));
    let Job::Ready(verses) = &state.chapter else {
        panic!("chapter not ready: {:?}", state.chapter);
    };
    let v16 = verses.iter().find(|v| v.number == 16).expect("verse 16");
    assert!(v16.text.contains("For God so loved"), "{}", v16.text);
}

#[test]
fn next_chapter_from_john_21_goes_to_acts_1() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "John", 21));
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::NextChapter);
    assert!(rt.run_until_idle(IDLE));

    assert_eq!(rt.state().passage, Passage::new("eng-web", "Acts", 1, None));
    assert!(matches!(rt.state().chapter, Job::Ready(ref v) if !v.is_empty()));
}

#[test]
fn prev_chapter_from_genesis_1_stays_put() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(Action::PrevChapter);
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(
        rt.state().passage,
        Passage::new("greek-bible", "Genesis", 1, None)
    );
}

#[test]
fn search_living_water_yields_hits() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "John", 3));
    rt.dispatch(Action::SetSearchQuery {
        query: "living water".into(),
    });
    rt.dispatch(Action::SubmitSearch);
    assert!(rt.run_until_idle(IDLE));

    let Job::Ready(hits) = &rt.state().search else {
        panic!("search not ready: {:?}", rt.state().search);
    };
    assert!(!hits.is_empty());
    assert!(hits
        .iter()
        .all(|h| h.text.to_lowercase().contains("living water")));
}

#[test]
fn settings_change_persists_and_reloads() {
    let f = fixture();
    {
        let mut rt = Runtime::new(f.paths.clone()).unwrap();
        rt.dispatch(Action::UpdateSettings {
            patch: SettingsPatch {
                selected_voice: Some("voice_x".into()),
                english_font_size: Some(30),
                speech_speed: Some(1.5),
                ..SettingsPatch::default()
            },
        });
        assert!(rt.run_until_idle(IDLE));
        assert_eq!(rt.state().settings.english_font_size, 30);
    }
    assert!(f.paths.settings_json.exists());

    let rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(rt.state().settings.selected_voice, "voice_x");
    assert_eq!(rt.state().settings.english_font_size, 30);
    assert!((rt.state().settings.speech_speed - 1.5).abs() < f32::EPSILON);
    assert_eq!(rt.state().tts.voice, "voice_x");
}

#[test]
fn missing_settings_file_gives_defaults() {
    let f = fixture();
    let rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(rt.state().settings, Settings::default());
    assert!(!f.paths.settings_json.exists());
}

#[test]
fn waker_is_called_when_results_are_ready() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    rt.set_waker(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    rt.dispatch(navigate("eng-web", "John", 3));
    assert!(rt.run_until_idle(IDLE));
    assert!(wakes.load(Ordering::SeqCst) >= 1);
}

#[test]
fn failed_load_for_unknown_book_is_failed() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "NoSuchBook", 1));
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().chapter, Job::Failed(_)));
}

#[test]
fn rapid_navigate_a_then_b_keeps_only_b() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "Genesis", 1));
    rt.dispatch(navigate("eng-web", "Psalms", 22));
    assert!(rt.run_until_idle(IDLE));

    assert_eq!(
        rt.state().passage,
        Passage::new("eng-web", "Psalms", 22, None)
    );
    let Job::Ready(verses) = &rt.state().chapter else {
        panic!("chapter not ready: {:?}", rt.state().chapter);
    };
    assert!(verses.iter().any(|v| v.text.contains("shepherd")));
    assert!(verses.iter().all(|v| v.number <= 6));
}

#[test]
fn dispatch_json_and_snapshot_round_trip() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch_json(r#"{"type":"navigate","passage":{"version":"eng-web","book":"John","chapter":3,"verse":null}}"#)
        .unwrap();
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.dispatch_json("{not json").is_err());

    let snap: serde_json::Value = serde_json::from_str(&rt.snapshot_json()).unwrap();
    assert_eq!(snap["passage"]["book"], "John");
    assert_eq!(snap["chapter"]["ready"][0]["number"], 1);
}

#[test]
fn poll_reports_state_change_once_results_arrive() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    rt.set_waker(move || {
        tx.send(()).ok();
    });
    assert!(!rt.poll());
    rt.dispatch(navigate("eng-web", "John", 3));
    // Navigation also loads annotations. An empty annotation load leaves state
    // unchanged, so wait for the first poll that reports a change.
    let mut changed = false;
    while !changed {
        rx.recv_timeout(IDLE).expect("waker fired");
        changed = rt.poll();
    }
    assert!(rt.run_until_idle(IDLE));
    assert!(!rt.poll());
    assert!(matches!(rt.state().chapter, Job::Ready(_)));
}

#[derive(Default)]
struct Recorder {
    calls: Mutex<Vec<String>>,
}

impl Recorder {
    fn log(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl AudioSink for Recorder {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("synth:{}:{}", voice, verses.len()));
        for v in &verses {
            emit(Action::TtsVerseStarted { number: v.number });
        }
        emit(Action::TtsFinished);
    }
    fn stop(&self) {
        self.calls.lock().unwrap().push("stop".into());
    }
    fn pause(&self) {
        self.calls.lock().unwrap().push("pause".into());
    }
    fn resume(&self) {
        self.calls.lock().unwrap().push("resume".into());
    }
}

#[test]
fn tts_effects_reach_the_audio_sink() {
    let f = fixture();
    let sink = Arc::new(Recorder::default());
    let mut rt = Runtime::with_audio(f.paths.clone(), sink.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "John", 3));
    assert!(rt.run_until_idle(IDLE));

    rt.dispatch(Action::TtsPlay);
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(rt.state().tts.status, TtsStatus::Idle);
    let log = sink.log();
    assert_eq!(log.len(), 1);
    assert!(log[0].starts_with("synth:qwen_tts_2b:"), "{log:?}");

    // Navigating away mid-playback reduces to StopAudio, which must reach the sink.
    rt.dispatch(Action::TtsPlay);
    rt.dispatch(navigate("eng-web", "John", 4));
    assert!(rt.run_until_idle(IDLE));
    assert!(sink.log().contains(&"stop".to_string()));
}

#[test]
fn default_sink_reports_verse_starts_then_finish() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(navigate("eng-web", "John", 3));
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::TtsPlay);
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(rt.state().tts.status, TtsStatus::Idle);
    assert_eq!(rt.state().tts.current_verse, None);
}

#[test]
fn parallel_witness_lacking_the_book_is_empty_not_failed() {
    let fx = fixture();
    let mut rt = Runtime::new(fx.paths.clone()).unwrap();
    rt.dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            parallel: Some(true),
            parallel_witness: Some("grc-rp2018".into()),
            primary_witness: Some("eng-web".into()),
            ..SettingsPatch::default()
        },
    });
    // The Robinson-Pierpont fixture has no Genesis.
    rt.dispatch(navigate("eng-web", "Genesis", 1));
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().chapter, Job::Ready(_)));
    match &rt.state().parallel {
        Job::Ready(verses) => assert!(verses.is_empty(), "{verses:?}"),
        other => panic!("parallel should be an empty Ready, got {other:?}"),
    }
}

#[test]
fn primary_witness_lacking_the_book_is_empty_not_failed() {
    let fx = fixture();
    let mut rt = Runtime::new(fx.paths.clone()).unwrap();
    // The Robinson-Pierpont fixture has NT only (no Genesis).
    rt.dispatch(navigate("grc-rp2018", "Genesis", 1));
    assert!(rt.run_until_idle(IDLE));
    match &rt.state().chapter {
        Job::Ready(verses) => assert!(verses.is_empty(), "{verses:?}"),
        other => panic!("chapter should be an empty Ready, got {other:?}"),
    }
}
