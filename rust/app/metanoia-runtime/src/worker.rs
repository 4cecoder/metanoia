//! Worker pool: each worker owns read-only connections to the content DB and the
//! user DB, and runs `Job`s, reporting results back as `Msg`s.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use crossbeam_channel::{Receiver, Sender};
use metanoia_db::corpus::{Corpus, GREEK_BIBLE};
use metanoia_db::user::UserDb;
use metanoia_state::{Action, LexiconView, Passage, SearchHit, StudyWord, Verse};
use rusqlite::{Connection, OpenFlags};

use crate::audio::{AudioSink, Emitter};
use crate::cache::SharedCache;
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
    /// A background write failed; the message is for `Runtime::last_error`.
    Failure(String),
}

pub(crate) enum Job {
    Load(Passage),
    LoadParallel(Passage),
    /// Fills the cache; reports nothing.
    Prefetch(Vec<Passage>),
    Search {
        query: String,
        version: String,
    },
    ResolveLink {
        book: String,
        chapter: u16,
        verse: Option<u16>,
    },
    Synthesize {
        verses: Vec<Verse>,
        voice: String,
    },
    Annotations(Passage),
    Study {
        passage: Passage,
        verse: u16,
    },
    Lexicon {
        strongs: String,
    },
    Notes,
    Library,
    Stats {
        now_ms: i64,
    },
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
    cache: SharedCache,
) -> Result<Sender<Job>, RuntimeError> {
    let (job_tx, job_rx) = crossbeam_channel::unbounded::<Job>();
    for i in 0..WORKERS {
        let content: PathBuf = content_path.to_path_buf();
        let user: PathBuf = user_path.to_path_buf();
        let jobs = job_rx.clone();
        let audio = audio.clone();
        let channel = channel.clone();
        let cache = cache.clone();
        thread::Builder::new()
            .name(format!("metanoia-worker-{i}"))
            .spawn(move || worker_loop(&content, &user, &jobs, audio.as_ref(), &channel, &cache))
            .map_err(RuntimeError::Spawn)?;
    }
    Ok(job_tx)
}

/// Per-thread connections. Each is opened once; a failure is reported for every job that needs it.
struct Readers {
    content: Result<Corpus, String>,
    user: Result<UserDb, String>,
    /// Plain read-only handle for the few user-DB queries `UserDb` does not expose.
    user_raw: Result<Connection, String>,
}

impl Readers {
    fn open(content_path: &Path, user_path: &Path) -> Self {
        Self {
            content: Corpus::open(content_path).map_err(|e| e.to_string()),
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
    cache: &SharedCache,
) {
    let readers = Readers::open(content_path, user_path);
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Load(passage) => {
                let action = match &readers.content {
                    Ok(db) => load_action(db, passage, cache),
                    Err(e) => Action::ChapterFailed {
                        passage,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::LoadParallel(passage) => {
                let action = match &readers.content {
                    Ok(db) => match load_parallel_cached(db, &passage, cache) {
                        Ok(verses) => Action::ParallelLoaded { passage, verses },
                        Err(error) => Action::ParallelFailed { passage, error },
                    },
                    Err(e) => Action::ParallelFailed {
                        passage,
                        error: e.clone(),
                    },
                };
                channel.send_action(action);
            }
            Job::Prefetch(passages) => {
                if let Ok(db) = &readers.content {
                    for passage in &passages {
                        // A chapter without text simply stays uncached.
                        load_cached(db, passage, cache).ok();
                    }
                }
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
            Job::ResolveLink {
                book,
                chapter,
                verse,
            } => {
                let work = match &readers.content {
                    Ok(db) => db.resolve_work(&book).ok().flatten(),
                    Err(_) => None,
                };
                channel.send_action(Action::LinkResolved {
                    book,
                    work,
                    chapter,
                    verse,
                });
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
                    Ok(db) => {
                        let mut action = study_action(db, passage, verse);
                        if let Action::StudyLoaded { lexicon, .. } = &mut action {
                            mark_favorite(lexicon, &readers.user);
                        }
                        action
                    }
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
                let mut entry = match &readers.content {
                    Ok(db) => lexicon_view(db, &strongs).unwrap_or(None),
                    Err(_) => None,
                };
                mark_favorite(&mut entry, &readers.user);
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

/// The verses of `passage` in its witness (composites resolve per book).
/// A known book that this witness lacks is not an error: it settles as empty
/// so the reader can show a calm "Not in <witness>" state.
fn load_verses(db: &Corpus, passage: &Passage) -> Result<Vec<Verse>, String> {
    let witness = db.resolve_witness(&passage.version, &passage.book);
    let rows = db
        .chapter(&witness, &passage.book, u32::from(passage.chapter))
        .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        if db
            .resolve_work(&passage.book)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Ok(Vec::new());
        }
        return Err(format!(
            "no verses for {} {} in {}",
            passage.book, passage.chapter, witness
        ));
    }
    Ok(rows
        .into_iter()
        .map(|v| Verse {
            number: to_u16(v.verse),
            text: v.text,
        })
        .collect())
}

/// The parallel pane's chapter. A witness that lacks the book is not an error: the pane
/// settles as empty and the UI says "Not in <witness>". Composites resolve per book.
fn load_parallel_cached(
    db: &Corpus,
    passage: &Passage,
    cache: &SharedCache,
) -> Result<Vec<Verse>, String> {
    let witness = db.resolve_witness(&passage.version, &passage.book);
    let rows = db
        .chapter(&witness, &passage.book, u32::from(passage.chapter))
        .map_err(|e| e.to_string())?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    load_cached(db, passage, cache)
}

/// `load_verses`, filling the shared cache on success.
fn load_cached(db: &Corpus, passage: &Passage, cache: &SharedCache) -> Result<Vec<Verse>, String> {
    let verses = load_verses(db, passage)?;
    if let Ok(mut cache) = cache.lock() {
        cache.put(passage, verses.clone());
    }
    Ok(verses)
}

fn load_action(db: &Corpus, passage: Passage, cache: &SharedCache) -> Action {
    match load_cached(db, &passage, cache) {
        Ok(verses) => Action::ChapterLoaded { passage, verses },
        Err(error) => Action::ChapterFailed { passage, error },
    }
}

fn search_action(db: &Corpus, query: String, version: &str) -> Action {
    let witnesses = db.concrete_witnesses(version);
    let ids: Vec<&str> = witnesses.iter().map(String::as_str).collect();
    match db.search(&query, &ids, SEARCH_LIMIT) {
        Ok(hits) => {
            let results = hits
                .into_iter()
                .map(|h| SearchHit {
                    passage: Passage::new(
                        version,
                        &h.work,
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

/// Interlinear (Greek tokens: Robinson-Pierpont for the NT, Swete for the OT once it
/// ships) and the first word's lexicon entry for one verse. Cross references are not in
/// the shards yet, so that list is empty.
fn study_action(db: &Corpus, passage: Passage, verse: u16) -> Action {
    match study_data(db, &passage, verse) {
        Ok((words, lexicon)) => Action::StudyLoaded {
            passage,
            verse,
            words,
            cross_refs: Vec::new(),
            lexicon,
        },
        Err(error) => Action::StudyFailed {
            passage,
            verse,
            error,
        },
    }
}

type StudyParts = (Vec<StudyWord>, Option<LexiconView>);

fn study_data(db: &Corpus, passage: &Passage, verse: u16) -> Result<StudyParts, String> {
    let greek = db.resolve_witness(GREEK_BIBLE, &passage.book);
    let tokens = db
        .tokens(
            &greek,
            &passage.book,
            u32::from(passage.chapter),
            u32::from(verse),
        )
        .map_err(|e| e.to_string())?;
    let words: Vec<StudyWord> = tokens
        .into_iter()
        .map(|t| StudyWord {
            original_text: t.surface,
            strongs: t.strongs.unwrap_or_default(),
            translation: t.gloss.unwrap_or_default(),
            lemma: t.lemma.unwrap_or_default(),
            morph: t.morph.unwrap_or_default(),
        })
        .collect();
    let lexicon = match words.iter().find(|w| !w.strongs.trim().is_empty()) {
        Some(first) => lexicon_view(db, &first.strongs)?,
        None => None,
    };
    Ok((words, lexicon))
}

/// Sets `favorite` on an entry when the user has saved its Strong's number. A user-DB failure
/// leaves the entry unmarked, so the lexicon still shows.
fn mark_favorite(entry: &mut Option<LexiconView>, user: &Result<UserDb, String>) {
    let (Some(lex), Ok(user)) = (entry.as_mut(), user) else {
        return;
    };
    lex.favorite = user
        .favorites()
        .is_ok_and(|saved| saved.iter().any(|f| f.strongs == lex.strongs));
}

fn lexicon_view(db: &Corpus, strongs: &str) -> Result<Option<LexiconView>, String> {
    let entry = db.lexicon(strongs).map_err(|e| e.to_string())?;
    Ok(entry.map(|e| LexiconView {
        strongs: e.strongs,
        language: "grc".to_string(),
        lemma: e.lemma,
        transliteration: e.translit,
        definition: e.definition,
        usage: e.usage,
        license: e.source.license,
        attribution: e.source.attribution,
        favorite: false,
    }))
}
