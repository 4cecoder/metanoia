#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The runtime carries out the LLM, update, backup and reminder effects through injected
//! services. The fake here stands in for the adapters; nothing touches the network.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use metanoia_runtime::{Integrations, Paths, Runtime};
use metanoia_state::{Action, Job, LlmKind, Passage, SettingsPatch, UpdateNotice};

const IDLE: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Fake {
    llm_calls: Mutex<Vec<(String, String, String, String)>>,
    release: Mutex<Option<UpdateNotice>>,
}

impl Integrations for Fake {
    fn llm_chat(
        &self,
        endpoint: &str,
        model: &str,
        system: &str,
        user: &str,
    ) -> Result<String, String> {
        self.llm_calls.lock().unwrap().push((
            endpoint.to_string(),
            model.to_string(),
            system.to_string(),
            user.to_string(),
        ));
        Ok("The Word was with God.".to_string())
    }

    fn check_update(&self, _current: &str, _nightly: bool) -> Result<Option<UpdateNotice>, String> {
        Ok(self.release.lock().unwrap().clone())
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: Paths,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let content = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content,
        content_db: None,
        user_db: root.join("user.db"),
        settings_json: root.join("settings.json"),
    };
    Fixture {
        _dir: dir,
        root,
        paths,
    }
}

fn john3(rt: &mut Runtime) {
    rt.dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    assert!(rt.run_until_idle(IDLE));
}

fn patch(rt: &mut Runtime, patch: SettingsPatch) {
    rt.dispatch(Action::UpdateSettings { patch });
    assert!(rt.run_until_idle(IDLE));
}

#[test]
fn llm_study_sends_the_chapter_and_shows_the_reply() {
    let f = fixture();
    let fake = Arc::new(Fake::default());
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.set_integrations(fake.clone());
    john3(&mut rt);
    patch(
        &mut rt,
        SettingsPatch {
            llm_endpoint: Some("http://127.0.0.1:11434/v1".into()),
            llm_model: Some("qwen2.5:3b".into()),
            ..Default::default()
        },
    );

    rt.dispatch(Action::RunLlm {
        kind: LlmKind::ChapterSummary,
    });
    assert!(rt.run_until_idle(IDLE));

    assert_eq!(
        rt.state().llm.job,
        Job::Ready("The Word was with God.".into())
    );
    let calls = fake.llm_calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "http://127.0.0.1:11434/v1");
    assert_eq!(calls[0].1, "qwen2.5:3b");
    assert!(calls[0].3.contains("For God so loved"));
}

#[test]
fn llm_without_endpoint_never_reaches_the_integration() {
    let f = fixture();
    let fake = Arc::new(Fake::default());
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.set_integrations(fake.clone());
    john3(&mut rt);
    rt.dispatch(Action::RunLlm {
        kind: LlmKind::ChapterSummary,
    });
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().llm.job, Job::Failed(_)));
    assert!(fake.llm_calls.lock().unwrap().is_empty());
}

#[test]
fn update_check_reports_a_release_and_persists_the_check_time() {
    let f = fixture();
    let fake = Arc::new(Fake::default());
    *fake.release.lock().unwrap() = Some(UpdateNotice {
        tag: "v9.9.9".into(),
        url: "https://github.com/4cecoder/metanoia/releases/tag/v9.9.9".into(),
    });
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.set_integrations(fake);
    rt.dispatch(Action::CheckForUpdate {
        now_ms: 1_000,
        current: "0.1.0".into(),
    });
    assert!(rt.run_until_idle(IDLE));

    assert_eq!(
        rt.state().update_notice.as_ref().map(|n| n.tag.as_str()),
        Some("v9.9.9")
    );
    assert!(rt.state().settings.last_update_check_millis > 0);
}

#[test]
fn default_integrations_report_no_update_and_no_crash() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    rt.dispatch(Action::CheckForUpdate {
        now_ms: 1_000,
        current: "0.1.0".into(),
    });
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(rt.state().update_notice, None);
}

#[test]
fn backup_now_writes_a_copy_into_the_chosen_folder() {
    let f = fixture();
    let backups = f.root.join("backups");
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    patch(
        &mut rt,
        SettingsPatch {
            backup_dir: Some(backups.to_string_lossy().into_owned()),
            ..Default::default()
        },
    );
    rt.dispatch(Action::BackupNow { now_ms: 5_000 });
    assert!(rt.run_until_idle(IDLE));

    let target = backups.join("metanoia-user-5000.db");
    assert!(target.exists(), "missing {}", target.display());
    assert_eq!(rt.state().settings.last_backup_millis, 5_000);
    assert!(!rt.state().backup_busy);
    assert_eq!(rt.state().backup_error, None);
}

#[test]
fn backup_into_an_unwritable_place_reports_an_error() {
    let f = fixture();
    let blocker = f.root.join("not-a-folder");
    std::fs::write(&blocker, b"x").unwrap();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    patch(
        &mut rt,
        SettingsPatch {
            backup_dir: Some(blocker.join("sub").to_string_lossy().into_owned()),
            ..Default::default()
        },
    );
    rt.dispatch(Action::BackupNow { now_ms: 7 });
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().backup_error.is_some());
    assert_eq!(rt.state().settings.last_backup_millis, 0);
}

#[test]
fn narrator_choice_survives_a_restart() {
    // Founder ask (2026-11-30): narrator selections should persist across restarts.
    let f = fixture();
    {
        let mut rt = Runtime::new(f.paths.clone()).unwrap();
        patch(
            &mut rt,
            SettingsPatch {
                selected_voice: Some("tommy".into()),
                speech_speed: Some(1.2),
                ..Default::default()
            },
        );
    }
    let rt = Runtime::new(f.paths.clone()).unwrap();
    let state = rt.state();
    assert_eq!(state.settings.selected_voice, "tommy");
    assert_eq!(
        state.tts.voice, "tommy",
        "narration must use the saved voice, not the default"
    );
    assert!((state.settings.speech_speed - 1.2).abs() < 1e-6);
}
