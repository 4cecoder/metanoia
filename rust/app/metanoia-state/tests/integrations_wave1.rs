#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn apply(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

fn verses() -> Vec<Verse> {
    vec![
        Verse {
            number: 1,
            text: "In the beginning".into(),
        },
        Verse {
            number: 2,
            text: "And the earth was without form".into(),
        },
    ]
}

fn with_endpoint(endpoint: &str) -> State {
    let mut s = State::default();
    s.settings.llm_endpoint = endpoint.into();
    s.settings.llm_model = "qwen2.5:3b".into();
    s
}

// ---- LLM ----

#[test]
fn llm_off_when_endpoint_unset_and_no_request_is_made() {
    let mut s = with_endpoint("");
    s.chapter = Job::Ready(verses());
    let effects = apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::ChapterSummary,
        },
    );
    assert!(effects.is_empty());
    assert!(matches!(s.llm.job, Job::Failed(ref m) if m.contains("endpoint")));
}

#[test]
fn llm_chapter_summary_sends_chapter_text() {
    let mut s = with_endpoint("http://127.0.0.1:11434/v1");
    s.chapter = Job::Ready(verses());
    let effects = apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::ChapterSummary,
        },
    );
    assert_eq!(s.llm.job, Job::Loading);
    match effects.as_slice() {
        [Effect::LlmChat {
            id,
            endpoint,
            model,
            user,
            ..
        }] => {
            assert_eq!(*id, s.llm.request_id);
            assert_eq!(endpoint, "http://127.0.0.1:11434/v1");
            assert_eq!(model, "qwen2.5:3b");
            assert!(user.contains("In the beginning"));
            assert!(user.contains("Genesis 1"));
        }
        other => panic!("unexpected effects: {other:?}"),
    }
}

#[test]
fn llm_verse_study_needs_a_selected_verse() {
    let mut s = with_endpoint("http://h/v1");
    s.chapter = Job::Ready(verses());
    let effects = apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::VerseStudy,
        },
    );
    assert!(effects.is_empty());
    assert!(matches!(s.llm.job, Job::Failed(_)));

    apply(&mut s, Action::SelectVerse { number: 2 });
    let effects = apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::VerseStudy,
        },
    );
    assert!(
        matches!(effects.as_slice(), [Effect::LlmChat { user, .. }] if user.contains("without form"))
    );
}

#[test]
fn llm_finished_only_applies_to_the_latest_request() {
    let mut s = with_endpoint("http://h/v1");
    s.chapter = Job::Ready(verses());
    apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::ChapterSummary,
        },
    );
    let first = s.llm.request_id;
    apply(
        &mut s,
        Action::RunLlm {
            kind: LlmKind::ChapterSummary,
        },
    );
    let second = s.llm.request_id;
    assert_ne!(first, second);

    apply(
        &mut s,
        Action::LlmFinished {
            id: first,
            result: Ok("stale".into()),
        },
    );
    assert_eq!(s.llm.job, Job::Loading);

    apply(
        &mut s,
        Action::LlmFinished {
            id: second,
            result: Ok("A summary".into()),
        },
    );
    assert_eq!(s.llm.job, Job::Ready("A summary".to_string()));

    apply(
        &mut s,
        Action::LlmFinished {
            id: second,
            result: Err("HTTP 503".into()),
        },
    );
    assert_eq!(s.llm.job, Job::Failed("HTTP 503".to_string()));
}

// ---- update check ----

#[test]
fn update_check_runs_once_per_day() {
    let mut s = State::default();
    let now = 10 * DAY_MS;
    let effects = apply(
        &mut s,
        Action::CheckForUpdate {
            now_ms: now,
            current: "0.1.0".into(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::CheckUpdate { current, nightly: false }] if current == "0.1.0"
    ));

    apply(
        &mut s,
        Action::UpdateChecked {
            result: Ok(None),
            at_ms: now,
        },
    );
    assert_eq!(s.settings.last_update_check_millis, now);

    let effects = apply(
        &mut s,
        Action::CheckForUpdate {
            now_ms: now + 1000,
            current: "0.1.0".into(),
        },
    );
    assert!(effects.is_empty());

    // Aggressive auto-update cadence: after 5 minutes a fresh check runs.
    let effects = apply(
        &mut s,
        Action::CheckForUpdate {
            now_ms: now + 5 * 60 * 1000,
            current: "0.1.0".into(),
        },
    );
    assert!(matches!(effects.as_slice(), [Effect::CheckUpdate { .. }]));
}

#[test]
fn update_check_asks_for_nightly_when_opted_in() {
    let mut s = State::default();
    s.settings.nightly_updates_enabled = true;
    let effects = apply(
        &mut s,
        Action::CheckForUpdate {
            now_ms: DAY_MS,
            current: "0.1.0".into(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::CheckUpdate { nightly: true, .. }]
    ));
}

#[test]
fn newer_release_shows_a_notice_until_dismissed() {
    let mut s = State::default();
    let notice = UpdateNotice {
        tag: "v0.2.0".into(),
        url: "https://example.invalid/r".into(),
    };
    apply(
        &mut s,
        Action::UpdateChecked {
            result: Ok(Some(notice.clone())),
            at_ms: 5,
        },
    );
    assert_eq!(s.update_notice, Some(notice));

    let effects = apply(&mut s, Action::DismissUpdate);
    assert_eq!(s.update_notice, None);
    assert_eq!(s.settings.dismissed_update_sha, "v0.2.0");
    assert!(matches!(effects.as_slice(), [Effect::PersistSettings(_)]));

    // The same release does not come back on the next check...
    apply(
        &mut s,
        Action::UpdateChecked {
            result: Ok(Some(UpdateNotice {
                tag: "v0.2.0".into(),
                url: "u".into(),
            })),
            at_ms: 6,
        },
    );
    assert_eq!(s.update_notice, None);

    // ...but the next release does.
    apply(
        &mut s,
        Action::UpdateChecked {
            result: Ok(Some(UpdateNotice {
                tag: "v0.3.0".into(),
                url: "u".into(),
            })),
            at_ms: 7,
        },
    );
    assert_eq!(s.update_notice.map(|n| n.tag), Some("v0.3.0".to_string()));
}

#[test]
fn failed_update_check_is_silent() {
    let mut s = State::default();
    apply(
        &mut s,
        Action::UpdateChecked {
            result: Err("offline".into()),
            at_ms: 9,
        },
    );
    assert_eq!(s.update_notice, None);
}

// ---- daily reminder ----

#[test]
fn reminder_fires_once_per_day_after_its_time() {
    let mut s = State::default();
    s.settings.daily_reminder_enabled = true;
    s.settings.daily_reminder_minutes = 7 * 60;

    let early = apply(
        &mut s,
        Action::ReminderCheck {
            local_minute: 6 * 60 + 59,
            local_day: 100,
        },
    );
    assert!(early.is_empty());

    let due = apply(
        &mut s,
        Action::ReminderCheck {
            local_minute: 7 * 60 + 1,
            local_day: 100,
        },
    );
    assert!(matches!(due.as_slice(), [Effect::Notify { .. }]));

    let again = apply(
        &mut s,
        Action::ReminderCheck {
            local_minute: 9 * 60,
            local_day: 100,
        },
    );
    assert!(again.is_empty());

    let next_day = apply(
        &mut s,
        Action::ReminderCheck {
            local_minute: 7 * 60,
            local_day: 101,
        },
    );
    assert!(matches!(next_day.as_slice(), [Effect::Notify { .. }]));
}

#[test]
fn reminder_off_means_no_notification() {
    let mut s = State::default();
    let effects = apply(
        &mut s,
        Action::ReminderCheck {
            local_minute: 23 * 60,
            local_day: 1,
        },
    );
    assert!(effects.is_empty());
}

// ---- automatic backup ----

#[test]
fn backup_runs_on_schedule_into_the_chosen_folder() {
    let mut s = State::default();
    s.settings.backup_dir = "/backups".into();
    s.settings.backup_interval_days = 2;
    s.settings.last_backup_millis = 0;

    let before_due = apply(&mut s, Action::Tick { now_ms: DAY_MS });
    assert!(!before_due
        .iter()
        .any(|e| matches!(e, Effect::BackupUserDb { .. })));

    let due = apply(&mut s, Action::Tick { now_ms: 2 * DAY_MS });
    assert!(due.iter().any(|e| matches!(
        e,
        Effect::BackupUserDb { dir, at_ms } if dir == "/backups" && *at_ms == 2 * DAY_MS
    )));
    assert!(s.backup_busy);

    // No second copy while one is running.
    let during = apply(&mut s, Action::Tick { now_ms: 3 * DAY_MS });
    assert!(!during
        .iter()
        .any(|e| matches!(e, Effect::BackupUserDb { .. })));

    let done = apply(
        &mut s,
        Action::BackupFinished {
            result: Ok(()),
            at_ms: 2 * DAY_MS,
        },
    );
    assert!(!s.backup_busy);
    assert_eq!(s.settings.last_backup_millis, 2 * DAY_MS);
    assert!(matches!(done.as_slice(), [Effect::PersistSettings(_)]));
}

#[test]
fn backup_is_off_without_a_folder_or_interval() {
    let mut s = State::default();
    s.settings.backup_interval_days = 1;
    let effects = apply(
        &mut s,
        Action::Tick {
            now_ms: 10 * DAY_MS,
        },
    );
    assert!(!effects
        .iter()
        .any(|e| matches!(e, Effect::BackupUserDb { .. })));

    s.settings.backup_dir = "/x".into();
    s.settings.backup_interval_days = 0;
    let effects = apply(
        &mut s,
        Action::Tick {
            now_ms: 10 * DAY_MS,
        },
    );
    assert!(!effects
        .iter()
        .any(|e| matches!(e, Effect::BackupUserDb { .. })));
}

#[test]
fn backup_now_records_failure_for_the_settings_screen() {
    let mut s = State::default();
    s.settings.backup_dir = "/backups".into();
    let effects = apply(&mut s, Action::BackupNow { now_ms: 42 });
    assert!(matches!(effects.as_slice(), [Effect::BackupUserDb { .. }]));
    apply(
        &mut s,
        Action::BackupFinished {
            result: Err("disk full".into()),
            at_ms: 42,
        },
    );
    assert_eq!(s.backup_error.as_deref(), Some("disk full"));
    assert_eq!(s.settings.last_backup_millis, 0);
}
