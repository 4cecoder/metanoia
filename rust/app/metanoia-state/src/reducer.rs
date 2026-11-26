use crate::action::{Action, Effect};
use crate::model::{Job, Panel, Passage, State, TtsStatus, Verse};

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
        Action::SelectVerse { number } => {
            if !state.selection.remove(&number) {
                state.selection.insert(number);
            }
            vec![]
        }
        Action::ClearSelection => {
            state.selection.clear();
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
            state.settings.apply(&patch);
            state.tts.voice = state.settings.selected_voice.clone();
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Action::TogglePanel { panel } => {
            let slot = match panel {
                Panel::Interlinear => &mut state.panels.interlinear,
                Panel::Lexicon => &mut state.panels.lexicon,
                Panel::Notes => &mut state.panels.notes,
            };
            *slot = !*slot;
            vec![]
        }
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
    effects.push(Effect::LoadChapter(passage));
    effects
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
