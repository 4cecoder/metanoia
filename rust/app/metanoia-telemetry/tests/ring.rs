#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{Event, EventKind, Filter, ManualClock};

#[test]
fn ring_keeps_only_the_newest_500_events() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    for i in 0..600u64 {
        t.record(Event::new(i, EventKind::Action, format!("e{i}")));
    }
    let all = t.recent(usize::MAX, &Filter::default());
    assert_eq!(all.len(), 500);
    assert_eq!(all[0].name, "e100");
    assert_eq!(all[499].name, "e599");
}

#[test]
fn recent_limit_returns_newest_in_chronological_order() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    for i in 0..5u64 {
        t.record(Event::new(i, EventKind::Action, format!("e{i}")));
    }
    let names: Vec<_> = t
        .recent(3, &Filter::default())
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["e2", "e3", "e4"]);
}

#[test]
fn recent_applies_kind_and_name_filters() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    t.record(Event::new(1, EventKind::Action, "tap.play").with_ok(true));
    t.record(Event::new(2, EventKind::Effect, "tts.speak").with_ok(false));
    t.record(Event::new(3, EventKind::Action, "tap.stop").with_ok(true));

    let filter = Filter {
        kind: Some(EventKind::Action),
        name_prefix: Some("tap.".into()),
        ok: None,
    };
    assert_eq!(t.recent(10, &filter).len(), 2);

    let failed = Filter {
        ok: Some(false),
        ..Filter::default()
    };
    let got = t.recent(10, &failed);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "tts.speak");
}
