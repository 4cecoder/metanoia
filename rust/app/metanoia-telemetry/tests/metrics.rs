#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{Clock, Config, Event, EventKind, ManualClock, Telemetry};

fn telemetry(clock: &ManualClock, dir: &std::path::Path) -> Telemetry {
    let mut config = Config::new(dir, common::versions());
    config.metrics_window_ms = 60_000;
    config.clock = Box::new(clock.clone());
    Telemetry::init(config).unwrap()
}

#[test]
fn percentiles_and_counters_use_the_fake_clock_window() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = telemetry(&clock, dir.path());

    for d in 1..=10u32 {
        let ok = d != 10;
        t.record(
            Event::new(clock.now_ms(), EventKind::Effect, "db.query")
                .with_dur(f64::from(d))
                .with_ok(ok),
        );
    }
    clock.set(10_000);

    let snap = t.metrics();
    let m = snap.names.get("db.query").unwrap();
    assert_eq!(m.count, 10);
    assert_eq!(m.errors, 1);
    assert_eq!(m.window_count, 10);
    assert_eq!(m.p50_ms, Some(5.0));
    assert_eq!(m.p95_ms, Some(10.0));

    // Advance past the 60 s window: lifetime count stays, rolling view empties.
    clock.set(100_000);
    let later = t.metrics();
    let m = later.names.get("db.query").unwrap();
    assert_eq!(m.count, 10);
    assert_eq!(m.window_count, 0);
    assert_eq!(m.p50_ms, None);
    assert_eq!(m.p95_ms, None);
}
