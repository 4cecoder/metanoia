#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{EventKind, Filter, ManualClock};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::Registry;

#[test]
fn info_event_with_fields_becomes_a_log_event() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(42);
    let t = common::telemetry_in(dir.path(), &clock);
    let subscriber = Registry::default().with(t.layer());

    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(user_count = 3, route = "/home", ok = true, "navigated");
    });

    let events = t.recent(10, &Filter::default());
    assert_eq!(events.len(), 1);
    let ev = &events[0];
    assert_eq!(ev.kind, EventKind::Log);
    assert_eq!(ev.name, "navigated");
    assert_eq!(ev.ts_ms, 42);
    assert_eq!(ev.fields["level"], "INFO");
    assert_eq!(ev.fields["user_count"], 3);
    assert_eq!(ev.fields["route"], "/home");
    assert_eq!(ev.fields["ok"], true);
}

#[test]
fn closed_span_becomes_a_metric_with_duration() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    let subscriber = Registry::default().with(t.layer());

    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("tts.synthesize", chars = 120_u64);
        let _guard = span.enter();
    });

    let events = t.recent(10, &Filter::default());
    let ev = events
        .iter()
        .find(|e| e.name == "tts.synthesize")
        .expect("span close must be recorded");
    assert_eq!(ev.kind, EventKind::Metric);
    assert!(ev.dur_ms.is_some());
    assert_eq!(ev.fields["chars"], 120);
}
