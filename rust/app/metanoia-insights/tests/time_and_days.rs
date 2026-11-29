#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{ActivityEvent, ActivityKind, ChapterRef};
use metanoia_insights::fold::fold_all;
use metanoia_insights::time::{
    local_day, local_hour, week_start, FixedOffset, OffsetSchedule, DAY_MS, HOUR_MS,
};

#[test]
fn fixed_offset_day_boundary_is_local_midnight() {
    // New York standard time (UTC-5): local midnight of day 1 is 05:00 UTC.
    let tz = FixedOffset { ms: -5 * HOUR_MS };
    let just_before = DAY_MS + 5 * HOUR_MS - 1;
    let at_midnight = DAY_MS + 5 * HOUR_MS;
    assert_eq!(local_day(&tz, just_before), 0);
    assert_eq!(local_hour(&tz, just_before), 23);
    assert_eq!(local_day(&tz, at_midnight), 1);
    assert_eq!(local_hour(&tz, at_midnight), 0);
}

#[test]
fn dst_spring_forward_uses_the_offset_in_effect_per_event() {
    // EST (UTC-5) until 02:00 local on day 1, when clocks jump to EDT (UTC-4).
    let change = DAY_MS + 7 * HOUR_MS; // 02:00 EST in UTC
    let tz = OffsetSchedule::new(-5 * HOUR_MS, [(change, -4 * HOUR_MS)]);

    // One ms before the change: still 01:59:59.999 EST on day 1.
    assert_eq!(local_day(&tz, change - 1), 1);
    assert_eq!(local_hour(&tz, change - 1), 1);
    // At the change: 03:00 EDT on day 1 (02:xx does not exist).
    assert_eq!(local_day(&tz, change), 1);
    assert_eq!(local_hour(&tz, change), 3);

    // The local day ends at 00:00 EDT on day 2 = 04:00 UTC on day 2.
    let end_of_day = 2 * DAY_MS + 4 * HOUR_MS;
    assert_eq!(local_day(&tz, end_of_day - 1), 1);
    assert_eq!(local_hour(&tz, end_of_day - 1), 23);
    assert_eq!(local_day(&tz, end_of_day), 2);
}

#[test]
fn week_starts_on_monday() {
    // 1970-01-01 was a Thursday.
    assert_eq!(week_start(0), -3); // Monday 1969-12-29
    assert_eq!(week_start(3), -3); // Sunday 1970-01-04 belongs to the week before
    assert_eq!(week_start(4), 4); // Monday 1970-01-05
}

#[test]
fn credit_belongs_to_the_day_the_interval_started() {
    let tz = FixedOffset { ms: 0 };
    let read = ChapterRef {
        work: "Psalms".into(),
        chapter: 1,
        witness: "LXX".into(),
        layer: None,
        language: "grc".into(),
        author: None,
    };
    // Reading starts 60 s before midnight; a 120 s heartbeat lands after midnight.
    let events = [
        ActivityEvent::new(DAY_MS - 60_000, ActivityKind::Read(read)),
        ActivityEvent::new(DAY_MS + 60_000, ActivityKind::Dwell { ms: 120_000 }),
    ];
    let state = fold_all(&events, &tz).unwrap();
    assert_eq!(state.days.get(&0).map(|d| d.read_ms), Some(120_000));
    assert!(!state.days.contains_key(&1));
}

#[test]
fn credit_uses_the_offset_at_the_interval_start_across_dst() {
    // Reading starts at 01:30 EST and the heartbeat arrives after the jump to EDT.
    let change = DAY_MS + 7 * HOUR_MS;
    let tz = OffsetSchedule::new(-5 * HOUR_MS, [(change, -4 * HOUR_MS)]);
    let read = ChapterRef {
        work: "Psalms".into(),
        chapter: 1,
        witness: "LXX".into(),
        layer: None,
        language: "grc".into(),
        author: None,
    };
    let start = change - 60_000;
    let events = [
        ActivityEvent::new(start, ActivityKind::Read(read)),
        ActivityEvent::new(change + 60_000, ActivityKind::Dwell { ms: 120_000 }),
    ];
    let state = fold_all(&events, &tz).unwrap();
    // Credit lands on day 1 and in the 01:00 hour bucket (the interval started at 01:59 EST).
    assert_eq!(state.days.get(&1).map(|d| d.read_ms), Some(120_000));
    assert_eq!(state.hours[1], 120_000);
}
