//! Effect executor. Connects the pure reducer in `metanoia-state` to IO:
//! the content DB (read-only), the user DB, the settings file and an audio sink.
//!
//! `dispatch` reduces an `Action` and runs the returned `Effect`s. Loads, searches
//! and synthesis run on a small worker pool; their results come back as `Action`s
//! that `poll` feeds into the store. Settings are persisted synchronously (small
//! atomic writes, so ordering stays simple).

mod audio;
mod index;
mod worker;

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use metanoia_db::user::{UserDb, UserDbError};
use metanoia_db::{ContentDb, DbError};
use metanoia_state::{Action, Effect, Settings, State, Store};

pub use audio::{AudioSink, Emitter, NoopAudio};

use index::ChapterIndex;
use worker::{Channel, Job, Msg, WakeFn, WakerSlot};

/// File locations used by the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub content_db: PathBuf,
    pub user_db: PathBuf,
    pub settings_json: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Db(#[from] DbError),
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
    last_error: Option<String>,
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

    /// Like `new`, with a custom TTS backend.
    pub fn with_audio(paths: Paths, audio: Arc<dyn AudioSink>) -> Result<Runtime, RuntimeError> {
        let index = {
            let content = ContentDb::open_readonly(&paths.content_db)?;
            ChapterIndex::from_db(&content)?
        };
        let user_db = UserDb::open(&paths.user_db)?;
        let (settings, settings_error) = load_settings(&paths.settings_json);

        let mut state = State::default();
        state.tts.voice = settings.selected_voice.clone();
        state.settings = settings;
        let store = Store::new(state, Box::new(index));

        let (tx, rx) = crossbeam_channel::unbounded();
        let channel = Channel {
            tx,
            waker: WakerSlot::default(),
        };
        let jobs = worker::spawn_pool(&paths.content_db, audio.clone(), channel.clone())?;

        Ok(Runtime {
            store,
            paths,
            user_db,
            jobs,
            channel,
            rx,
            audio,
            in_flight: 0,
            last_error: settings_error,
        })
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

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// The user DB, opened at construction. Notes, bookmarks and stats live here.
    pub fn user_db(&self) -> &UserDb {
        &self.user_db
    }

    /// Most recent non-fatal problem: a settings write that failed, or an
    /// unreadable settings file that was replaced by defaults.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Action(action) => self.dispatch(*action),
            Msg::Done => self.in_flight = self.in_flight.saturating_sub(1),
        }
    }

    fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::LoadChapter(passage) => self.spawn(Job::Load(passage)),
                Effect::Search { query, version } => self.spawn(Job::Search { query, version }),
                Effect::Synthesize { verses, voice } => {
                    self.spawn(Job::Synthesize { verses, voice });
                }
                Effect::StopAudio => self.audio.stop(),
                Effect::PauseAudio => self.audio.pause(),
                Effect::ResumeAudio => self.audio.resume(),
                Effect::PersistSettings(settings) => {
                    if let Err(e) = persist_settings(&self.paths.settings_json, &settings) {
                        self.last_error = Some(e.to_string());
                    }
                }
            }
        }
    }

    fn spawn(&mut self, job: Job) {
        if self.jobs.send(job).is_ok() {
            self.in_flight += 1;
        } else {
            self.last_error = Some("worker pool is not running".to_string());
        }
    }
}

/// Reads settings, falling back to defaults. The error (if any) is reported
/// through `Runtime::last_error`; the file is left alone until the next save.
fn load_settings(path: &Path) -> (Settings, Option<String>) {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(settings) => (settings, None),
            Err(e) => (
                Settings::default(),
                Some(format!(
                    "{}: unreadable, using defaults: {e}",
                    path.display()
                )),
            ),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
        Err(e) => (
            Settings::default(),
            Some(format!("{}: {e}", path.display())),
        ),
    }
}

/// Writes JSON to `<path>.json.tmp`, fsyncs, then renames over `path`.
fn persist_settings(path: &Path, settings: &Settings) -> Result<(), RuntimeError> {
    let io_err = |source| RuntimeError::Io {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    let json = serde_json::to_vec_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp).map_err(io_err)?;
    file.write_all(&json).map_err(io_err)?;
    file.sync_all().map_err(io_err)?;
    drop(file);
    fs::rename(&tmp, path).map_err(io_err)
}
