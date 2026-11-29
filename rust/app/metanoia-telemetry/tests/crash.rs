#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{install_panic_hook, Event, EventKind, ManualClock};
use serde_json::{json, Value};
use std::sync::Arc;

#[test]
fn panic_writes_crash_report_with_events_and_redacted_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(7_000);
    let t = common::telemetry_in(dir.path(), &clock);
    t.record(Event::new(6_900, EventKind::Action, "tap.play").with_ok(true));

    let snapshot: Arc<dyn Fn() -> Value + Send + Sync> = Arc::new(
        || json!({ "screen": "reader", "note": "private words", "verses": ["In the beginning"] }),
    );

    let _hook = common::HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let before = std::panic::take_hook();
    install_panic_hook(t.clone(), snapshot);
    let handle = std::thread::spawn(|| panic!("boom-from-test"));
    let joined = handle.join();
    let _ = std::panic::take_hook();
    std::panic::set_hook(before);

    assert!(joined.is_err());

    let pending = t.pending_crashes().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].message, "boom-from-test");
    assert_eq!(pending[0].ts_ms, 7_000);

    let report = t.load_crash(&pending[0].id).unwrap();
    assert_eq!(report.message, "boom-from-test");
    assert!(report
        .location
        .as_deref()
        .is_some_and(|l| l.contains(".rs:")));
    assert!(!report.backtrace.is_empty());
    assert_eq!(report.versions.app, "1.2.3");
    assert_eq!(report.last_events.len(), 1);
    assert_eq!(report.last_events[0].name, "tap.play");
    assert_eq!(report.snapshot["screen"], "reader");
    assert_eq!(report.snapshot["note"], "[redacted len=13]");
    assert_eq!(report.snapshot["verses"], 1);
    assert!(!dir_contains(dir.path(), "In the beginning"));
}

#[test]
fn acknowledged_crash_leaves_pending_list_but_stays_loadable() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(9_000);
    let t = common::telemetry_in(dir.path(), &clock);
    let _hook = common::HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let before = std::panic::take_hook();
    install_panic_hook(t.clone(), Arc::new(|| json!({})));
    let joined = std::thread::spawn(|| panic!("second-boom")).join();
    let _ = std::panic::take_hook();
    std::panic::set_hook(before);
    assert!(joined.is_err());

    let id = t.pending_crashes().unwrap()[0].id.clone();
    t.acknowledge(&id).unwrap();
    assert!(t.pending_crashes().unwrap().is_empty());
    assert_eq!(t.load_crash(&id).unwrap().message, "second-boom");
}

#[test]
fn crash_ids_from_callers_cannot_escape_the_crash_dir() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(0);
    let t = common::telemetry_in(dir.path(), &clock);
    assert!(t.load_crash("../journal").is_err());
    assert!(t.load_crash("crash-../../etc/passwd").is_err());
    assert!(t.acknowledge("crash-missing").is_err());
}

fn dir_contains(dir: &std::path::Path, needle: &str) -> bool {
    std::fs::read_dir(dir).unwrap().any(|e| {
        let path = e.unwrap().path();
        if path.is_file() {
            std::fs::read_to_string(&path)
                .unwrap_or_default()
                .contains(needle)
        } else {
            false
        }
    })
}
