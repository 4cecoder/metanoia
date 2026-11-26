//! Active-time sessionizer.
//!
//! Each event credits the interval since the previous event to the chapter being read:
//! - an ordinary event credits the gap, which is the reader's own elapsed time;
//! - a `Dwell` event credits its reported `ms` instead of the gap (no double counting), capped
//!   at [`DWELL_CAP_MS`];
//! - a gap over [`IDLE_GAP_MS`], or an `Idle` / `AppBackground` event, ends the span. The
//!   trailing interval is trimmed to at most [`IDLE_GAP_MS`], and the next event starts fresh.
//!
//! Consequence for the runtime: a reading session with no events for more than 2 minutes is
//! counted only up to 2 minutes, so it must emit `active_dwell` heartbeats while reading.

use serde::{Deserialize, Serialize};

use crate::activity::{ActivityEvent, ActivityKind, ChapterRef};

/// A gap longer than this ends the active span.
pub const IDLE_GAP_MS: i64 = 2 * 60 * 1000;
/// Largest single credited interval.
pub const DWELL_CAP_MS: i64 = 10 * 60 * 1000;

/// Sessionizer state carried between events (persisted by the store).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Timestamp of the last event in the current span. `None` after a boundary.
    pub prev_ts: Option<i64>,
    /// Chapter that active time is credited to.
    pub view: Option<ChapterRef>,
}

/// Active time credited to one chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    pub start_ms: i64,
    pub active_ms: u64,
    pub view: ChapterRef,
}

/// Advances the cursor over one event and returns the time it earned, if any.
pub fn step(cursor: &mut Cursor, event: &ActivityEvent) -> Option<Credit> {
    let boundary = matches!(event.kind, ActivityKind::Idle | ActivityKind::AppBackground);
    let mut broke = boundary;
    let mut credit = None;

    if let Some(prev) = cursor.prev_ts.filter(|prev| event.ts_ms >= *prev) {
        let gap = event.ts_ms.saturating_sub(prev);
        broke |= gap > IDLE_GAP_MS;
        let raw = match &event.kind {
            ActivityKind::Dwell { ms } => i64::try_from(*ms).unwrap_or(i64::MAX),
            _ => gap,
        };
        let mut ms = raw.min(DWELL_CAP_MS);
        if broke {
            ms = ms.min(IDLE_GAP_MS);
        }
        if ms > 0 {
            credit = cursor.view.clone().map(|view| Credit {
                start_ms: prev,
                active_ms: u64::try_from(ms).unwrap_or(0),
                view,
            });
        }
    }

    if broke {
        cursor.view = None;
    }
    if let ActivityKind::Read(view) = &event.kind {
        cursor.view = Some(view.clone());
    }
    cursor.prev_ts = if boundary { None } else { Some(event.ts_ms) };
    credit
}
