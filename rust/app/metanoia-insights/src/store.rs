//! insights.db: a derived, rebuildable SQLite store. Only `goals` is user data; everything else
//! is recomputed from the event journal.
//!
//! Writes replace the derived tables in one transaction. That keeps the store exactly equal to
//! the fold, at the cost of rewriting the derived rows on each incremental apply. The tables are
//! small (one row per chapter per day, plus per-study-kind counts), so this is acceptable.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::de::DeserializeOwned;

use crate::activity::{ActivityEvent, Layer, StudyKind};
use crate::error::InsightsError;
use crate::fold::{fold_all, ChapterCell, ChapterKey, DayCell, Derived, Fold};
use crate::session::Cursor;
use crate::streak::Streak;
use crate::summary::{heatmap, mixes, summarize, Goals, InsightsSummary};
use crate::time::Timezone;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS goals (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    read_minutes INTEGER NOT NULL,
    chapters INTEGER NOT NULL,
    study_actions INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS daily (
    day INTEGER PRIMARY KEY,
    read_ms INTEGER NOT NULL,
    study INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS day_chapter (
    day INTEGER NOT NULL,
    work TEXT NOT NULL,
    chapter INTEGER NOT NULL,
    witness TEXT NOT NULL,
    visits INTEGER NOT NULL,
    read_ms INTEGER NOT NULL,
    layer TEXT,
    language TEXT NOT NULL,
    author TEXT,
    PRIMARY KEY (day, work, chapter, witness)
);
CREATE TABLE IF NOT EXISTS day_study (
    day INTEGER NOT NULL,
    kind TEXT NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY (day, kind)
);
CREATE TABLE IF NOT EXISTS lemma (lemma TEXT PRIMARY KEY, count INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS compare (
    work TEXT NOT NULL,
    chapter INTEGER NOT NULL,
    verse INTEGER NOT NULL,
    witness TEXT NOT NULL,
    PRIMARY KEY (work, chapter, verse, witness)
);
CREATE TABLE IF NOT EXISTS hour (hour INTEGER PRIMARY KEY, read_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS achievement (id TEXT PRIMARY KEY, awarded_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS heat (
    work TEXT NOT NULL,
    chapter INTEGER NOT NULL,
    read_ms INTEGER NOT NULL,
    visits INTEGER NOT NULL,
    PRIMARY KEY (work, chapter)
);
CREATE TABLE IF NOT EXISTS mix (kind TEXT NOT NULL, key TEXT NOT NULL, read_ms INTEGER NOT NULL, PRIMARY KEY (kind, key));
";

/// Derived tables that `save` rewrites. `goals` is deliberately absent.
const DERIVED_TABLES: [&str; 10] = [
    "meta",
    "daily",
    "day_chapter",
    "day_study",
    "lemma",
    "compare",
    "hour",
    "achievement",
    "heat",
    "mix",
];

#[derive(Debug)]
pub struct InsightsDb {
    conn: Connection,
}

impl InsightsDb {
    pub fn open(path: &Path) -> Result<Self, InsightsError> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self, InsightsError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, InsightsError> {
        conn.execute_batch(SCHEMA)?;
        let defaults = Goals::default();
        conn.execute(
            "INSERT OR IGNORE INTO goals (id, read_minutes, chapters, study_actions) VALUES (1, ?1, ?2, ?3)",
            params![
                i64::from(defaults.read_minutes),
                i64::from(defaults.chapters),
                i64::from(defaults.study_actions)
            ],
        )?;
        Ok(Self { conn })
    }

    pub fn goals(&self) -> Result<Goals, InsightsError> {
        let goals = self.conn.query_row(
            "SELECT read_minutes, chapters, study_actions FROM goals WHERE id = 1",
            [],
            |row| {
                Ok(Goals {
                    read_minutes: u32::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                    chapters: u32::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    study_actions: u32::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                })
            },
        )?;
        Ok(goals)
    }

    pub fn set_goals(&self, goals: &Goals) -> Result<(), InsightsError> {
        self.conn.execute(
            "UPDATE goals SET read_minutes = ?1, chapters = ?2, study_actions = ?3 WHERE id = 1",
            params![
                i64::from(goals.read_minutes),
                i64::from(goals.chapters),
                i64::from(goals.study_actions)
            ],
        )?;
        Ok(())
    }

    /// The stored derived state.
    pub fn state(&self) -> Result<Derived, InsightsError> {
        load(&self.conn)
    }

    /// Timestamp of the last folded event, for `journal_since` high-water queries.
    pub fn high_water_ts(&self) -> Result<Option<i64>, InsightsError> {
        Ok(self.state()?.last_ts)
    }

    /// Discards the derived state and folds every event, sorted by timestamp.
    pub fn rebuild(
        &mut self,
        events: &[ActivityEvent],
        tz: &dyn Timezone,
    ) -> Result<(), InsightsError> {
        let mut sorted = events.to_vec();
        sorted.sort_by_key(|event| event.ts_ms);
        let state = fold_all(&sorted, tz)?;
        let tx = self.conn.transaction()?;
        save(&tx, &state)?;
        tx.commit()?;
        Ok(())
    }

    /// Folds events newer than the stored state. Events must be at or after the high-water
    /// mark, so pass only what the journal holds after it. An earlier event is an error.
    pub fn apply_incremental(
        &mut self,
        events: &[ActivityEvent],
        tz: &dyn Timezone,
    ) -> Result<(), InsightsError> {
        let mut fold = Fold::from_state(load(&self.conn)?);
        fold.apply_all(events, tz)?;
        let tx = self.conn.transaction()?;
        save(&tx, &fold.state)?;
        tx.commit()?;
        Ok(())
    }

    /// UI snapshot as of `now_ms`, in the injected timezone.
    pub fn summary(
        &self,
        now_ms: i64,
        tz: &dyn Timezone,
    ) -> Result<InsightsSummary, InsightsError> {
        let goals = self.goals()?;
        Ok(summarize(&self.state()?, &goals, now_ms, tz))
    }
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn to_u32(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn to_u16(value: i64) -> u16 {
    u16::try_from(value).unwrap_or(0)
}

fn save(tx: &Transaction<'_>, state: &Derived) -> Result<(), InsightsError> {
    for table in DERIVED_TABLES {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
    }

    put_meta(tx, "last_ts", &serde_json::to_string(&state.last_ts)?)?;
    put_meta(tx, "cursor", &serde_json::to_string(&state.cursor)?)?;
    put_meta(tx, "streak", &serde_json::to_string(&state.streak)?)?;

    for (day, cell) in &state.days {
        tx.execute(
            "INSERT INTO daily (day, read_ms, study) VALUES (?1, ?2, ?3)",
            params![day, to_i64(cell.read_ms), i64::from(cell.study)],
        )?;
    }
    for ((day, work, chapter, witness), cell) in &state.chapters {
        tx.execute(
            "INSERT INTO day_chapter (day, work, chapter, witness, visits, read_ms, layer, language, author)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                day,
                work,
                i64::from(*chapter),
                witness,
                i64::from(cell.visits),
                to_i64(cell.read_ms),
                cell.layer.map(Layer::key),
                cell.language,
                cell.author
            ],
        )?;
    }
    for ((day, kind), count) in &state.study {
        tx.execute(
            "INSERT INTO day_study (day, kind, count) VALUES (?1, ?2, ?3)",
            params![day, kind.key(), i64::from(*count)],
        )?;
    }
    for (lemma, count) in &state.lemmas {
        tx.execute(
            "INSERT INTO lemma (lemma, count) VALUES (?1, ?2)",
            params![lemma, i64::from(*count)],
        )?;
    }
    for ((work, chapter, verse), witnesses) in &state.compare {
        for witness in witnesses {
            tx.execute(
                "INSERT INTO compare (work, chapter, verse, witness) VALUES (?1, ?2, ?3, ?4)",
                params![work, i64::from(*chapter), i64::from(*verse), witness],
            )?;
        }
    }
    for (hour, ms) in state.hours.iter().enumerate() {
        tx.execute(
            "INSERT INTO hour (hour, read_ms) VALUES (?1, ?2)",
            params![hour as i64, to_i64(*ms)],
        )?;
    }
    for (id, awarded) in &state.achievements {
        tx.execute(
            "INSERT INTO achievement (id, awarded_ms) VALUES (?1, ?2)",
            params![id, awarded],
        )?;
    }

    // Projections for SQL inspection and the UIs. Computed from the same state, never read back.
    for cell in heatmap(state) {
        tx.execute(
            "INSERT INTO heat (work, chapter, read_ms, visits) VALUES (?1, ?2, ?3, ?4)",
            params![
                cell.work,
                i64::from(cell.chapter),
                to_i64(cell.read_ms),
                i64::from(cell.visits)
            ],
        )?;
    }
    let mix = mixes(state);
    for (kind, entries) in [
        ("layer", &mix.layers),
        ("language", &mix.languages),
        ("witness", &mix.witnesses),
        ("author", &mix.authors),
    ] {
        for entry in entries {
            tx.execute(
                "INSERT INTO mix (kind, key, read_ms) VALUES (?1, ?2, ?3)",
                params![kind, entry.key, to_i64(entry.read_ms)],
            )?;
        }
    }
    Ok(())
}

fn put_meta(tx: &Transaction<'_>, key: &str, value: &str) -> Result<(), InsightsError> {
    tx.execute(
        "INSERT INTO meta (k, v) VALUES (?1, ?2)",
        params![key, value],
    )?;
    Ok(())
}

fn get_meta<T: DeserializeOwned + Default>(
    conn: &Connection,
    key: &str,
) -> Result<T, InsightsError> {
    let stored: Option<String> = conn
        .query_row("SELECT v FROM meta WHERE k = ?1", params![key], |row| {
            row.get(0)
        })
        .optional()?;
    match stored {
        Some(text) => Ok(serde_json::from_str(&text)?),
        None => Ok(T::default()),
    }
}

fn load(conn: &Connection) -> Result<Derived, InsightsError> {
    let mut state = Derived {
        last_ts: get_meta::<Option<i64>>(conn, "last_ts")?,
        cursor: get_meta::<Cursor>(conn, "cursor")?,
        streak: get_meta::<Streak>(conn, "streak")?,
        ..Derived::default()
    };

    let mut stmt = conn.prepare("SELECT day, read_ms, study FROM daily")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (day, read_ms, study) = row?;
        state.days.insert(
            day,
            DayCell {
                read_ms: to_u64(read_ms),
                study: to_u32(study),
            },
        );
    }

    let mut stmt = conn.prepare(
        "SELECT day, work, chapter, witness, visits, read_ms, layer, language, author FROM day_chapter",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, Option<String>>(8)?,
        ))
    })?;
    for row in rows {
        let (day, work, chapter, witness, visits, read_ms, layer, language, author) = row?;
        let key: ChapterKey = (day, work, to_u16(chapter), witness);
        state.chapters.insert(
            key,
            ChapterCell {
                visits: to_u32(visits),
                read_ms: to_u64(read_ms),
                layer: layer.as_deref().and_then(Layer::parse),
                language,
                author,
            },
        );
    }

    let mut stmt = conn.prepare("SELECT day, kind, count FROM day_study")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (day, kind, count) = row?;
        if let Some(kind) = StudyKind::parse(&kind) {
            state.study.insert((day, kind), to_u32(count));
        }
    }

    let mut stmt = conn.prepare("SELECT lemma, count FROM lemma")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (lemma, count) = row?;
        state.lemmas.insert(lemma, to_u32(count));
    }

    let mut stmt = conn.prepare("SELECT work, chapter, verse, witness FROM compare")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let mut compare: BTreeMap<(String, u16, u16), std::collections::BTreeSet<String>> =
        BTreeMap::new();
    for row in rows {
        let (work, chapter, verse, witness) = row?;
        compare
            .entry((work, to_u16(chapter), to_u16(verse)))
            .or_default()
            .insert(witness);
    }
    state.compare = compare;

    let mut stmt = conn.prepare("SELECT hour, read_ms FROM hour")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
    for row in rows {
        let (hour, ms) = row?;
        if let Some(slot) = usize::try_from(hour)
            .ok()
            .and_then(|h| state.hours.get_mut(h))
        {
            *slot = to_u64(ms);
        }
    }

    let mut stmt = conn.prepare("SELECT id, awarded_ms FROM achievement")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (id, awarded) = row?;
        state.achievements.insert(id, awarded);
    }

    Ok(state)
}
