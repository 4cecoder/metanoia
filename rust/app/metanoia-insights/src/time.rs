//! Local-time helpers. The caller injects the timezone; nothing reads the wall clock.

use serde::{Deserialize, Serialize};

pub const HOUR_MS: i64 = 60 * 60 * 1000;
pub const DAY_MS: i64 = 24 * HOUR_MS;

/// Maps a UTC instant to the UTC offset in effect at that instant. Asking per instant keeps DST
/// transitions correct: each event is bucketed with the offset that applied when it happened.
pub trait Timezone {
    fn offset_ms(&self, utc_ms: i64) -> i64;
}

/// A constant offset (no DST).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedOffset {
    pub ms: i64,
}

impl Timezone for FixedOffset {
    fn offset_ms(&self, _utc_ms: i64) -> i64 {
        self.ms
    }
}

/// A piecewise-constant offset schedule, e.g. built from a platform timezone database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffsetSchedule {
    /// Sorted `(utc_from_ms, offset_ms)`; the first entry starts at `i64::MIN`.
    changes: Vec<(i64, i64)>,
}

impl OffsetSchedule {
    /// `initial_ms` applies until the first change. Each change is `(utc_from_ms, offset_ms)`.
    pub fn new(initial_ms: i64, changes: impl IntoIterator<Item = (i64, i64)>) -> Self {
        let mut rest: Vec<(i64, i64)> = changes.into_iter().collect();
        rest.sort_by_key(|c| c.0);
        let mut all = Vec::with_capacity(rest.len() + 1);
        all.push((i64::MIN, initial_ms));
        all.extend(rest);
        Self { changes: all }
    }
}

impl Timezone for OffsetSchedule {
    fn offset_ms(&self, utc_ms: i64) -> i64 {
        let idx = self.changes.partition_point(|(from, _)| *from <= utc_ms);
        self.changes.get(idx.saturating_sub(1)).map_or(0, |c| c.1)
    }
}

/// Local calendar day number (days since 1970-01-01 in local time).
pub fn local_day(tz: &dyn Timezone, utc_ms: i64) -> i64 {
    utc_ms
        .saturating_add(tz.offset_ms(utc_ms))
        .div_euclid(DAY_MS)
}

/// Local hour of day, `0..=23`.
pub fn local_hour(tz: &dyn Timezone, utc_ms: i64) -> usize {
    let local = utc_ms
        .saturating_add(tz.offset_ms(utc_ms))
        .rem_euclid(DAY_MS);
    usize::try_from(local / HOUR_MS).unwrap_or(0)
}

/// First day (Monday) of the Monday-based week containing `day`.
pub fn week_start(day: i64) -> i64 {
    // 1970-01-01 was a Thursday, index 3 when Monday is 0.
    day - (day + 3).rem_euclid(7)
}
