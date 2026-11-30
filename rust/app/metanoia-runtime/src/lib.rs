//! Effect executor. Connects the pure reducer in `metanoia-state` to IO:
//! the content DB (read-only), the user DB, the settings file and an audio sink.
//!
//! `dispatch` reduces an `Action` and runs the returned `Effect`s. Content loads,
//! searches, synthesis and user-data reads run on a small worker pool; their results
//! come back as `Action`s that `poll` feeds into the store. Settings and session files
//! are written by a background writer thread (the fsync must never block a frame), in
//! order; user-data writes are applied synchronously on the calling thread (small
//! transactions, acknowledged before the next action).

mod audio;
mod cache;
mod index;
mod integrations;
mod persist;
mod user_read;
mod worker;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use metanoia_db::corpus::{is_composite, CanonFilter, Corpus, CorpusError};
use metanoia_db::user::{UserDb, UserDbError};
use metanoia_db::DbError;
use metanoia_state::{Action, Effect, Session, Settings, State, Store};
use serde::Serialize;

pub use audio::{AudioSink, Emitter, NoopAudio};
pub use cache::{CacheStats, CAPACITY as CHAPTER_CACHE_CAPACITY};
pub use integrations::{notify_command, Integrations, Offline};

use cache::SharedCache;
use index::ChapterIndex;
use worker::{Channel, Job, Msg, WakeFn, WakerSlot};

/// File locations used by the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Directory of content shards (`core.db`, `witness-<id>.db`, `index.db`, ...).
    pub content_dir: PathBuf,
    /// The legacy single `bible.db`. Only read, once, to import old notes, highlights
    /// and bookmarks (mapped to canonical LXX keys). `None` skips the import.
    pub content_db: Option<PathBuf>,
    pub user_db: PathBuf,
    pub settings_json: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Corpus(#[from] CorpusError),
    #[error(transparent)]
    UserDb(#[from] UserDbError),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("failed to start worker thread: {0}")]
    Spawn(#[source] io::Error),
}

pub struct Runtime {
    store: Store,
    paths: Paths,
    user_db: UserDb,
    jobs: Sender<Job>,
    channel: Channel,
    rx: Receiver<Msg>,
    audio: Arc<dyn AudioSink>,
    in_flight: usize,
    cache: SharedCache,
    writer: persist::Writer,
    last_error: Option<String>,
    clipboard: Option<String>,
    integrations: Arc<dyn Integrations>,
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime")
            .field("paths", &self.paths)
            .field("in_flight", &self.in_flight)
            .field("last_error", &self.last_error)
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// Opens the content DB read-only, the user DB, and loads settings
    /// (defaults when the file is missing), using the no-op audio sink.
    pub fn new(paths: Paths) -> Result<Runtime, RuntimeError> {
        Self::with_audio(paths, Arc::new(NoopAudio))
    }

    /// Like `new`, with a custom TTS backend. When a saved session exists
    /// (`session.json` beside the settings file), its passage, tab and inspector
    /// state are restored and the passage is loaded.
    pub fn with_audio(paths: Paths, audio: Arc<dyn AudioSink>) -> Result<Runtime, RuntimeError> {
        let corpus = Corpus::open(&paths.content_dir)?;
        let mut user_db = UserDb::open(&paths.user_db)?;
        let (settings, settings_error) = load_settings(&paths.settings_json);
        let (session, session_error) = load_session(&session_path(&paths.settings_json));
        let index = ChapterIndex::from_corpus(&corpus, CanonFilter::from_name(&settings.canon))?;
        let mut migration_error = migrate_user_data(&mut user_db, &corpus, &paths);

        let mut state = State::default();
        state.tts.voice = settings.selected_voice.clone();
        state.passage.version = settings.primary_witness.clone();
        state.settings = settings;
        let session = session.map(|mut s| {
            // A session saved before the witness model names NKJV and the like.
            if !is_composite(&s.passage.version)
                && !corpus.witness_ids().contains(&s.passage.version)
            {
                s.passage.version = state.settings.primary_witness.clone();
            }
            s
        });
        if let Some(session) = &session {
            session.restore_into(&mut state);
        }
        drop(corpus);
        let store = Store::new(state, Box::new(index));

        let (tx, rx) = crossbeam_channel::unbounded();
        let channel = Channel {
            tx,
            waker: WakerSlot::default(),
        };
        let cache = SharedCache::default();
        let writer = persist::Writer::spawn(channel.clone())?;
        let jobs = worker::spawn_pool(
            &paths.content_dir,
            &paths.user_db,
            audio.clone(),
            channel.clone(),
            cache.clone(),
        )?;

        let mut runtime = Runtime {
            store,
            paths,
            user_db,
            jobs,
            channel,
            rx,
            audio,
            in_flight: 0,
            cache,
            writer,
            last_error: migration_error.take().or(settings_error).or(session_error),
            clipboard: None,
            integrations: Arc::new(Offline),
        };
        if let Some(session) = session {
            runtime.dispatch(Action::Navigate {
                passage: session.passage,
            });
        }
        Ok(runtime)
    }

    /// Reduces `action`, then runs the returned effects.
    pub fn dispatch(&mut self, action: Action) {
        let effects = self.store.dispatch(action);
        self.run_effects(effects);
    }

    /// Applies every completed effect result. Returns true if the state changed.
    pub fn poll(&mut self) -> bool {
        let before = self.store.state().clone();
        while let Ok(msg) = self.rx.try_recv() {
            self.handle(msg);
        }
        before != *self.store.state()
    }

    pub fn state(&self) -> &State {
        self.store.state()
    }

    /// Called from a worker thread whenever a result is ready.
    pub fn set_waker(&mut self, f: impl Fn() + Send + Sync + 'static) {
        let wake: WakeFn = Arc::new(f);
        if let Ok(mut slot) = self.channel.waker.lock() {
            *slot = Some(wake);
        }
    }

    /// Polls until no effects are in flight or `timeout` passes. Returns true when idle.
    pub fn run_until_idle(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.poll();
            if self.in_flight == 0 {
                return true;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match self.rx.recv_timeout(remaining) {
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => return self.in_flight == 0,
                Err(RecvTimeoutError::Disconnected) => return self.in_flight == 0,
            }
        }
    }

    pub fn snapshot_json(&self) -> String {
        self.store
            .snapshot_json()
            .unwrap_or_else(|_| "null".to_string())
    }

    /// Parses an `Action` from its JSON wire form and dispatches it.
    pub fn dispatch_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let action: Action = serde_json::from_str(json)?;
        self.dispatch(action);
        Ok(())
    }

    /// True when no background work is in flight (loads, searches, prefetch).
    pub fn is_idle(&self) -> bool {
        self.in_flight == 0
    }

    /// Chapter cache counters: hits, misses and chapters held.
    pub fn cache_stats(&self) -> CacheStats {
        self.cache.lock().map(|c| c.stats()).unwrap_or_default()
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// The user DB, opened at construction. Notes, bookmarks and stats live here.
    pub fn user_db(&self) -> &UserDb {
        &self.user_db
    }

    /// Most recent non-fatal problem: a settings or session write that failed, or an
    /// unreadable settings or session file that was replaced by defaults.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Text the last `CopyToClipboard` effect asked for, once. The UI shell should
    /// call this after dispatching and place the text on the system clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Action(action) => self.dispatch(*action),
            Msg::Done => self.in_flight = self.in_flight.saturating_sub(1),
            Msg::Failure(message) => self.last_error = Some(message),
        }
    }

    fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::LoadChapter(passage) => match self.cached(&passage) {
                    Some(verses) => self.dispatch(Action::ChapterLoaded { passage, verses }),
                    None => self.spawn(Job::Load(passage)),
                },
                Effect::LoadParallel(passage) => match self.cached(&passage) {
                    Some(verses) => self.dispatch(Action::ParallelLoaded { passage, verses }),
                    None => self.spawn(Job::LoadParallel(passage)),
                },
                Effect::Prefetch { passages } => {
                    let missing: Vec<_> = {
                        let cache = self.cache.lock();
                        passages
                            .into_iter()
                            .filter(|p| cache.as_ref().is_ok_and(|c| !c.contains(p)))
                            .collect()
                    };
                    if !missing.is_empty() {
                        self.spawn(Job::Prefetch(missing));
                    }
                }
                Effect::Search { query, version } => self.spawn(Job::Search { query, version }),
                Effect::ResolveLink {
                    book,
                    chapter,
                    verse,
                } => self.spawn(Job::ResolveLink {
                    book,
                    chapter,
                    verse,
                }),
                Effect::Synthesize { verses, voice } => {
                    self.spawn(Job::Synthesize { verses, voice });
                }
                Effect::StopAudio => self.audio.stop(),
                Effect::PauseAudio => self.audio.pause(),
                Effect::ResumeAudio => self.audio.resume(),
                Effect::PersistSettings(settings) => {
                    let path = self.paths.settings_json.clone();
                    self.persist(path, &settings, true);
                }
                Effect::PersistSession(session) => {
                    let path = session_path(&self.paths.settings_json);
                    self.persist(path, &session, false);
                }
                Effect::LlmChat {
                    id,
                    endpoint,
                    model,
                    system,
                    user,
                } => {
                    let integrations = Arc::clone(&self.integrations);
                    self.spawn_net(move || Action::LlmFinished {
                        id,
                        result: integrations.llm_chat(&endpoint, &model, &system, &user),
                    });
                }
                Effect::CheckUpdate { current, nightly } => {
                    let integrations = Arc::clone(&self.integrations);
                    self.spawn_net(move || Action::UpdateChecked {
                        result: integrations.check_update(&current, nightly),
                        at_ms: now_millis(),
                    });
                }
                Effect::BackupUserDb { dir, at_ms } => {
                    let result = backup_user_db(&self.user_db, Path::new(&dir), at_ms);
                    self.dispatch(Action::BackupFinished { result, at_ms });
                }
                Effect::Notify { title, body } => integrations::notify(&title, &body),
                Effect::LoadAnnotations(passage) => self.spawn(Job::Annotations(passage)),
                Effect::SetHighlight {
                    passage,
                    verses,
                    color,
                } => {
                    let (book, chapter) = (passage.book.as_str(), u32::from(passage.chapter));
                    let result = verses.iter().try_for_each(|&v| {
                        self.user_db
                            .set_highlight(book, chapter, u32::from(v), color.as_deref())
                    });
                    self.user_write(result);
                }
                Effect::SaveNote {
                    passage,
                    verse,
                    content,
                } => {
                    let result = self.user_db.add_note(
                        &passage.book,
                        u32::from(passage.chapter),
                        u32::from(verse),
                        &content,
                    );
                    self.user_write(result.map(|_| ()));
                }
                Effect::DeleteNote { id } => {
                    let result = self.user_db.delete_note(id).map(|_| ());
                    self.user_write(result);
                }
                Effect::ToggleBookmark {
                    passage,
                    verse,
                    bookmark_id,
                } => {
                    let result = match bookmark_id {
                        Some(id) => self.user_db.delete_bookmark(id).map(|_| ()),
                        None => self
                            .user_db
                            .add_bookmark(
                                &passage.book,
                                u32::from(passage.chapter),
                                u32::from(verse),
                                None,
                            )
                            .map(|_| ()),
                    };
                    self.user_write(result);
                }
                Effect::CopyToClipboard { text } => self.clipboard = Some(text),
                Effect::LoadStudy { passage, verse } => {
                    self.spawn(Job::Study { passage, verse });
                }
                Effect::LoadLexicon { strongs } => self.spawn(Job::Lexicon { strongs }),
                Effect::LoadNotes => self.spawn(Job::Notes),
                Effect::LoadLibrary => self.spawn(Job::Library),
                Effect::LoadStats => self.spawn(Job::Stats {
                    now_ms: now_millis(),
                }),
                Effect::SaveFavorite {
                    strongs,
                    lemma,
                    definition,
                } => {
                    let result = self.user_db.save_favorite(&strongs, &lemma, &definition);
                    self.user_write(result);
                }
                Effect::DeleteFavorite { strongs } => {
                    let result = self.user_db.delete_favorite(&strongs);
                    self.user_write(result);
                }
                Effect::ClearReadingHistory => {
                    let result = self.user_db.clear_reading_history();
                    self.user_write(result);
                }
                Effect::RecordChapterRead { passage, at_ms } => {
                    let result = self.user_db.record_chapter_read(
                        &passage.book,
                        u32::from(passage.chapter),
                        at_ms,
                    );
                    self.user_write(result);
                }
            }
        }
    }

    /// The chapter from the cache, as owned verses, when it was loaded recently.
    fn cached(&self, passage: &metanoia_state::Passage) -> Option<Vec<metanoia_state::Verse>> {
        let mut cache = self.cache.lock().ok()?;
        cache.get(passage).map(|v| v.as_ref().clone())
    }

    /// Reports a failed user-data write through the state, so the UI can show it.
    fn user_write(&mut self, result: Result<(), UserDbError>) {
        if let Err(e) = result {
            self.dispatch(Action::UserDataFailed {
                error: e.to_string(),
            });
        }
    }

    /// Serializes `value` here and queues the file write on the writer thread.
    fn persist<T: Serialize>(&mut self, path: PathBuf, value: &T, durable: bool) {
        match serde_json::to_vec_pretty(value) {
            Ok(bytes) => {
                if self.writer.submit(path, bytes, durable) {
                    self.in_flight += 1;
                } else {
                    self.last_error = Some("settings writer is not running".to_string());
                }
            }
            Err(e) => self.last_error = Some(e.to_string()),
        }
    }

    /// Runs `work` on a detached thread and reports its action. Counts as in flight until
    /// the action has been sent, so `run_until_idle` waits for it.
    fn spawn_net(&mut self, work: impl FnOnce() -> Action + Send + 'static) {
        let channel = self.channel.clone();
        let spawned = std::thread::Builder::new()
            .name("metanoia-net".to_string())
            .spawn(move || {
                channel.send_action(work());
                channel.send(Msg::Done);
            });
        match spawned {
            Ok(_) => self.in_flight += 1,
            Err(e) => self.last_error = Some(format!("could not start a network task: {e}")),
        }
    }

    /// Replaces the network and platform services (the desktop injects the adapters here).
    pub fn set_integrations(&mut self, integrations: Arc<dyn Integrations>) {
        self.integrations = integrations;
    }

    fn spawn(&mut self, job: Job) {
        if self.jobs.send(job).is_ok() {
            self.in_flight += 1;
        } else {
            self.last_error = Some("worker pool is not running".to_string());
        }
    }
}

/// Copies the user database into `dir` as `metanoia-user-<at_ms>.db`. Creates the folder.
fn backup_user_db(user_db: &UserDb, dir: &Path, at_ms: i64) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let target = dir.join(format!("metanoia-user-{at_ms}.db"));
    user_db.backup_to(&target).map_err(|e| e.to_string())
}

/// Rewrites user rows keyed by the old English/NKJV numbering to canonical LXX keys
/// (once, `meta`-marked), then imports the legacy `bible.db` user tables the same way
/// when one is given. Returns a message when either step failed.
fn migrate_user_data(user_db: &mut UserDb, corpus: &Corpus, paths: &Paths) -> Option<String> {
    let mut failure: Option<String> = None;
    let mut map = |book: &str, chapter: u32, verse: u32| match corpus
        .english_to_canonical(book, chapter, verse)
    {
        Ok(key) => (key.work, key.chapter, key.verse),
        Err(_) => (book.to_string(), chapter, verse),
    };
    if let Err(e) = user_db.migrate_to_canonical(&mut map) {
        failure = Some(format!("user data migration: {e}"));
    }
    if let Some(legacy) = paths.content_db.as_deref().filter(|p| p.is_file()) {
        if let Err(e) = user_db.import_legacy_canonical(legacy, &mut map) {
            failure.get_or_insert(format!("legacy import: {e}"));
        }
    }
    failure
}

/// Reads settings, falling back to defaults. The error (if any) is reported
/// through `Runtime::last_error`; the file is left alone until the next save.
fn load_settings(path: &Path) -> (Settings, Option<String>) {
    match read_json::<Settings>(path) {
        Ok(Some(settings)) => (settings, None),
        Ok(None) => (Settings::default(), None),
        Err(e) => (Settings::default(), Some(e)),
    }
}

/// The saved session, `session.json` beside the settings file. Missing means none.
fn session_path(settings_json: &Path) -> PathBuf {
    settings_json.with_file_name("session.json")
}

fn load_session(path: &Path) -> (Option<Session>, Option<String>) {
    match read_json::<Session>(path) {
        Ok(session) => (session, None),
        Err(e) => (None, Some(e)),
    }
}

/// `Ok(None)` when the file does not exist; `Err` holds a message for an unreadable file.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<T>(&text)
            .map(Some)
            .map_err(|e| format!("{}: unreadable, using defaults: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
