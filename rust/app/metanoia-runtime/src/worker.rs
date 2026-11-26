//! Worker pool: each worker owns read-only connections to the content DB and the
//! user DB, and runs `Job`s, reporting results back as `Msg`s.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use metanoia_core::canon::strongs_language_prefix;
use metanoia_db::user::UserDb;
use metanoia_db::ContentDb;
use metanoia_state::{Action, CrossRefView, LexiconView, Passage, SearchHit, StudyWord, Verse};
use rusqlite::{Connection, OpenFlags};

use crate::audio::{AudioSink, Emitter};
use crate::index::to_u16;
use crate::user_read;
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
    Annotations(Passage),
    Study { passage: Passage, verse: u16 },
    Lexicon { strongs: String },
    Notes,
    Library,
    Stats { now_ms: i64 },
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

/// Starts `WORKERS` threads. Each opens its own connections to both databases.
pub(crate) fn spawn_pool(
    content_path: &Path,
    user_path: &Path,
    audio: Arc<dyn AudioSink>,
    channel: Channel,
) -> Result<Sender<Job>, RuntimeError> {
    let (job_tx, job_rx) = crossbeam_channel::unbounded::<Job>();
    for i in 0..WORKERS {
        let content: PathBuf = content_path.to_path_buf();
        let user: PathBuf = user_path.to_path_buf();
        let jobs = job_rx.clone();
        let audio = audio.clone();
        let channel = channel.clone();
        thread::Builder::new()
            .name(format!("metanoia-worker-{i}"))
            .spawn(move || worker_loop(&content, &user, &jobs, audio.as_ref(), &channel))
            .map_err(RuntimeError::Spawn)?;
    }
    Ok(job_tx)
}

/// Per-thread connections. Each is opened once; a failure is reported for every job that needs it.
struct Readers {
    content: Result<ContentDb, String>,
    user: Result<UserDb, String>,
    /// Plain read-only handle for the few user-DB queries `UserDb` does not expose.
    user_raw: Result<Connection, String>,
}

impl Readers {
    fn open(content_path: &Path, user_path: &Path) -> Self {
        Self {
            content: ContentDb::open_readonly(content_path).map_err(|e| e.to_string()),
            user: UserDb::open(user_path).map_err(|e| e.to_string()),
            user_raw: Connection::open_with_flags(
                user_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|e| e.to_string()),
        }
    }
}

fn worker_loop(
    content_path: &Path,
    user_path: &Path,
    jobs: &Receiver<Job>,
    audio: &dyn AudioSink,
    channel: &Channel,
) {
    let readers = Readers::open(content_path, user_path);
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Load(passage) => {
                let action = match &readers.content {
                    Ok(db) => load_action(db, passage),
                    Err(e) => Action::ChapterFailed {
                        passage,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Search { query, version } => {
                let action = match &readers.content {
                    Ok(db) => search_action(db, query, &version),
                    Err(e) => Action::SearchFailed {
                        query,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Synthesize { verses, voice } => audio.synthesize(verses, voice, channel.emitter()),
            Job::Annotations(passage) => {
                let action = match (&readers.user, &readers.user_raw) {
                    (Ok(user), Ok(raw)) => {
                        match user_read::chapter_annotations(user, raw, &passage) {
                            Ok(annotations) => Action::AnnotationsLoaded {
                                passage,
                                annotations,
                            },
                            Err(error) => Action::UserDataFailed { error },
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => Action::UserDataFailed { error: e.clone() },
                };
                channel.send_action(action);
            }
            Job::Study { passage, verse } => {
                let action = match &readers.content {
                    Ok(db) => study_action(db, passage, verse),
                    Err(e) => Action::StudyFailed {
                        passage,
                        verse,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Lexicon { strongs } => {
                // A lookup failure reads as "no entry" so the word simply shows no lexicon.
                let entry = match &readers.content {
                    Ok(db) => lexicon_view(db, &strongs).unwrap_or(None),
                    Err(_) => None,
                };
                channel.send_action(Action::LexiconLoaded { strongs, entry });
            }
            Job::Notes => {
                let action = match &readers.user_raw {
                    Ok(raw) => match user_read::all_notes(raw) {
                        Ok(notes) => Action::NotesLoaded { notes },
                        Err(error) => Action::NotesFailed { error },
                    },
                    Err(e) => Action::NotesFailed { error: e.clone() },
                };
                channel.send_action(action);
            }
            Job::Library => {
                let action = match (&readers.user, &readers.user_raw) {
                    (Ok(user), Ok(raw)) => match user_read::library(user, raw) {
                        Ok(data) => Action::LibraryLoaded { data },
                        Err(error) => Action::LibraryFailed { error },
                    },
                    (Err(e), _) | (_, Err(e)) => Action::LibraryFailed { error: e.clone() },
                };
                channel.send_action(action);
            }
            Job::Stats { now_ms } => {
                let action = match (&readers.user, &readers.user_raw) {
                    (Ok(user), Ok(raw)) => match user_read::stats(user, raw, now_ms) {
                        Ok(summary) => Action::StatsLoaded { summary },
                        Err(error) => Action::StatsFailed { error },
                    },
                    (Err(e), _) | (_, Err(e)) => Action::StatsFailed { error: e.clone() },
                };
                channel.send_action(action);
            }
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

/// Interlinear, cross references and the first word's lexicon entry for one verse.
fn study_action(db: &ContentDb, passage: Passage, verse: u16) -> Action {
    match study_data(db, &passage, verse) {
        Ok((words, cross_refs, lexicon)) => Action::StudyLoaded {
            passage,
            verse,
            words,
            cross_refs,
            lexicon,
        },
        Err(error) => Action::StudyFailed {
            passage,
            verse,
            error,
        },
    }
}

type StudyParts = (Vec<StudyWord>, Vec<CrossRefView>, Option<LexiconView>);

fn study_data(db: &ContentDb, passage: &Passage, verse: u16) -> Result<StudyParts, String> {
    let book = passage.book.as_str();
    let chapter = u32::from(passage.chapter);
    let verse = u32::from(verse);
    let words: Vec<StudyWord> = db
        .interlinear(book, chapter, verse)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|w| StudyWord {
            original_text: w.original_text,
            strongs: normalize_strongs(&w.strongs, book),
            translation: w.translation,
        })
        .collect();
    let cross_refs = db
        .cross_references(book, chapter, verse)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|c| CrossRefView {
            to_book: c.to_book,
            to_chapter: to_u16(c.to_chapter),
            to_verse: to_u16(c.to_verse),
        })
        .collect();
    let lexicon = match words.first() {
        Some(first) if !first.strongs.trim().is_empty() => lexicon_view(db, &first.strongs)?,
        _ => None,
    };
    Ok((words, cross_refs, lexicon))
}

/// Interlinear rows store bare Strong's numbers (`430`). Prefix them with the book's
/// language (`H` for Masoretic books, `G` otherwise) so they match lexicon keys.
fn normalize_strongs(raw: &str, book: &str) -> String {
    let s = raw.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}{s}", strongs_language_prefix(book))
    } else {
        s.to_string()
    }
}

fn lexicon_view(db: &ContentDb, strongs: &str) -> Result<Option<LexiconView>, String> {
    let entry = db.lexicon(strongs, None).map_err(|e| e.to_string())?;
    Ok(entry.map(|e| LexiconView {
        strongs: e.strongs,
        language: e.language,
        lemma: e.lemma,
        transliteration: e.transliteration,
        definition: e.definition,
        usage: e.usage,
    }))
}
