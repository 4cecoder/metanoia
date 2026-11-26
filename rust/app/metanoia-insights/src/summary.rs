//! Read-only views over [`Derived`]: rings, trends, mixes, records, recap and the JSON snapshot
//! the UIs consume.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::achievements::ACHIEVEMENTS;
use crate::activity::Layer;
use crate::fold::Derived;
use crate::time::{local_day, week_start, Timezone};

const MS_PER_MINUTE: u64 = 60_000;
const TOP_LEMMAS: usize = 10;

/// User-set daily goals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goals {
    pub read_minutes: u32,
    pub chapters: u32,
    pub study_actions: u32,
}

impl Default for Goals {
    fn default() -> Self {
        Self {
            read_minutes: 20,
            chapters: 3,
            study_actions: 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingKind {
    Read,
    Breadth,
    Depth,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ring {
    pub kind: RingKind,
    /// Whole units for display (minutes, chapters, actions).
    pub value: u64,
    pub goal: u64,
    pub unit: String,
    /// `value / goal`, unbounded (above 1.0 once exceeded). 0.0 when the goal is 0.
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayPoint {
    pub day: i64,
    pub read_min: u64,
    pub chapters: u32,
    pub study: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatCell {
    pub work: String,
    pub chapter: u16,
    pub read_ms: u64,
    pub visits: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixEntry {
    pub key: String,
    pub read_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mixes {
    pub layers: Vec<MixEntry>,
    pub languages: Vec<MixEntry>,
    pub witnesses: Vec<MixEntry>,
    pub authors: Vec<MixEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LemmaCount {
    pub lemma: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreakView {
    pub current: u32,
    pub longest: u32,
    pub grace_available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Records {
    pub best_day_read_ms: u64,
    pub best_day_chapters: u32,
    pub longest_streak: u32,
    pub total_read_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopWork {
    pub work: String,
    /// Witness with the most time in this work this week, if any.
    pub witness: Option<String>,
    pub read_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyRecap {
    /// Monday (local day number) of the recap week.
    pub week_start: i64,
    pub total_read_ms: u64,
    pub works: u32,
    pub top_work: Option<TopWork>,
    /// Works first read this week.
    pub new_works: Vec<String>,
    /// Human summary, e.g. "3 h 12 m across 14 works; most time in Psalms (LXX); new: Ephraem".
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AchievementView {
    pub id: String,
    pub title: String,
    pub earned_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InsightsSummary {
    pub today: i64,
    pub rings: Vec<Ring>,
    /// Last seven local days ending today, oldest first.
    pub week: Vec<DayPoint>,
    pub heatmap: Vec<HeatCell>,
    pub mixes: Mixes,
    pub top_lemmas: Vec<LemmaCount>,
    pub hours: [u64; 24],
    pub streak: StreakView,
    pub records: Records,
    pub recap: WeeklyRecap,
    pub achievements: Vec<AchievementView>,
}

impl InsightsSummary {
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// `3 h 12 m` or `42 m`.
pub fn format_duration(ms: u64) -> String {
    let minutes = ms / MS_PER_MINUTE;
    if minutes >= 60 {
        format!("{} h {} m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} m")
    }
}

/// Per-day, per-chapter heat over all time.
pub fn heatmap(state: &Derived) -> Vec<HeatCell> {
    let mut cells: BTreeMap<(String, u16), (u64, u32)> = BTreeMap::new();
    for ((_, work, chapter, _), cell) in &state.chapters {
        let entry = cells.entry((work.clone(), *chapter)).or_default();
        entry.0 = entry.0.saturating_add(cell.read_ms);
        entry.1 = entry.1.saturating_add(cell.visits);
    }
    cells
        .into_iter()
        .map(|((work, chapter), (read_ms, visits))| HeatCell {
            work,
            chapter,
            read_ms,
            visits,
        })
        .collect()
}

/// Layer, language, witness and author mixes by active time.
pub fn mixes(state: &Derived) -> Mixes {
    let mut layers: BTreeMap<String, u64> = BTreeMap::new();
    let mut languages: BTreeMap<String, u64> = BTreeMap::new();
    let mut witnesses: BTreeMap<String, u64> = BTreeMap::new();
    let mut authors: BTreeMap<String, u64> = BTreeMap::new();
    for ((_, _, _, witness), cell) in &state.chapters {
        let layer = cell.layer.map_or("unknown", Layer::key);
        add(&mut layers, layer.to_owned(), cell.read_ms);
        if !cell.language.is_empty() {
            add(&mut languages, cell.language.clone(), cell.read_ms);
        }
        if !witness.is_empty() {
            add(&mut witnesses, witness.clone(), cell.read_ms);
        }
        if let Some(author) = &cell.author {
            add(&mut authors, author.clone(), cell.read_ms);
        }
    }
    Mixes {
        layers: sorted(layers),
        languages: sorted(languages),
        witnesses: sorted(witnesses),
        authors: sorted(authors),
    }
}

fn add(map: &mut BTreeMap<String, u64>, key: String, ms: u64) {
    let entry = map.entry(key).or_default();
    *entry = entry.saturating_add(ms);
}

fn sorted(map: BTreeMap<String, u64>) -> Vec<MixEntry> {
    let mut entries: Vec<MixEntry> = map
        .into_iter()
        .map(|(key, read_ms)| MixEntry { key, read_ms })
        .collect();
    entries.sort_by(|a, b| b.read_ms.cmp(&a.read_ms).then_with(|| a.key.cmp(&b.key)));
    entries
}

/// Distinct chapters read on each local day.
fn chapters_by_day(state: &Derived) -> BTreeMap<i64, BTreeSet<(String, u16)>> {
    let mut by_day: BTreeMap<i64, BTreeSet<(String, u16)>> = BTreeMap::new();
    for ((day, work, chapter, _), cell) in &state.chapters {
        if cell.visits > 0 {
            by_day
                .entry(*day)
                .or_default()
                .insert((work.clone(), *chapter));
        }
    }
    by_day
}

/// Builds the weekly recap for the Monday-based week containing `today`.
pub fn recap(state: &Derived, today: i64) -> WeeklyRecap {
    let start = week_start(today);
    let end = start + 6;
    let in_week = |day: i64| (start..=end).contains(&day);

    let total_read_ms = state
        .days
        .range(start..=end)
        .fold(0u64, |acc, (_, cell)| acc.saturating_add(cell.read_ms));

    let mut first_seen: BTreeMap<String, i64> = BTreeMap::new();
    let mut work_ms: BTreeMap<String, (u64, BTreeMap<String, u64>)> = BTreeMap::new();
    let mut works_this_week: BTreeSet<String> = BTreeSet::new();
    for ((day, work, _, witness), cell) in &state.chapters {
        if cell.visits > 0 {
            let first = first_seen.entry(work.clone()).or_insert(*day);
            *first = (*first).min(*day);
        }
        if in_week(*day) {
            if cell.visits > 0 {
                works_this_week.insert(work.clone());
            }
            let (total, by_witness) = work_ms.entry(work.clone()).or_default();
            *total = total.saturating_add(cell.read_ms);
            let w = by_witness.entry(witness.clone()).or_default();
            *w = w.saturating_add(cell.read_ms);
        }
    }

    let mut top: Option<TopWork> = None;
    for (work, (total, by_witness)) in &work_ms {
        if top.as_ref().is_none_or(|best| *total > best.read_ms) && *total > 0 {
            let witness = by_witness
                .iter()
                .filter(|(name, _)| !name.is_empty())
                .max_by_key(|(_, ms)| **ms)
                .map(|(name, _)| name.clone());
            top = Some(TopWork {
                work: work.clone(),
                witness,
                read_ms: *total,
            });
        }
    }

    let new_works: Vec<String> = first_seen
        .iter()
        .filter(|(_, first)| in_week(**first))
        .map(|(work, _)| work.clone())
        .collect();

    let works = works_this_week.len() as u32;
    let summary = recap_text(total_read_ms, works, top.as_ref(), &new_works);
    WeeklyRecap {
        week_start: start,
        total_read_ms,
        works,
        top_work: top,
        new_works,
        summary,
    }
}

fn recap_text(total_ms: u64, works: u32, top: Option<&TopWork>, new_works: &[String]) -> String {
    if works == 0 && total_ms == 0 {
        return "No reading this week yet".to_owned();
    }
    let plural = if works == 1 { "" } else { "s" };
    let mut text = format!("{} across {works} work{plural}", format_duration(total_ms));
    if let Some(top) = top {
        text.push_str(&format!("; most time in {}", top.work));
        if let Some(witness) = &top.witness {
            text.push_str(&format!(" ({witness})"));
        }
    }
    if !new_works.is_empty() {
        let names: Vec<&str> = new_works.iter().take(3).map(String::as_str).collect();
        text.push_str(&format!("; new: {}", names.join(", ")));
    }
    text
}

/// Full UI snapshot as of `now_ms` in the injected timezone.
pub fn summarize(
    state: &Derived,
    goals: &Goals,
    now_ms: i64,
    tz: &dyn Timezone,
) -> InsightsSummary {
    let today = local_day(tz, now_ms);
    let today_cell = state.days.get(&today).copied().unwrap_or_default();
    let today_chapters = chapters_by_day(state)
        .get(&today)
        .map_or(0, |set| set.len() as u64);
    let today_study = u64::from(today_cell.study);

    let rings = vec![
        ring(
            RingKind::Read,
            today_cell.read_ms as f64 / MS_PER_MINUTE as f64,
            u64::from(goals.read_minutes),
            "min".to_owned(),
        ),
        ring(
            RingKind::Breadth,
            today_chapters as f64,
            u64::from(goals.chapters),
            "chapters".to_owned(),
        ),
        ring(
            RingKind::Depth,
            today_study as f64,
            u64::from(goals.study_actions),
            "actions".to_owned(),
        ),
    ];

    let by_day = chapters_by_day(state);
    let week = (0..7)
        .map(|offset| {
            let day = today - 6 + offset;
            let cell = state.days.get(&day).copied().unwrap_or_default();
            DayPoint {
                day,
                read_min: cell.read_ms / MS_PER_MINUTE,
                chapters: by_day.get(&day).map_or(0, |set| set.len() as u32),
                study: cell.study,
            }
        })
        .collect();

    let mut top_lemmas: Vec<LemmaCount> = state
        .lemmas
        .iter()
        .map(|(lemma, count)| LemmaCount {
            lemma: lemma.clone(),
            count: *count,
        })
        .collect();
    top_lemmas.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.lemma.cmp(&b.lemma)));
    top_lemmas.truncate(TOP_LEMMAS);

    let streak = StreakView {
        current: state.streak.current(today),
        longest: state.streak.longest,
        grace_available: state.streak.grace_available(today),
    };

    let records = Records {
        best_day_read_ms: state.days.values().map(|c| c.read_ms).max().unwrap_or(0),
        best_day_chapters: by_day
            .values()
            .map(|set| set.len() as u32)
            .max()
            .unwrap_or(0),
        longest_streak: state.streak.longest,
        total_read_ms: state
            .days
            .values()
            .fold(0u64, |acc, c| acc.saturating_add(c.read_ms)),
    };

    let achievements = ACHIEVEMENTS
        .iter()
        .map(|spec| AchievementView {
            id: spec.id.to_owned(),
            title: spec.title.to_owned(),
            earned_ms: state.achievements.get(spec.id).copied(),
        })
        .collect();

    InsightsSummary {
        today,
        rings,
        week,
        heatmap: heatmap(state),
        mixes: mixes(state),
        top_lemmas,
        hours: state.hours,
        streak,
        records,
        recap: recap(state, today),
        achievements,
    }
}

fn ring(kind: RingKind, value: f64, goal: u64, unit: String) -> Ring {
    let progress = if goal == 0 { 0.0 } else { value / goal as f64 };
    Ring {
        kind,
        value: value.floor() as u64,
        goal,
        unit,
        progress,
    }
}
