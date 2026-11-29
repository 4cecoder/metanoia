#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_telemetry::{inspect, Event, EventKind, ManualClock};
use serde_json::{json, Value};

fn ok_value(out: Option<Result<Value, String>>) -> Value {
    out.expect("command is known").expect("command succeeds")
}

#[test]
fn unknown_commands_are_not_handled() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    assert!(inspect(&t, "no_such_command", &json!({})).is_none());
    assert!(inspect(&t, "", &json!({})).is_none());
}

#[test]
fn versions_reports_the_init_versions() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    let v = ok_value(inspect(&t, "versions", &json!({})));
    assert_eq!(v["app"], "1.2.3");
    assert_eq!(v["platform"], "test");
}

#[test]
fn events_honour_limit_kind_and_name_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    t.record(Event::new(10, EventKind::Action, "tap.play").with_ok(true));
    t.record(Event::new(11, EventKind::Action, "tap.stop").with_ok(false));
    t.record(Event::new(12, EventKind::Log, "warn.disk"));
    t.record(Event::new(13, EventKind::Action, "nav.next").with_ok(true));

    let all = ok_value(inspect(&t, "events", &json!({})));
    assert_eq!(all.as_array().unwrap().len(), 4);

    let actions = ok_value(inspect(&t, "events", &json!({ "kind": "action" })));
    assert_eq!(actions.as_array().unwrap().len(), 3);

    let taps = ok_value(inspect(
        &t,
        "events",
        &json!({ "kind": "action", "name_prefix": "tap." }),
    ));
    assert_eq!(taps.as_array().unwrap().len(), 2);

    let failed = ok_value(inspect(&t, "events", &json!({ "ok": false })));
    assert_eq!(failed.as_array().unwrap().len(), 1);

    let limited = ok_value(inspect(&t, "events", &json!({ "limit": 2 })));
    assert_eq!(limited.as_array().unwrap().len(), 2);
}

#[test]
fn logs_is_events_restricted_to_log_kind() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    t.record(Event::new(10, EventKind::Action, "tap.play"));
    t.record(Event::new(11, EventKind::Log, "warn.disk"));
    let logs = ok_value(inspect(&t, "logs", &json!({})));
    let rows = logs.as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "warn.disk");
}

#[test]
fn bad_arguments_are_errors_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    let bad_kind = inspect(&t, "events", &json!({ "kind": "nonsense" }));
    assert!(bad_kind.expect("known command").is_err());
    let no_id = inspect(&t, "crash", &json!({}));
    assert!(no_id.expect("known command").is_err());
}

#[test]
fn crashes_and_metrics_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let clock = ManualClock::new(1_000);
    let t = common::telemetry_in(dir.path(), &clock);
    let crashes = ok_value(inspect(&t, "crashes", &json!({})));
    assert_eq!(crashes, json!([]));
    let metrics = ok_value(inspect(&t, "metrics", &json!({})));
    assert!(metrics.get("names").is_some());
}
