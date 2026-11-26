#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{ActivityEvent, ActivityKind, ChapterRef, Layer};
use metanoia_insights::fold::fold_all;
use metanoia_insights::summary::{format_duration, heatmap, recap, summarize, Goals, RingKind};
use metanoia_insights::time::{FixedOffset, DAY_MS, HOUR_MS};

const TZ: FixedOffset = FixedOffset { ms: 0 };
const MIN: i64 = 60_000;

fn psalm_23_lxx() -> ChapterRef {
    ChapterRef {
        work: "Psalms".into(),
        chapter: 23,
        witness: "LXX".into(),
        layer: Some(Layer::Orthodox),
        language: "grc".into(),
        author: None,
    }
}

fn read(ts: i64, view: ChapterRef) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Read(view))
}

fn dwell(ts: i64, ms: u64) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Dwell { ms })
}

#[test]
fn format_duration_uses_hours_past_sixty_minutes() {
    assert_eq!(format_duration(3 * 3_600_000 + 12 * MIN as u64), "3 h 12 m");
    assert_eq!(format_duration(42 * MIN as u64), "42 m");
    assert_eq!(format_duration(0), "0 m");
}

#[test]
fn rings_and_weekly_recap_for_a_busy_day() {
    let base = 10 * DAY_MS + 12 * HOUR_MS; // Monday of the week starting day 4 is day 4; day 10 is a Sunday.
    let mut events = Vec::new();
    // Psalms was first read last week, so it is not new this week.
    let mut pre = psalm_23_lxx();
    pre.chapter = 1;
    events.push(read(3 * DAY_MS + 12 * HOUR_MS, pre));
    // Ephraem is first read this week. Both reads share a timestamp so no time goes to it.
    let ephraem = ChapterRef {
        work: "Ephraem".into(),
        chapter: 1,
        witness: String::new(),
        layer: Some(Layer::Fathers),
        language: "syr".into(),
        author: Some("Ephrem the Syrian".into()),
    };
    events.push(read(base, ephraem));
    events.push(read(base, psalm_23_lxx()));
    // 19 dwells of 10 min and one of 2 min, each two minutes apart: 192 min in total.
    for k in 1..=19i64 {
        events.push(dwell(base + k * 2 * MIN, 10 * MIN as u64));
    }
    events.push(dwell(base + 20 * 2 * MIN, 2 * MIN as u64));
    let state = fold_all(&events, &TZ).unwrap();

    let now = base + HOUR_MS;
    let summary = summarize(&state, &Goals::default(), now, &TZ);

    let read_ring = summary
        .rings
        .iter()
        .find(|r| r.kind == RingKind::Read)
        .unwrap();
    assert_eq!(read_ring.value, 192);
    assert!((read_ring.progress - 9.6).abs() < 1e-9);
    let breadth = summary
        .rings
        .iter()
        .find(|r| r.kind == RingKind::Breadth)
        .unwrap();
    assert_eq!(breadth.value, 2);

    assert_eq!(
        summary.recap.summary,
        "3 h 12 m across 2 works; most time in Psalms (LXX); new: Ephraem"
    );
    let top = summary.recap.top_work.as_ref().unwrap();
    assert_eq!(top.work, "Psalms");
    assert_eq!(top.read_ms, 192 * MIN as u64);
}

#[test]
fn empty_week_says_so() {
    let state = fold_all(&[], &TZ).unwrap();
    let recap = recap(&state, 10);
    assert_eq!(recap.summary, "No reading this week yet");
}

#[test]
fn heatmap_counts_visits_and_time_per_chapter() {
    let events = [
        read(0, psalm_23_lxx()),
        read(MIN, psalm_23_lxx()),
        read(3 * MIN, psalm_23_lxx()),
    ];
    let state = fold_all(&events, &TZ).unwrap();
    let cells = heatmap(&state);
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].work, "Psalms");
    assert_eq!(cells[0].chapter, 23);
    assert_eq!(cells[0].visits, 3);
    // Gaps of 1 min and 2 min are credited (2 min is exactly the idle threshold).
    assert_eq!(cells[0].read_ms, 3 * MIN as u64);
}

#[test]
fn a_seven_day_streak_shows_as_current() {
    let events: Vec<ActivityEvent> = (4..=10)
        .map(|day| read(day * DAY_MS + 12 * HOUR_MS, psalm_23_lxx()))
        .collect();
    let state = fold_all(&events, &TZ).unwrap();
    let summary = summarize(&state, &Goals::default(), 10 * DAY_MS + 13 * HOUR_MS, &TZ);
    assert_eq!(summary.today, 10);
    assert_eq!(summary.streak.current, 7);
    assert_eq!(summary.streak.longest, 7);
    assert!(summary.streak.grace_available);
    assert_eq!(summary.week.len(), 7);
    assert_eq!(summary.week[6].day, 10);
    assert_eq!(summary.week[6].chapters, 1);
}

#[test]
fn summary_serializes_to_json_for_the_uis() {
    let state = fold_all(&[read(0, psalm_23_lxx())], &TZ).unwrap();
    let summary = summarize(&state, &Goals::default(), HOUR_MS, &TZ);
    let json = summary.to_json().unwrap();
    assert!(json.contains("\"rings\""));
    assert!(json.contains("\"achievements\""));
    assert!(json.contains("\"first_chapter\""));
}
