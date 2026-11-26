//! Worker pool: each worker owns a read-only `ContentDb` connection and runs
//! `Job`s, reporting results back as `Msg`s.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use metanoia_db::ContentDb;
use metanoia_state::{Action, Passage, SearchHit, Verse};

use crate::audio::{AudioSink, Emitter};
use crate::index::to_u16;
use crate::RuntimeError;

pub(crate) const WORKERS: usize = 2;
const SEARCH_LIMIT: usize = 500;

pub(crate) type WakeFn = Arc<dyn Fn() + Send + Sync>;
pub(crate) type WakerSlot = Arc<Mutex<Option<WakeFn>>>;

/// Messages from workers (and sinks) to the runtime.
#[derive(Debug)]
pub(crate) enum Msg {
    Action(Box<Action>),
    /// One job finished; its results precede this message in the channel.
    Done,
}

pub(crate) enum Job {
    Load(Passage),
    Search { query: String, version: String },
    Synthesize { verses: Vec<Verse>, voice: String },
}

/// Result channel plus the waker. Cloned into every worker and emitter.
#[derive(Clone)]
pub(crate) struct Channel {
    pub(crate) tx: Sender<Msg>,
    pub(crate) waker: WakerSlot,
}

impl Channel {
    pub(crate) fn send(&self, msg: Msg) {
        self.tx.send(msg).ok();
        let wake = self
            .waker
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(Arc::clone));
        if let Some(wake) = wake {
            wake();
        }
    }

    pub(crate) fn send_action(&self, action: Action) {
        self.send(Msg::Action(Box::new(action)));
    }

    pub(crate) fn emitter(&self) -> Emitter {
        let channel = self.clone();
        Arc::new(move |action| channel.send_action(action))
    }
}

/// Starts `WORKERS` threads. Each opens its own connection to `db_path`.
pub(crate) fn spawn_pool(
    db_path: &Path,
    audio: Arc<dyn AudioSink>,
    channel: Channel,
) -> Result<Sender<Job>, RuntimeError> {
    let (job_tx, job_rx) = crossbeam_channel::unbounded::<Job>();
    for i in 0..WORKERS {
        let path: PathBuf = db_path.to_path_buf();
        let jobs = job_rx.clone();
        let audio = audio.clone();
        let channel = channel.clone();
        thread::Builder::new()
            .name(format!("metanoia-worker-{i}"))
            .spawn(move || worker_loop(&path, &jobs, audio.as_ref(), &channel))
            .map_err(RuntimeError::Spawn)?;
    }
    Ok(job_tx)
}

fn worker_loop(db_path: &Path, jobs: &Receiver<Job>, audio: &dyn AudioSink, channel: &Channel) {
    let db = ContentDb::open_readonly(db_path).map_err(|e| e.to_string());
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Load(passage) => {
                let action = match &db {
                    Ok(db) => load_action(db, passage),
                    Err(e) => Action::ChapterFailed {
                        passage,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Search { query, version } => {
                let action = match &db {
                    Ok(db) => search_action(db, query, &version),
                    Err(e) => Action::SearchFailed {
                        query,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Synthesize { verses, voice } => audio.synthesize(verses, voice, channel.emitter()),
        }
        channel.send(Msg::Done);
    }
}

fn load_action(db: &ContentDb, passage: Passage) -> Action {
    let chapter = u32::from(passage.chapter);
    match db.chapter(&passage.version, &passage.book, chapter) {
        Ok(rows) if !rows.is_empty() => {
            let verses = rows
                .into_iter()
                .map(|v| Verse {
                    number: to_u16(v.number),
                    text: v.text,
                })
                .collect();
            Action::ChapterLoaded { passage, verses }
        }
        Ok(_) => Action::ChapterFailed {
            error: format!(
                "no verses for {} {} in {}",
                passage.book, passage.chapter, passage.version
            ),
            passage,
        },
        Err(e) => Action::ChapterFailed {
            passage,
            error: e.to_string(),
        },
    }
}

fn search_action(db: &ContentDb, query: String, version: &str) -> Action {
    match db.search(&query, Some(version), SEARCH_LIMIT) {
        Ok(hits) => {
            let results = hits
                .into_iter()
                .map(|h| SearchHit {
                    passage: Passage::new(
                        version,
                        &h.book,
                        to_u16(h.chapter),
                        Some(to_u16(h.verse)),
                    ),
                    text: h.text,
                })
                .collect();
            Action::SearchLoaded { query, results }
        }
        Err(e) => Action::SearchFailed {
            query,
            error: e.to_string(),
        },
    }
}
