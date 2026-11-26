//! The fold: normalized events in, derived aggregates out.
//!
//! [`Derived`] is the complete persisted state. [`Fold`] adds an in-memory [`Index`] that is
//! recomputed from `Derived` on load, so a loaded state and a folded state behave identically.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::achievements::{chapter_count, Rule, ACHIEVEMENTS};
use crate::activity::{ActivityEvent, ActivityKind, ChapterRef, Layer, Location, StudyKind};
use crate::error::InsightsError;
use crate::session::{self, Credit, Cursor};
use crate::streak::Streak;
use crate::time::{local_day, local_hour, Timezone};

/// `(local day, work, chapter, witness)`.
pub type ChapterKey = (i64, String, u16, String);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayCell {
    pub read_ms: u64,
    pub study: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterCell {
    /// Times the chapter was opened.
    pub visits: u32,
    pub read_ms: u64,
    pub layer: Option<Layer>,
    pub language: String,
    pub author: Option<String>,
}

/// The complete derived state. Everything in insights.db round-trips through this.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Derived {
    /// Timestamp of the last folded event.
    pub last_ts: Option<i64>,
    pub cursor: Cursor,
    pub streak: Streak,
    pub days: BTreeMap<i64, DayCell>,
    pub chapters: BTreeMap<ChapterKey, ChapterCell>,
    pub study: BTreeMap<(i64, StudyKind), u32>,
    pub lemmas: BTreeMap<String, u32>,
    /// `(work, chapter, verse)` to the witnesses compared on it.
    pub compare: BTreeMap<(String, u16, u16), BTreeSet<String>>,
    /// Active milliseconds by local hour of day.
    pub hours: [u64; 24],
    pub achievements: BTreeMap<String, i64>,
}

/// Lookups derived from `Derived`, kept in sync during folding.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Index {
    chapters_seen: BTreeSet<(String, u16)>,
    layers: BTreeSet<Layer>,
    witness_languages: BTreeSet<String>,
    study_totals: BTreeMap<StudyKind, u64>,
    max_compared: u64,
}

impl Index {
    fn from_state(state: &Derived) -> Self {
        let mut index = Index::default();
        for (key, cell) in &state.chapters {
            if cell.visits > 0 {
                index.chapters_seen.insert((key.1.clone(), key.2));
                if let Some(layer) = cell.layer {
                    index.layers.insert(layer);
                }
                if !cell.language.is_empty() {
                    index.witness_languages.insert(cell.language.clone());
                }
            }
        }
        for ((_, kind), count) in &state.study {
            let total = index.study_totals.entry(*kind).or_default();
            *total = total.saturating_add(u64::from(*count));
        }
        index.max_compared = state
            .compare
            .values()
            .map(|set| set.len() as u64)
            .max()
            .unwrap_or(0);
        index
    }
}

/// Folds events into [`Derived`] with an in-memory index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fold {
    pub state: Derived,
    index: Index,
}

impl Fold {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_state(state: Derived) -> Self {
        let index = Index::from_state(&state);
        Self { state, index }
    }

    /// Folds one event. Events must arrive in timestamp order.
    pub fn apply(&mut self, event: &ActivityEvent, tz: &dyn Timezone) -> Result<(), InsightsError> {
        if let Some(last) = self.state.last_ts {
            if event.ts_ms < last {
                return Err(InsightsError::OutOfOrder {
                    last,
                    got: event.ts_ms,
                });
            }
        }
        if let Some(credit) = session::step(&mut self.state.cursor, event) {
            self.credit(&credit, tz);
        }
        match &event.kind {
            ActivityKind::Read(view) => self.read(event.ts_ms, view, tz),
            ActivityKind::Study {
                kind,
                lemma,
                at,
                witness,
            } => self.study(
                event.ts_ms,
                *kind,
                lemma.as_deref(),
                at.as_ref(),
                witness.as_deref(),
                tz,
            ),
            ActivityKind::Dwell { .. } | ActivityKind::Idle | ActivityKind::AppBackground => {}
        }
        self.state.last_ts = Some(event.ts_ms);
        self.evaluate_achievements(event.ts_ms);
        Ok(())
    }

    /// Folds events that are already sorted by timestamp.
    pub fn apply_all(
        &mut self,
        events: &[ActivityEvent],
        tz: &dyn Timezone,
    ) -> Result<(), InsightsError> {
        events.iter().try_for_each(|event| self.apply(event, tz))
    }

    fn day_cell(&mut self, day: i64) -> &mut DayCell {
        if !self.state.days.contains_key(&day) {
            self.state.streak.observe(day);
        }
        self.state.days.entry(day).or_default()
    }

    /// Ensures the chapter row exists. New rows take the view's attributes.
    fn chapter_cell(&mut self, day: i64, view: &ChapterRef) -> &mut ChapterCell {
        let key = (day, view.work.clone(), view.chapter, view.witness.clone());
        self.state
            .chapters
            .entry(key)
            .or_insert_with(|| ChapterCell {
                visits: 0,
                read_ms: 0,
                layer: view.layer,
                language: view.language.clone(),
                author: view.author.clone(),
            })
    }

    fn credit(&mut self, credit: &Credit, tz: &dyn Timezone) {
        let day = local_day(tz, credit.start_ms);
        let ms = credit.active_ms;
        let cell = self.day_cell(day);
        cell.read_ms = cell.read_ms.saturating_add(ms);
        let chapter = self.chapter_cell(day, &credit.view);
        chapter.read_ms = chapter.read_ms.saturating_add(ms);
        let hour = local_hour(tz, credit.start_ms);
        if let Some(bucket) = self.state.hours.get_mut(hour) {
            *bucket = bucket.saturating_add(ms);
        }
    }

    fn read(&mut self, ts_ms: i64, view: &ChapterRef, tz: &dyn Timezone) {
        let day = local_day(tz, ts_ms);
        self.day_cell(day);
        let cell = self.chapter_cell(day, view);
        cell.visits = cell.visits.saturating_add(1);
        let layer = cell.layer;
        let language = cell.language.clone();
        if let Some(layer) = layer {
            self.index.layers.insert(layer);
        }
        if !language.is_empty() {
            self.index.witness_languages.insert(language);
        }
        self.index
            .chapters_seen
            .insert((view.work.clone(), view.chapter));
    }

    fn study(
        &mut self,
        ts_ms: i64,
        kind: StudyKind,
        lemma: Option<&str>,
        at: Option<&Location>,
        witness: Option<&str>,
        tz: &dyn Timezone,
    ) {
        let day = local_day(tz, ts_ms);
        let cell = self.day_cell(day);
        cell.study = cell.study.saturating_add(1);
        let count = self.state.study.entry((day, kind)).or_default();
        *count = count.saturating_add(1);
        let total = self.index.study_totals.entry(kind).or_default();
        *total = total.saturating_add(1);
        if let Some(lemma) = lemma {
            let count = self.state.lemmas.entry(lemma.to_owned()).or_default();
            *count = count.saturating_add(1);
        }
        if let (StudyKind::Compare, Some(at), Some(witness)) = (kind, at, witness) {
            if let Some(verse) = at.verse {
                let set = self
                    .state
                    .compare
                    .entry((at.work.clone(), at.chapter, verse))
                    .or_default();
                set.insert(witness.to_owned());
                let size = set.len() as u64;
                self.index.max_compared = self.index.max_compared.max(size);
            }
        }
    }

    fn evaluate_achievements(&mut self, ts_ms: i64) {
        for spec in ACHIEVEMENTS {
            if self.state.achievements.contains_key(spec.id) {
                continue;
            }
            if self.satisfied(spec.rule) {
                self.state.achievements.insert(spec.id.to_owned(), ts_ms);
            }
        }
    }

    fn satisfied(&self, rule: Rule) -> bool {
        match rule {
            Rule::ChaptersRead { n } => self.index.chapters_seen.len() as u64 >= n,
            Rule::ReadAllChapters { work } => chapter_count(work).is_some_and(|total| {
                let seen = self
                    .index
                    .chapters_seen
                    .range((work.to_owned(), 0)..=(work.to_owned(), u16::MAX))
                    .count() as u64;
                seen >= total
            }),
            Rule::ForeignWitness { exclude_languages } => self
                .index
                .witness_languages
                .iter()
                .any(|language| !exclude_languages.contains(&language.as_str())),
            Rule::CompareWitnesses { n } => self.index.max_compared >= n,
            Rule::LayersRead { n } => self.index.layers.len() as u64 >= n,
            Rule::Streak { days } => u64::from(self.state.streak.longest) >= days,
            Rule::StudyActions { kind, n } => {
                self.index.study_totals.get(&kind).copied().unwrap_or(0) >= n
            }
        }
    }
}

/// Folds an already-sorted event list from scratch.
pub fn fold_all(events: &[ActivityEvent], tz: &dyn Timezone) -> Result<Derived, InsightsError> {
    let mut fold = Fold::new();
    fold.apply_all(events, tz)?;
    Ok(fold.state)
}
