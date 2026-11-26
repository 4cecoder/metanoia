//! Day streaks with one grace day per seven days.
//!
//! A single missed day between two active days is bridged by the grace day, if no grace was
//! used within the last seven days. The bridged day counts toward the streak.

use serde::{Deserialize, Serialize};

/// Minimum distance between two grace days.
pub const GRACE_PERIOD_DAYS: i64 = 7;

/// Forward-pass streak state. `observe` must be fed local days in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Streak {
    /// Length of the run that ends at `last_day`.
    pub run: u32,
    pub last_day: Option<i64>,
    /// Longest run seen so far.
    pub longest: u32,
    /// Day that was bridged by the most recent grace.
    pub last_grace: Option<i64>,
}

impl Streak {
    /// Records an active local day. Days not after the last observed day are ignored.
    pub fn observe(&mut self, day: i64) {
        let Some(last) = self.last_day else {
            self.run = 1;
            self.last_day = Some(day);
            self.longest = self.longest.max(1);
            return;
        };
        if day <= last {
            return;
        }
        let grace_ok = self
            .last_grace
            .is_none_or(|grace| day - grace >= GRACE_PERIOD_DAYS);
        self.run = match day - last {
            1 => self.run.saturating_add(1),
            2 if grace_ok => {
                self.last_grace = Some(day - 1);
                self.run.saturating_add(2)
            }
            _ => 1,
        };
        self.last_day = Some(day);
        self.longest = self.longest.max(self.run);
    }

    /// Streak alive as of `today`: the run continues if today or yesterday is active.
    pub fn current(&self, today: i64) -> u32 {
        match self.last_day {
            Some(last) if today - last <= 1 => self.run,
            _ => 0,
        }
    }

    /// Whether a missed day could be bridged today.
    pub fn grace_available(&self, today: i64) -> bool {
        self.last_grace
            .is_none_or(|grace| today - grace >= GRACE_PERIOD_DAYS)
    }
}
