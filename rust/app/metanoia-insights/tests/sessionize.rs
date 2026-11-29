#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{ActivityEvent, ActivityKind, ChapterRef, StudyKind};
use metanoia_insights::session::{step, Cursor, DWELL_CAP_MS, IDLE_GAP_MS};

const MIN: i64 = 60_000;

fn chapter() -> ChapterRef {
    ChapterRef {
        work: "Psalms".into(),
        chapter: 23,
        witness: "LXX".into(),
        layer: None,
        language: "grc".into(),
        author: None,
    }
}

fn read(ts: i64) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Read(chapter()))
}

fn dwell(ts: i64, ms: u64) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Dwell { ms })
}

fn idle(ts: i64) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Idle)
}

fn study(ts: i64) -> ActivityEvent {
    ActivityEvent::new(
        ts,
        ActivityKind::Study {
            kind: StudyKind::Lexicon,
            lemma: None,
            at: None,
            witness: None,
        },
    )
}

/// Total active ms credited over a stream, folded through the sessionizer.
fn credited(events: &[ActivityEvent]) -> u64 {
    let mut cursor = Cursor::default();
    events
        .iter()
        .filter_map(|event| step(&mut cursor, event))
        .map(|credit| credit.active_ms)
        .sum()
}

#[test]
fn idle_trims_the_trailing_gap_to_the_idle_gap() {
    // 30 s of reading, then silence until an idle record 10 minutes later.
    let events = [read(0), read(30_000), idle(30_000 + 10 * MIN)];
    assert_eq!(credited(&events), 30_000 + IDLE_GAP_MS as u64);
}

#[test]
fn a_gap_exactly_at_the_threshold_counts_in_full() {
    let events = [read(0), read(IDLE_GAP_MS)];
    assert_eq!(credited(&events), IDLE_GAP_MS as u64);
}

#[test]
fn a_gap_over_the_threshold_ends_the_span() {
    // 2 min credited in full, then a 5 min gap ends the span and trims to 2 min.
    let events = [read(0), read(IDLE_GAP_MS), read(IDLE_GAP_MS + 5 * MIN)];
    assert_eq!(credited(&events), 2 * IDLE_GAP_MS as u64);
}

#[test]
fn dwell_replaces_the_gap_instead_of_adding_to_it() {
    // The gap is 60 s, but the runtime reports 45 s of active time for it.
    let events = [read(0), dwell(60_000, 45_000)];
    assert_eq!(credited(&events), 45_000);
}

#[test]
fn a_single_dwell_is_capped_at_ten_minutes() {
    let events = [read(0), dwell(60_000, 3_600_000)];
    assert_eq!(credited(&events), DWELL_CAP_MS as u64);
}

#[test]
fn app_background_ends_the_span() {
    let events = [
        read(0),
        ActivityEvent::new(60_000, ActivityKind::AppBackground),
        read(61_000),
    ];
    // Only the 60 s before backgrounding counts; the read after it starts a fresh span.
    assert_eq!(credited(&events), 60_000);
}

#[test]
fn reading_resumes_after_an_idle_boundary() {
    let events = [
        read(0),
        idle(60_000),
        read(10 * MIN),
        read(10 * MIN + 60_000),
    ];
    assert_eq!(credited(&events), 120_000);
}

#[test]
fn study_before_any_read_earns_no_time() {
    assert_eq!(credited(&[study(0), study(60_000)]), 0);
}

#[test]
fn study_after_a_read_credits_the_gap_to_the_chapter() {
    assert_eq!(credited(&[read(0), study(60_000)]), 60_000);
}

#[test]
fn out_of_order_events_earn_nothing() {
    assert_eq!(credited(&[read(100_000), read(50_000)]), 0);
}
