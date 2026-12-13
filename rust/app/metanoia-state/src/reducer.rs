use crate::action::{Action, Effect};
use crate::model::{
    ChapterAnnotations, ChapterBlock, Job, LexiconView, Panel, Passage, ScrollAnchor, State,
    StudyData, Tab, TtsStatus, Verse, MAX_WINDOW,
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
        Action::NextChapter => match step_chapter(&state.passage, canon, true) {
            Some(p) => navigate(state, p),
            None => vec![],
        },
        Action::PrevChapter => match step_chapter(&state.passage, canon, false) {
            Some(p) => navigate(state, p),
            None => vec![],
        },
        Action::ExtendWindow { forward } => extend_window(state, forward, canon),
        Action::FocusChapter { passage } => focus_chapter(state, &passage),
        Action::PrefetchNeighbours => prefetch_neighbours(state, canon),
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
            } else if let Some(block) = block_mut(state, &passage) {
                block.verses = Job::Ready(verses);
            }
            vec![]
        }
        Action::ChapterFailed { passage, error } => {
            if passage.same_chapter(&state.passage) {
                state.chapter = Job::Failed(error);
            } else if let Some(block) = block_mut(state, &passage) {
                block.verses = Job::Failed(error);
            }
            vec![]
        }
        Action::ParallelLoaded { passage, verses } => {
            if parallel_matches(state, &passage) {
                state.parallel = Job::Ready(verses);
            } else if let Some(block) = parallel_block_mut(state, &passage) {
                block.parallel = Job::Ready(verses);
            }
            vec![]
        }
        Action::ParallelFailed { passage, error } => {
            if parallel_matches(state, &passage) {
                state.parallel = Job::Failed(error);
            } else if let Some(block) = parallel_block_mut(state, &passage) {
                block.parallel = Job::Failed(error);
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
        Action::TtsPlayFrom { verse } => tts_restart_at(state, Some(verse), true),
        Action::TtsSpeakVerse { number } => tts_restart_at(state, Some(number), false),
        Action::TtsRerenderVerse { number } => tts_restart_at(state, Some(number), false),
        Action::TtsTestVoice => tts_speak_sample(state),
        Action::TtsSpeakText { text } => tts_speak_text(state, &text),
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
                effects.extend(load_parallel_blocks(state));
            }
            effects
        }
        Action::SetRemoteServer { enabled, url } => {
            state.settings.remote_server_enabled = enabled;
            state.settings.remote_server_url = url;
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Action::RunLlm { kind } => crate::integrations::run_llm(state, kind),
        Action::LlmFinished { id, result } => {
            crate::integrations::llm_finished(state, id, result);
            vec![]
        }
        Action::CheckForUpdate { now_ms, current } => {
            crate::integrations::check_for_update(state, now_ms, current)
        }
        Action::UpdateChecked { result, at_ms } => {
            crate::integrations::update_checked(state, result, at_ms)
        }
        Action::DismissUpdate => crate::integrations::dismiss_update(state),
        Action::ReminderCheck {
            local_minute,
            local_day,
        } => crate::integrations::reminder_check(state, local_minute, local_day),
        Action::BackupNow { now_ms } => crate::integrations::backup_now(state, now_ms),
        Action::BackupFinished { result, at_ms } => {
            crate::integrations::backup_finished(state, result, at_ms)
        }
        Action::RestoreDefaultSettings => {
            state.settings = state.settings.restored_defaults();
            state.tts.voice = state.settings.selected_voice.clone();
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Action::CancelSettings => match state.settings_draft.take() {
            Some(draft) => {
                state.settings = draft;
                state.tts.voice = state.settings.selected_voice.clone();
                vec![Effect::PersistSettings(state.settings.clone())]
            }
            None => vec![],
        },
        Action::SaveSettings => {
            state.settings_draft = None;
            vec![]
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
        Action::LinkResolved {
            book,
            work,
            chapter,
            verse,
        } => match work {
            Some(work) => {
                let passage = Passage::new(&state.passage.version, &work, chapter, verse);
                match verse {
                    Some(v) => open_verse(state, passage, v),
                    None => {
                        state.active_tab = Tab::Reader;
                        navigate(state, passage)
                    }
                }
            }
            None => {
                state.user_error = Some(format!("No book called \"{book}\""));
                vec![]
            }
        },
        Action::OpenLink { uri } => match crate::link::parse_link(&uri) {
            Some(link) => vec![Effect::ResolveLink {
                book: link.book,
                chapter: link.chapter,
                verse: link.verse,
            }],
            None => {
                state.user_error = Some(format!("Not a Bible link: {uri}"));
                vec![]
            }
        },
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
        Action::ToggleLexiconFavorite => {
            let Job::Ready(data) = &mut state.study else {
                return vec![];
            };
            let Some(lex) = data.lexicon.as_mut() else {
                return vec![];
            };
            lex.favorite = !lex.favorite;
            if lex.favorite {
                vec![Effect::SaveFavorite {
                    strongs: lex.strongs.clone(),
                    lemma: lex.lemma.clone(),
                    definition: lex.definition.clone(),
                }]
            } else {
                vec![Effect::DeleteFavorite {
                    strongs: lex.strongs.clone(),
                }]
            }
        }
        Action::LexiconLoaded { strongs, entry } => {
            let speak_on_tap = state.settings.speak_definitions_on_tap;
            let mut spoken = None;
            if let Job::Ready(data) = &mut state.study {
                let matches = data
                    .selected_word
                    .and_then(|i| data.words.get(i))
                    .is_some_and(|w| w.strongs == strongs);
                if matches {
                    if speak_on_tap {
                        spoken = entry.as_ref().and_then(definition_speech);
                    }
                    data.lexicon = entry;
                }
            }
            match spoken {
                Some(text) => tts_speak_text(state, &text),
                None => vec![],
            }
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
        Action::ResetHistory => {
            state.stats = Job::Loading;
            vec![Effect::ClearReadingHistory, Effect::LoadStats]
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
    if let Some(effects) = focus_in_window(state, &passage) {
        return effects;
    }
    let mut effects = begin_chapter(state, &passage);
    state.chapter = Job::Loading;
    state.reader.before.clear();
    state.reader.after.clear();
    set_anchor(state, &passage);
    effects.push(Effect::LoadChapter(passage.clone()));
    effects.extend(load_parallel(state));
    effects.push(Effect::LoadAnnotations(passage));
    effects.push(persist_session(state));
    effects
}

/// Makes `passage` the focused chapter and clears everything that belongs to the old one.
/// Returns the audio-stop effect when narration was running.
fn begin_chapter(state: &mut State, passage: &Passage) -> Vec<Effect> {
    let mut effects = Vec::new();
    if state.tts.status != TtsStatus::Idle {
        effects.push(Effect::StopAudio);
        state.tts.status = TtsStatus::Idle;
        state.tts.current_verse = None;
    }
    state.passage = passage.clone();
    state.selection.clear();
    state.annotations = ChapterAnnotations::default();
    state.study = Job::Idle;
    state.reading = Default::default();
    effects
}

/// `passage` as a chapter key: same witness, book and chapter, no verse.
fn chapter_key(passage: &Passage) -> Passage {
    Passage::new(&passage.version, &passage.book, passage.chapter, None)
}

fn set_anchor(state: &mut State, passage: &Passage) {
    state.reader.anchor = Some(ScrollAnchor {
        book: passage.book.clone(),
        chapter: passage.chapter,
        verse: passage.verse,
    });
    state.reader.anchor_seq += 1;
}

/// Navigation to a chapter already in the reader window, loaded: no reload, the window
/// stays and the view is asked to scroll there. `None` when the chapter is not in the window.
fn focus_in_window(state: &mut State, passage: &Passage) -> Option<Vec<Effect>> {
    if passage.version != state.passage.version || passage.same_chapter(&state.passage) {
        return None;
    }
    let ready = state
        .reader
        .before
        .iter()
        .chain(state.reader.after.iter())
        .find(|b| b.passage.same_chapter(passage))
        .is_some_and(|b| {
            matches!(b.verses, Job::Ready(_))
                && (!state.settings.parallel || matches!(b.parallel, Job::Ready(_)))
        });
    if !ready || !rotate_window(state, passage) {
        return None;
    }
    let mut effects = begin_chapter(state, passage);
    set_anchor(state, passage);
    effects.push(Effect::LoadAnnotations(passage.clone()));
    effects.push(persist_session(state));
    Some(effects)
}

/// Makes the window chapter `target` the focused one (`State::chapter`), keeping every
/// other window chapter in place. False (and no change) when `target` is not in the window.
fn rotate_window(state: &mut State, target: &Passage) -> bool {
    let current = ChapterBlock {
        passage: chapter_key(&state.passage),
        verses: state.chapter.clone(),
        parallel: state.parallel.clone(),
    };
    let reader = &state.reader;
    let mut flat: Vec<ChapterBlock> = reader
        .before
        .iter()
        .cloned()
        .chain(std::iter::once(current))
        .chain(reader.after.iter().cloned())
        .collect();
    let Some(i) = flat.iter().position(|b| b.passage.same_chapter(target)) else {
        return false;
    };
    let after = flat.split_off(i + 1);
    let Some(focused) = flat.pop() else {
        return false;
    };
    state.chapter = focused.verses;
    state.parallel = if state.settings.parallel {
        focused.parallel
    } else {
        Job::Idle
    };
    state.reader.before = flat;
    state.reader.after = after;
    true
}

/// The reader scrolled another window chapter into focus.
fn focus_chapter(state: &mut State, passage: &Passage) -> Vec<Effect> {
    // Narration belongs to the chapter it started on; scrolling must not retarget it.
    if state.tts.status != TtsStatus::Idle || passage.same_chapter(&state.passage) {
        return vec![];
    }
    let key = chapter_key(&Passage {
        version: state.passage.version.clone(),
        ..passage.clone()
    });
    if !rotate_window(state, &key) {
        return vec![];
    }
    let mut effects = begin_chapter(state, &key);
    effects.push(Effect::LoadAnnotations(key));
    effects.push(persist_session(state));
    effects
}

fn block_mut<'a>(state: &'a mut State, passage: &Passage) -> Option<&'a mut ChapterBlock> {
    let reader = &mut state.reader;
    reader
        .before
        .iter_mut()
        .chain(reader.after.iter_mut())
        .find(|b| b.passage.same_chapter(passage))
}

fn parallel_block_mut<'a>(state: &'a mut State, passage: &Passage) -> Option<&'a mut ChapterBlock> {
    if !state.settings.parallel {
        return None;
    }
    let witness = state.settings.parallel_witness.clone();
    let reader = &mut state.reader;
    reader
        .before
        .iter_mut()
        .chain(reader.after.iter_mut())
        .find(|b| parallel_of(&b.passage, &witness) == *passage)
}

/// Adds the neighbouring chapter beyond the window edge and loads it.
fn extend_window(state: &mut State, forward: bool, canon: &dyn Canon) -> Vec<Effect> {
    if !matches!(state.chapter, Job::Ready(_)) {
        return vec![];
    }
    let reader = &state.reader;
    let edge = if forward {
        reader.after.last()
    } else {
        reader.before.first()
    };
    if edge.is_some_and(|b| matches!(b.verses, Job::Loading)) {
        return vec![];
    }
    let edge_passage = edge.map_or_else(|| chapter_key(&state.passage), |b| b.passage.clone());
    let total = reader.before.len() + reader.after.len() + 1;
    let far_side_empty = if forward {
        reader.before.is_empty()
    } else {
        reader.after.is_empty()
    };
    if total >= MAX_WINDOW && far_side_empty {
        return vec![];
    }
    let Some(next) = step_chapter(&edge_passage, canon, forward) else {
        return vec![];
    };
    let mut effects = vec![Effect::LoadChapter(next.clone())];
    let mut block = ChapterBlock {
        passage: next.clone(),
        verses: Job::Loading,
        parallel: Job::Idle,
    };
    if state.settings.parallel {
        block.parallel = Job::Loading;
        effects.push(Effect::LoadParallel(parallel_of(
            &next,
            &state.settings.parallel_witness,
        )));
    }
    let reader = &mut state.reader;
    if forward {
        reader.after.push(block);
    } else {
        reader.before.insert(0, block);
    }
    // Drop from the side the reader is moving away from.
    while reader.before.len() + reader.after.len() + 1 > MAX_WINDOW {
        if forward && !reader.before.is_empty() {
            reader.before.remove(0);
        } else if !forward && !reader.after.is_empty() {
            reader.after.pop();
        } else {
            break;
        }
    }
    effects
}

/// Warms the runtime cache with the chapters around the focused one, once per chapter.
fn prefetch_neighbours(state: &mut State, canon: &dyn Canon) -> Vec<Effect> {
    if !matches!(state.chapter, Job::Ready(_)) {
        return vec![];
    }
    let key = (chapter_key(&state.passage), state.settings.parallel);
    if state.reader.prefetched.as_ref() == Some(&key) {
        return vec![];
    }
    state.reader.prefetched = Some(key.clone());
    let mut passages = Vec::new();
    for forward in [true, false] {
        let mut at = key.0.clone();
        for _ in 0..PREFETCH_REACH {
            let Some(next) = step_chapter(&at, canon, forward) else {
                break;
            };
            passages.push(next.clone());
            if state.settings.parallel {
                passages.push(parallel_of(&next, &state.settings.parallel_witness));
            }
            at = next;
        }
    }
    if passages.is_empty() {
        vec![]
    } else {
        vec![Effect::Prefetch { passages }]
    }
}

/// How many chapters each way idle prefetch warms.
pub const PREFETCH_REACH: usize = 2;

/// The window chapters' parallel loads, after the parallel setting or witness changed.
fn load_parallel_blocks(state: &mut State) -> Vec<Effect> {
    let on = state.settings.parallel;
    let witness = state.settings.parallel_witness.clone();
    let reader = &mut state.reader;
    let mut effects = Vec::new();
    for block in reader.before.iter_mut().chain(reader.after.iter_mut()) {
        if on {
            block.parallel = Job::Loading;
            effects.push(Effect::LoadParallel(parallel_of(&block.passage, &witness)));
        } else {
            block.parallel = Job::Idle;
        }
    }
    effects
}

/// The passage shown in the second pane: the current chapter in the parallel witness.
fn parallel_passage(state: &State) -> Passage {
    parallel_of(&state.passage, &state.settings.parallel_witness)
}

/// `passage` in the parallel witness, as a chapter key.
fn parallel_of(passage: &Passage, witness: &str) -> Passage {
    Passage::new(witness, &passage.book, passage.chapter, None)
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
    if tab == Tab::Settings && state.settings_draft.is_none() {
        state.settings_draft = Some(state.settings.clone());
    }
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
    let mut effects = crate::integrations::backup_due(state, now_ms);
    effects.extend(tick_reading(state, now_ms));
    effects
}

fn tick_reading(state: &mut State, now_ms: i64) -> Vec<Effect> {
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

/// The chapter after (`forward`) or before `cur` in canonical order, crossing book
/// boundaries. Same witness, no verse. `None` at either end of the canon.
fn step_chapter(cur: &Passage, canon: &dyn Canon, forward: bool) -> Option<Passage> {
    let count = canon.chapter_count(&cur.book)?;
    if forward {
        if cur.chapter < count {
            return Some(Passage::new(&cur.version, &cur.book, cur.chapter + 1, None));
        }
        let next = canon.next_book(&cur.book)?;
        return Some(Passage::new(&cur.version, &next, 1, None));
    }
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

/// Sample sentence for the Voice tab's "Test voice" button.
const TEST_VOICE_SAMPLE: &str = "This is a sample of the selected narrator voice.";

/// Starts synthesis of `verses` with the selected voice. Any narration already
/// running is stopped first, so the new request replaces it.
fn tts_begin(state: &mut State, verses: Vec<Verse>, current: Option<u16>) -> Vec<Effect> {
    let mut effects = Vec::new();
    if state.tts.status != TtsStatus::Idle {
        effects.push(Effect::StopAudio);
    }
    state.tts.status = TtsStatus::Synthesizing;
    state.tts.current_verse = current;
    effects.push(Effect::Synthesize {
        verses,
        voice: state.tts.voice.clone(),
    });
    effects
}

/// Narrates verse `number` of the loaded chapter, and every verse after it when
/// `to_end` is set. An unknown verse (or no loaded chapter) leaves state untouched.
fn tts_restart_at(state: &mut State, number: Option<u16>, to_end: bool) -> Vec<Effect> {
    let Some(number) = number else {
        return vec![];
    };
    let verses: &[Verse] = match &state.chapter {
        Job::Ready(v) => v,
        _ => return vec![],
    };
    let Some(start) = verses.iter().position(|v| v.number == number) else {
        return vec![];
    };
    let end = if to_end { verses.len() } else { start + 1 };
    let slice = verses[start..end].to_vec();
    tts_begin(state, slice, Some(number))
}

fn tts_speak_sample(state: &mut State) -> Vec<Effect> {
    let verse = Verse {
        number: 0,
        text: TEST_VOICE_SAMPLE.to_string(),
    };
    tts_begin(state, vec![verse], None)
}

fn tts_speak_text(state: &mut State, text: &str) -> Vec<Effect> {
    let text = text.trim();
    if text.is_empty() {
        return vec![];
    }
    let verse = Verse {
        number: 0,
        text: text.to_string(),
    };
    tts_begin(state, vec![verse], None)
}

/// Text spoken for a lexicon entry on tap: "lemma: definition", or the definition alone when
/// there is no lemma. Blank definitions are not spoken.
fn definition_speech(entry: &LexiconView) -> Option<String> {
    let definition = entry.definition.trim();
    if definition.is_empty() {
        return None;
    }
    let lemma = entry.lemma.trim();
    Some(if lemma.is_empty() {
        definition.to_string()
    } else {
        format!("{lemma}: {definition}")
    })
}

#[cfg(test)]
mod remote_server_tests {
    #![allow(clippy::expect_used)]
    use super::*;
    use crate::settings::Settings;

    struct DummyCanon;
    impl Canon for DummyCanon {
        fn chapter_count(&self, _book: &str) -> Option<u16> {
            None
        }
        fn next_book(&self, _book: &str) -> Option<String> {
            None
        }
        fn prev_book(&self, _book: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn set_remote_server_updates_settings_and_persists() {
        let mut state = State::default();
        assert!(!state.settings.remote_server_enabled);
        assert!(state.settings.remote_server_url.is_empty());

        let effects = reduce(
            &mut state,
            Action::SetRemoteServer {
                enabled: true,
                url: "http://home-gpu.tailnet.ts.net:8790".to_string(),
            },
            &DummyCanon,
        );
        assert!(state.settings.remote_server_enabled);
        assert_eq!(
            state.settings.remote_server_url,
            "http://home-gpu.tailnet.ts.net:8790"
        );
        assert_eq!(
            effects,
            vec![Effect::PersistSettings(state.settings.clone())]
        );

        let decoded: Settings = serde_json::from_str("{}").expect("default settings json");
        assert!(!decoded.remote_server_enabled);
        assert!(decoded.remote_server_url.is_empty());
    }
}
