//! Reducer logic for the optional network and background features: the LLM study panel,
//! the update check, the daily reminder and the automatic backup. No IO here: each step
//! returns `Effect`s that the runtime (and the adapters injected into it) carry out.

use crate::action::Effect;
use crate::model::{Job, LlmKind, State, UpdateNotice};
use crate::settings::Settings;

pub(crate) const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// System prompts for the study panel. Plain English; the reply is shown as-is.
const SUMMARY_SYSTEM: &str = "You are a careful Bible study assistant. Summarise the passage in plain English in at most eight sentences. Do not invent details that are not in the text.";
const VERSE_SYSTEM: &str = "You are a careful Bible study assistant. Explain the verse: its context, key terms and how it connects to the rest of Scripture. Keep it under 200 words.";
const WORD_SYSTEM: &str = "You are a careful Bible study assistant. Explain the original-language word: its lemma, range of meaning and how the verse uses it. Keep it under 150 words.";

/// Starts an LLM request for the study panel. Off (no effect) when no endpoint is set.
pub(crate) fn run_llm(state: &mut State, kind: LlmKind) -> Vec<Effect> {
    state.llm.kind = Some(kind);
    let endpoint = state.settings.llm_endpoint.trim().to_string();
    if endpoint.is_empty() {
        state.llm.job = Job::Failed("Set an LLM endpoint in Settings first.".to_string());
        return vec![];
    }
    let prompt = match build_prompt(state, kind) {
        Ok(prompt) => prompt,
        Err(message) => {
            state.llm.job = Job::Failed(message.to_string());
            return vec![];
        }
    };
    state.llm.request_id += 1;
    state.llm.job = Job::Loading;
    vec![Effect::LlmChat {
        id: state.llm.request_id,
        endpoint,
        model: state.settings.llm_model.trim().to_string(),
        system: prompt.0.to_string(),
        user: prompt.1,
    }]
}

/// Keeps only the reply to the latest request.
pub(crate) fn llm_finished(state: &mut State, id: u64, result: Result<String, String>) {
    if id != state.llm.request_id {
        return;
    }
    state.llm.job = match result {
        Ok(text) => Job::Ready(text),
        Err(error) => Job::Failed(error),
    };
}

fn build_prompt(state: &State, kind: LlmKind) -> Result<(&'static str, String), &'static str> {
    let passage = &state.passage;
    let place = format!("{} {}", passage.book, passage.chapter);
    let verse_text = |number: u16| -> Option<String> {
        match &state.chapter {
            Job::Ready(verses) => verses
                .iter()
                .find(|v| v.number == number)
                .map(|v| v.text.clone()),
            _ => None,
        }
    };
    match kind {
        LlmKind::ChapterSummary => {
            let Job::Ready(verses) = &state.chapter else {
                return Err("The chapter is still loading.");
            };
            let body: Vec<String> = verses
                .iter()
                .map(|v| format!("{} {}", v.number, v.text))
                .collect();
            Ok((SUMMARY_SYSTEM, format!("{place}\n{}", body.join("\n"))))
        }
        LlmKind::VerseStudy => {
            let number = state
                .selection
                .iter()
                .next()
                .copied()
                .ok_or("Select a verse first.")?;
            let text = verse_text(number).ok_or("The chapter is still loading.")?;
            Ok((VERSE_SYSTEM, format!("{place}:{number}\n{text}")))
        }
        LlmKind::WordStudy => {
            let Job::Ready(data) = &state.study else {
                return Err("Select a verse first.");
            };
            let index = data.selected_word.ok_or("Select a word first.")?;
            let word = data.words.get(index).ok_or("Select a word first.")?;
            let verse = verse_text(data.verse).unwrap_or_default();
            Ok((
                WORD_SYSTEM,
                format!(
                    "{place}:{}\nVerse: {verse}\nWord: {} (Strong's {}, lemma {}, morphology {}), translated \"{}\"",
                    data.verse,
                    word.original_text,
                    word.strongs,
                    word.lemma,
                    word.morph,
                    word.translation
                ),
            ))
        }
    }
}

/// Aggressive auto-update cadence shared by desktop and Android: check at most every 5 minutes.
const UPDATE_CHECK_INTERVAL_MS: i64 = 5 * 60 * 1000;

/// Starts an update check at most once per [`UPDATE_CHECK_INTERVAL_MS`]. `current` is the running app version.
pub(crate) fn check_for_update(state: &State, now_ms: i64, current: String) -> Vec<Effect> {
    let last = state.settings.last_update_check_millis;
    if last != 0 && now_ms.saturating_sub(last) < UPDATE_CHECK_INTERVAL_MS {
        return vec![];
    }
    vec![Effect::CheckUpdate {
        current,
        nightly: state.settings.nightly_updates_enabled,
    }]
}

/// Records the check time and shows a notice for a release the user has not dismissed.
pub(crate) fn update_checked(
    state: &mut State,
    result: Result<Option<UpdateNotice>, String>,
    at_ms: i64,
) -> Vec<Effect> {
    state.settings.last_update_check_millis = at_ms;
    state.update_notice = match result {
        Ok(Some(notice)) if notice.tag != state.settings.dismissed_update_sha => Some(notice),
        _ => None,
    };
    vec![Effect::PersistSettings(state.settings.clone())]
}

pub(crate) fn dismiss_update(state: &mut State) -> Vec<Effect> {
    if let Some(notice) = state.update_notice.take() {
        state.settings.dismissed_update_sha = notice.tag;
        return vec![Effect::PersistSettings(state.settings.clone())];
    }
    vec![]
}

/// Fires the daily reminder once per local day, at or after its time.
pub(crate) fn reminder_check(state: &mut State, local_minute: u16, local_day: i64) -> Vec<Effect> {
    let s: &Settings = &state.settings;
    if !s.daily_reminder_enabled || local_minute < s.daily_reminder_minutes {
        return vec![];
    }
    if state.reminder_day == Some(local_day) {
        return vec![];
    }
    state.reminder_day = Some(local_day);
    vec![Effect::Notify {
        title: "Metanoia".to_string(),
        body: "Time for today's reading.".to_string(),
    }]
}

/// Starts a backup when one is due: a folder is set, the interval is on, and none is running.
pub(crate) fn backup_due(state: &mut State, now_ms: i64) -> Vec<Effect> {
    let s = &state.settings;
    if state.backup_busy || s.backup_dir.trim().is_empty() || s.backup_interval_days == 0 {
        return vec![];
    }
    let interval = i64::from(s.backup_interval_days) * DAY_MS;
    if now_ms.saturating_sub(s.last_backup_millis) < interval {
        return vec![];
    }
    start_backup(state, now_ms)
}

/// Manual "back up now". Needs a folder; reports through `backup_error`.
pub(crate) fn backup_now(state: &mut State, now_ms: i64) -> Vec<Effect> {
    if state.settings.backup_dir.trim().is_empty() {
        state.backup_error = Some("Choose a backup folder first.".to_string());
        return vec![];
    }
    start_backup(state, now_ms)
}

fn start_backup(state: &mut State, now_ms: i64) -> Vec<Effect> {
    state.backup_busy = true;
    state.backup_error = None;
    vec![Effect::BackupUserDb {
        dir: state.settings.backup_dir.trim().to_string(),
        at_ms: now_ms,
    }]
}

pub(crate) fn backup_finished(
    state: &mut State,
    result: Result<(), String>,
    at_ms: i64,
) -> Vec<Effect> {
    state.backup_busy = false;
    match result {
        Ok(()) => {
            state.backup_error = None;
            state.settings.last_backup_millis = at_ms;
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Err(error) => {
            state.backup_error = Some(error);
            vec![]
        }
    }
}
