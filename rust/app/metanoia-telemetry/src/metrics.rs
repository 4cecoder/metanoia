use crate::event::Event;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};

/// Newest samples kept per event name. Bounds memory; the rolling window is
/// computed over these.
const MAX_SAMPLES_PER_NAME: usize = 1024;

#[derive(Debug, Default)]
pub(crate) struct Metrics {
    names: BTreeMap<String, NameStats>,
    journal_errors: u64,
}

#[derive(Debug, Default)]
struct NameStats {
    count: u64,
    errors: u64,
    /// (ts_ms, dur_ms) for recent events, oldest first.
    samples: VecDeque<(u64, Option<f64>)>,
}

/// Point-in-time view of the metrics, served by the `metrics` control command.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MetricsSnapshot {
    pub window_ms: u64,
    pub journal_errors: u64,
    pub names: BTreeMap<String, NameMetrics>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NameMetrics {
    /// Lifetime count of events with this name.
    pub count: u64,
    /// Lifetime count of events with `ok == Some(false)`.
    pub errors: u64,
    /// Events inside the rolling window.
    pub window_count: u64,
    /// Nearest-rank percentiles of `dur_ms` inside the window.
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
}

impl Metrics {
    pub(crate) fn observe(&mut self, event: &Event) {
        let stats = self.names.entry(event.name.clone()).or_default();
        stats.count = stats.count.saturating_add(1);
        if event.ok == Some(false) {
            stats.errors = stats.errors.saturating_add(1);
        }
        if stats.samples.len() >= MAX_SAMPLES_PER_NAME {
            stats.samples.pop_front();
        }
        stats.samples.push_back((event.ts_ms, event.dur_ms));
    }

    pub(crate) fn journal_error(&mut self) {
        self.journal_errors = self.journal_errors.saturating_add(1);
    }

    pub(crate) fn snapshot(&self, now_ms: u64, window_ms: u64) -> MetricsSnapshot {
        let cutoff = now_ms.saturating_sub(window_ms);
        let names = self
            .names
            .iter()
            .map(|(name, stats)| {
                let in_window = || stats.samples.iter().filter(|(ts, _)| *ts >= cutoff);
                let mut durs: Vec<f64> = in_window().filter_map(|(_, d)| *d).collect();
                durs.sort_by(f64::total_cmp);
                let metrics = NameMetrics {
                    count: stats.count,
                    errors: stats.errors,
                    window_count: u64::try_from(in_window().count()).unwrap_or(u64::MAX),
                    p50_ms: percentile(&durs, 50.0),
                    p95_ms: percentile(&durs, 95.0),
                };
                (name.clone(), metrics)
            })
            .collect();
        MetricsSnapshot {
            window_ms,
            journal_errors: self.journal_errors,
            names,
        }
    }
}

/// Nearest-rank percentile of an ascending slice.
pub(crate) fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let index = rank.clamp(1, sorted.len()) - 1;
    sorted.get(index).copied()
}
