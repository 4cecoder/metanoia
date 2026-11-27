use crate::action::{Action, Effect};
use crate::model::{
    ChapterAnnotations, Job, Panel, Passage, State, StudyData, Tab, TtsStatus, Verse,
};
use crate::session::Session;

/// How long a chapter must stay open before it counts as read.
pub const CHAPTER_READ_AFTER_MS: i64 = 30_000;

/// Read-only view of the canon, used for chapter bounds and book order.
pub trait Canon {
    /// Number of chapters in `book`, or `None` if the book is unknown.
    fn chapter_count(&self, book: &str) -> Option<u16>;
    /// The book after `book` in canonical order.
    fn next_book(&self, book: &str) -> Option<String>;
    /// The book before `book` in canonical order.
    fn prev_book(&self, book: &str) -> Option<String>;
}

/// Pure transition: mutates `state` and returns the effects to run.
pub fn reduce(state: &mut State, action: Action, canon: &dyn Canon) -> Vec<Effect> {
    match action {
        Action::Navigate { passage } => navigate(state, passage),
        Action::NextChapter => match next_passage(state, canon) {
            Some(p) => navigate(state, p),
            None => vec![],
        },
        Action::PrevChapter => match prev_passage(state, canon) {
            Some(p) => navigate(state, p),
            None => vec![],
        },
        Action::SelectVerse { number } => select_verse(state, number),
        Action::MoveVerse { delta } => move_verse(state, delta),
        Action::ClearSelection => {
            state.selection.clear();
            state.study = Job::Idle;
            vec![]
        }
        Action::SetSearchQuery { query } => {
            state.search_query = query;
            vec![]
        }
        Action::SubmitSearch => {
            if state.search_query.trim().is_empty() {
                state.search = Job::Idle;
                return vec![];
            }
            state.search = Job::Loading;
            state.search_open = true;
            vec![Effect::Search {
                query: state.search_query.clone(),
                version: state.passage.version.clone(),
            }]
        }
        Action::SearchLoaded { query, results } => {
            if query == state.search_query {
                state.search = Job::Ready(results);
            }
            vec![]
        }
        Action::SearchFailed { query, error } => {
            if query == state.search_query {
                state.search = Job::Failed(error);
            }
            vec![]
        }
        Action::ChapterLoaded { passage, verses } => {
            if passage.same_chapter(&state.passage) {
                state.chapter = Job::Ready(verses);
            }
            vec![]
        }
        Action::ChapterFailed { passage, error } => {
            if passage.same_chapter(&state.passage) {
                state.chapter = Job::Failed(error);
            }
            vec![]
        }
        Action::ParallelLoaded { passage, verses } => {
            if parallel_matches(state, &passage) {
                state.parallel = Job::Ready(verses);
            }
            vec![]
        }
        Action::ParallelFailed { passage, error } => {
            if parallel_matches(state, &passage) {
                state.parallel = Job::Failed(error);
            }
            vec![]
        }
        Action::TtsPlay => tts_play(state),
        Action::TtsPause => {
            if state.tts.status == TtsStatus::Playing {
                state.tts.status = TtsStatus::Paused;
                vec![Effect::PauseAudio]
            } else {
                vec![]
            }
        }
        Action::TtsStop => {
            if state.tts.status == TtsStatus::Idle {
                return vec![];
            }
            state.tts.status = TtsStatus::Idle;
            state.tts.current_verse = None;
            vec![Effect::StopAudio]
        }
        Action::TtsVerseStarted { number } => {
            // Late verse events after a stop must not restart playback.
            if matches!(
                state.tts.status,
                TtsStatus::Synthesizing | TtsStatus::Playing
            ) {
                state.tts.status = TtsStatus::Playing;
                state.tts.current_verse = Some(number);
            }
            vec![]
        }
        Action::TtsFinished => {
            state.tts.status = TtsStatus::Idle;
            state.tts.current_verse = None;
            vec![]
        }
        Action::UpdateSettings { patch } => {
            let before = (
                state.settings.parallel,
                state.settings.parallel_witness.clone(),
            );
            state.settings.apply(&patch);
            state.tts.voice = state.settings.selected_voice.clone();
            let mut effects = vec![Effect::PersistSettings(state.settings.clone())];
            let after = (
                state.settings.parallel,
                state.settings.parallel_witness.clone(),
            );
            if before != after {
                effects.extend(load_parallel(state));
            }
            effects
        }
        Action::TogglePanel { panel } => {
            let slot = match panel {
                Panel::Interlinear => &mut state.panels.interlinear,
                Panel::Lexicon => &mut state.panels.lexicon,
                Panel::Notes => &mut state.panels.notes,
                Panel::CrossRefs => &mut state.panels.cross_refs,
            };
            *slot = !*slot;
            vec![]
        }
        Action::SwitchTab { tab } => switch_tab(state, tab),
        Action::ToggleInspector => {
            state.inspector_open = !state.inspector_open;
            let mut effects = vec![persist_session(state)];
            if state.inspector_open {
                effects.extend(study_for_first_selected(state));
            }
            effects
        }
        Action::OpenSearch => {
            state.search_open = true;
            switch_tab(state, Tab::Search)
        }
        Action::CloseSearch => {
            state.search_open = false;
            if state.active_tab == Tab::Search {
                switch_tab(state, Tab::Reader)
            } else {
                vec![]
            }
        }
        Action::ClearSearch => {
            state.search_query.clear();
            state.search = Job::Idle;
            state.search_open = false;
            vec![]
        }
        Action::OpenSearchHit { index } => {
            let hit = match &state.search {
                Job::Ready(hits) => hits.get(index).map(|h| h.passage.clone()),
                _ => None,
            };
            match hit {
                Some(passage) => open_passage(state, passage),
                None => vec![],
            }
        }
        Action::OpenVerse { passage, verse } => open_verse(state, passage, verse),
        Action::OpenNote { id } => {
            let target = match &state.notes_list {
                Job::Ready(notes) => notes
                    .iter()
                    .find(|n| n.id == id)
                    .map(|n| (n.book.clone(), n.chapter, n.verse)),
                _ => None,
            };
            match target {
                Some((book, chapter, verse)) => {
                    let passage = Passage::new(&state.passage.version, &book, chapter, Some(verse));
                    open_verse(state, passage, verse)
                }
                None => vec![],
            }
        }
        Action::HighlightVerse { color } => {
            if state.selection.is_empty() {
                return vec![];
            }
            let verses = state.selection.iter().copied().collect();
            let mut effects = vec![
                Effect::SetHighlight {
                    passage: state.passage.clone(),
                    verses,
                    color,
                },
                Effect::LoadAnnotations(state.passage.clone()),
            ];
            effects.extend(refresh_tab(state));
            effects
        }
        Action::SaveNote { text } => {
            let text = text.trim().to_string();
            let Some(verse) = first_selected(state) else {
                return vec![];
            };
            if text.is_empty() {
                return vec![];
            }
            let mut effects = vec![
                Effect::SaveNote {
                    passage: state.passage.clone(),
                    verse,
                    content: text,
                },
                Effect::LoadAnnotations(state.passage.clone()),
            ];
            effects.extend(refresh_tab(state));
            effects
        }
        Action::DeleteNote { id } => {
            let mut effects = vec![
                Effect::DeleteNote { id },
                Effect::LoadAnnotations(state.passage.clone()),
            ];
            effects.extend(refresh_tab(state));
            effects
        }
        Action::ToggleBookmark => {
            let Some(verse) = first_selected(state) else {
                return vec![];
            };
            let bookmark_id = state.annotations.bookmarks.get(&verse).copied();
            let mut effects = vec![
                Effect::ToggleBookmark {
                    passage: state.passage.clone(),
                    verse,
                    bookmark_id,
                },
                Effect::LoadAnnotations(state.passage.clone()),
            ];
            effects.extend(refresh_tab(state));
            effects
        }
        Action::CopyVerse => {
            let Job::Ready(verses) = &state.chapter else {
                return vec![];
            };
            let lines: Vec<String> = verses
                .iter()
                .filter(|v| state.selection.contains(&v.number))
                .map(|v| {
                    format!(
                        "{} {}:{} {}",
                        state.passage.book, state.passage.chapter, v.number, v.text
                    )
                })
                .collect();
            if lines.is_empty() {
                return vec![];
            }
            vec![Effect::CopyToClipboard {
                text: lines.join("\n"),
            }]
        }
        Action::AnnotationsLoaded {
            passage,
            annotations,
        } => {
            if passage.same_chapter(&state.passage) {
                state.annotations = annotations;
            }
            vec![]
        }
        Action::UserDataFailed { error } => {
            state.user_error = Some(error);
            vec![]
        }
        Action::StudyLoaded {
            passage,
            verse,
            words,
            cross_refs,
            lexicon,
        } => {
            if passage.same_chapter(&state.passage) && state.selection.contains(&verse) {
                let selected_word = if words.is_empty() { None } else { Some(0) };
                state.study = Job::Ready(StudyData {
                    verse,
                    words,
                    cross_refs,
                    selected_word,
                    lexicon,
                });
            }
            vec![]
        }
        Action::StudyFailed {
            passage,
            verse,
            error,
        } => {
            if passage.same_chapter(&state.passage) && state.selection.contains(&verse) {
                state.study = Job::Failed(error);
            }
            vec![]
        }
        Action::SelectWord { index } => select_word(state, index),
        Action::LexiconLoaded { strongs, entry } => {
            if let Job::Ready(data) = &mut state.study {
                let matches = data
                    .selected_word
                    .and_then(|i| data.words.get(i))
                    .is_some_and(|w| w.strongs == strongs);
                if matches {
                    data.lexicon = entry;
                }
            }
            vec![]
        }
        Action::LoadNotes => {
            state.notes_list = Job::Loading;
            vec![Effect::LoadNotes]
        }
        Action::NotesLoaded { notes } => {
            state.notes_list = Job::Ready(notes);
            vec![]
        }
        Action::NotesFailed { error } => {
            state.notes_list = Job::Failed(error);
            vec![]
        }
        Action::LoadLibrary => {
            state.library = Job::Loading;
            vec![Effect::LoadLibrary]
        }
        Action::LibraryLoaded { data } => {
            state.library = Job::Ready(data);
            vec![]
        }
        Action::LibraryFailed { error } => {
            state.library = Job::Failed(error);
            vec![]
        }
        Action::LoadStats => {
            state.stats = Job::Loading;
            vec![Effect::LoadStats]
        }
        Action::StatsLoaded { summary } => {
            state.stats = Job::Ready(summary);
            vec![]
        }
        Action::StatsFailed { error } => {
            state.stats = Job::Failed(error);
            vec![]
        }
        Action::Tick { now_ms } => tick(state, now_ms),
    }
}

fn navigate(state: &mut State, passage: Passage) -> Vec<Effect> {
    let mut effects = Vec::new();
    if state.tts.status != TtsStatus::Idle {
        effects.push(Effect::StopAudio);
        state.tts.status = TtsStatus::Idle;
        state.tts.current_verse = None;
    }
    state.passage = passage.clone();
    state.selection.clear();
    state.chapter = Job::Loading;
    state.annotations = ChapterAnnotations::default();
    state.study = Job::Idle;
    state.reading = Default::default();
    effects.push(Effect::LoadChapter(passage.clone()));
    effects.extend(load_parallel(state));
    effects.push(Effect::LoadAnnotations(passage));
    effects.push(persist_session(state));
    effects
}

/// The passage shown in the second pane: the current chapter in the parallel witness.
fn parallel_passage(state: &State) -> Passage {
    let mut p = state.passage.clone();
    p.version = state.settings.parallel_witness.clone();
    p.verse = None;
    p
}

fn parallel_matches(state: &State, passage: &Passage) -> bool {
    state.settings.parallel && *passage == parallel_passage(state)
}

/// Starts the parallel-pane load when parallel is on, and clears it otherwise.
fn load_parallel(state: &mut State) -> Option<Effect> {
    if state.settings.parallel {
        state.parallel = Job::Loading;
        Some(Effect::LoadParallel(parallel_passage(state)))
    } else {
        state.parallel = Job::Idle;
        None
    }
}

/// Navigates to `passage` (when it is another chapter), selects `verse`, and
/// switches to the Reader tab.
fn open_verse(state: &mut State, passage: Passage, verse: u16) -> Vec<Effect> {
    state.active_tab = Tab::Reader;
    let mut effects =
        if state.passage.same_chapter(&passage) && matches!(state.chapter, Job::Ready(_)) {
            state.selection.clear();
            state.study = Job::Idle;
            vec![persist_session(state)]
        } else {
            navigate(state, passage)
        };
    state.selection.insert(verse);
    if study_wanted(state) {
        effects.extend(load_study(state, verse));
    }
    effects
}

/// Like `open_verse` for a search hit that may name no verse.
fn open_passage(state: &mut State, passage: Passage) -> Vec<Effect> {
    match passage.verse {
        Some(verse) => open_verse(state, passage, verse),
        None => {
            state.active_tab = Tab::Reader;
            navigate(state, passage)
        }
    }
}

fn select_verse(state: &mut State, number: u16) -> Vec<Effect> {
    if !state.selection.remove(&number) {
        state.selection.insert(number);
    }
    if state.selection.is_empty() {
        state.study = Job::Idle;
        return vec![];
    }
    if state.selection.contains(&number) && study_wanted(state) {
        return load_study(state, number);
    }
    vec![]
}

/// Selects the verse `delta` steps from the current selection (see `Action::MoveVerse`).
fn move_verse(state: &mut State, delta: i32) -> Vec<Effect> {
    let Job::Ready(verses) = &state.chapter else {
        return vec![];
    };
    let numbers: Vec<u16> = verses.iter().map(|v| v.number).collect();
    let (Some(&first), Some(&last)) = (numbers.first(), numbers.last()) else {
        return vec![];
    };
    let forward = delta >= 0;
    let current = if forward {
        state.selection.iter().next_back().copied()
    } else {
        state.selection.iter().next().copied()
    };
    let target = match current.and_then(|cur| numbers.iter().position(|n| *n == cur)) {
        Some(i) if forward => numbers.get(i + 1).copied().unwrap_or(last),
        Some(i) => numbers.get(i.saturating_sub(1)).copied().unwrap_or(first),
        None if forward => first,
        None => last,
    };
    if state.selection.len() == 1 && state.selection.contains(&target) {
        return vec![];
    }
    state.selection.clear();
    state.selection.insert(target);
    if study_wanted(state) {
        load_study(state, target)
    } else {
        state.study = Job::Idle;
        vec![]
    }
}

fn study_wanted(state: &State) -> bool {
    state.active_tab == Tab::Study || state.inspector_open
}

fn load_study(state: &mut State, verse: u16) -> Vec<Effect> {
    state.study = Job::Loading;
    vec![Effect::LoadStudy {
        passage: state.passage.clone(),
        verse,
    }]
}

fn study_for_first_selected(state: &mut State) -> Vec<Effect> {
    match first_selected(state) {
        Some(verse) => load_study(state, verse),
        None => vec![],
    }
}

fn select_word(state: &mut State, index: usize) -> Vec<Effect> {
    let Job::Ready(data) = &mut state.study else {
        return vec![];
    };
    let Some(strongs) = data.words.get(index).map(|w| w.strongs.clone()) else {
        return vec![];
    };
    data.selected_word = Some(index);
    data.lexicon = None;
    if strongs.trim().is_empty() {
        return vec![];
    }
    vec![Effect::LoadLexicon { strongs }]
}

fn switch_tab(state: &mut State, tab: Tab) -> Vec<Effect> {
    state.active_tab = tab;
    let mut effects = vec![persist_session(state)];
    match tab {
        Tab::Notes => {
            state.notes_list = Job::Loading;
            effects.push(Effect::LoadNotes);
        }
        Tab::Library => {
            state.library = Job::Loading;
            effects.push(Effect::LoadLibrary);
        }
        Tab::Stats => {
            state.stats = Job::Loading;
            effects.push(Effect::LoadStats);
        }
        Tab::Study => effects.extend(study_for_first_selected(state)),
        _ => {}
    }
    effects
}

/// Reload effects for the data shown on the active tab, after a write.
fn refresh_tab(state: &State) -> Vec<Effect> {
    match state.active_tab {
        Tab::Notes => vec![Effect::LoadNotes],
        Tab::Library => vec![Effect::LoadLibrary],
        Tab::Stats => vec![Effect::LoadStats],
        _ => vec![],
    }
}

fn tick(state: &mut State, now_ms: i64) -> Vec<Effect> {
    if state.reading.recorded || !matches!(state.chapter, Job::Ready(_)) {
        return vec![];
    }
    match state.reading.started_ms {
        None => {
            state.reading.started_ms = Some(now_ms);
            vec![]
        }
        Some(start) if now_ms.saturating_sub(start) >= CHAPTER_READ_AFTER_MS => {
            state.reading.recorded = true;
            let mut effects = vec![Effect::RecordChapterRead {
                passage: state.passage.clone(),
                at_ms: now_ms,
            }];
            if state.active_tab == Tab::Stats {
                effects.push(Effect::LoadStats);
            }
            effects
        }
        Some(_) => vec![],
    }
}

fn persist_session(state: &State) -> Effect {
    Effect::PersistSession(Session::capture(state))
}

fn first_selected(state: &State) -> Option<u16> {
    state.selection.iter().next().copied()
}

fn next_passage(state: &State, canon: &dyn Canon) -> Option<Passage> {
    let cur = &state.passage;
    let count = canon.chapter_count(&cur.book)?;
    if cur.chapter < count {
        return Some(Passage::new(&cur.version, &cur.book, cur.chapter + 1, None));
    }
    let next = canon.next_book(&cur.book)?;
    Some(Passage::new(&cur.version, &next, 1, None))
}

fn prev_passage(state: &State, canon: &dyn Canon) -> Option<Passage> {
    let cur = &state.passage;
    canon.chapter_count(&cur.book)?;
    if cur.chapter > 1 {
        return Some(Passage::new(&cur.version, &cur.book, cur.chapter - 1, None));
    }
    let prev = canon.prev_book(&cur.book)?;
    let last = canon.chapter_count(&prev)?;
    Some(Passage::new(&cur.version, &prev, last, None))
}

fn tts_play(state: &mut State) -> Vec<Effect> {
    match state.tts.status {
        TtsStatus::Paused => {
            state.tts.status = TtsStatus::Playing;
            vec![Effect::ResumeAudio]
        }
        TtsStatus::Idle => {
            let verses: &[Verse] = match &state.chapter {
                Job::Ready(v) if !v.is_empty() => v,
                _ => return vec![],
            };
            let start = verses
                .iter()
                .position(|v| state.selection.contains(&v.number))
                .unwrap_or(0);
            let remaining = verses[start..].to_vec();
            state.tts.status = TtsStatus::Synthesizing;
            state.tts.current_verse = Some(verses[start].number);
            vec![Effect::Synthesize {
                verses: remaining,
                voice: state.tts.voice.clone(),
            }]
        }
        TtsStatus::Synthesizing | TtsStatus::Playing => vec![],
    }
}
