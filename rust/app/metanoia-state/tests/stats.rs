#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Stats tab reducer: reset history clears the user data and reloads the summary.

use metanoia_state::{reduce, Action, Canon, Effect, Job, State, StatsSummary};

struct NoBooks;

impl Canon for NoBooks {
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
fn reset_history_clears_reading_data_then_reloads_stats() {
    let mut s = State {
        stats: Job::Ready(StatsSummary {
            total_reads: 7,
            ..StatsSummary::default()
        }),
        ..State::default()
    };
    let effects = reduce(&mut s, Action::ResetHistory, &NoBooks);
    assert_eq!(
        effects,
        vec![Effect::ClearReadingHistory, Effect::LoadStats]
    );
    assert_eq!(s.stats, Job::Loading);
}

#[test]
fn stats_summary_carries_week_habits_and_library_counts() {
    let summary = StatsSummary::default();
    assert_eq!(summary.week_reads, [0; 7]);
    assert_eq!(summary.habits.weekday_reads, [0; 7]);
    assert_eq!(summary.habits.hour_reads, [0; 24]);
    assert_eq!(summary.library.bookmarks, 0);
}
