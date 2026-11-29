#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{Config, Event, EventKind, Journal, ManualClock, Telemetry};

#[test]
fn append_rotates_at_cap_and_keeps_one_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let mut config = Config::new(dir.path(), common::versions());
    config.journal_max_bytes = 600;
    config.clock = Box::new(clock.clone());
    let t = Telemetry::init(config).unwrap();

    for i in 0..40u64 {
        clock.set(i);
        t.record(Event::new(i, EventKind::Action, format!("event-{i:02}")));
    }

    let current = dir.path().join("journal.ndjson");
    let rotated = dir.path().join("journal.ndjson.1");
    assert!(rotated.exists(), "rotation must produce journal.ndjson.1");
    assert!(std::fs::metadata(&current).unwrap().len() <= 600);
    assert!(std::fs::metadata(&rotated).unwrap().len() <= 600);

    // Only the newest events survive: a contiguous suffix ending at the last one.
    let kept = t.journal_since(0).unwrap();
    assert!(!kept.is_empty() && kept.len() < 40);
    assert_eq!(kept.last().unwrap().name, "event-39");
    let first = kept[0].ts_ms;
    for (offset, ev) in kept.iter().enumerate() {
        assert_eq!(ev.ts_ms, first + offset as u64);
    }
}

#[test]
fn journal_open_creates_dir_and_appends_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    {
        let mut j = Journal::open(&nested, 10_000).unwrap();
        j.append(&Event::new(5, EventKind::Lifecycle, "start"))
            .unwrap();
    }
    let j = Journal::open(&nested, 10_000).unwrap();
    let mut j2 = j;
    j2.append(&Event::new(9, EventKind::Lifecycle, "resume"))
        .unwrap();
    let all = j2.read_since(0).unwrap();
    let names: Vec<_> = all.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["start", "resume"]);
}

#[test]
fn read_since_filters_by_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    for ts in [1000u64, 2000, 3000] {
        t.record(Event::new(ts, EventKind::Screen, format!("s{ts}")));
    }
    let got = t.journal_since(2000).unwrap();
    let names: Vec<_> = got.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["s2000", "s3000"]);
}
