#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use metanoia_harness::scenario;
use metanoia_harness::ui::{self, Event};

/// Writes an executable shell script that prints `body` as its stdout.
fn fake_app(dir: &Path, name: &str, body: &str, exit: i32) -> PathBuf {
    let path = dir.join(name);
    let script = format!("#!/bin/sh\ncat <<'EOF'\n{body}\nEOF\nexit {exit}\n");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// `ui::run_scenario`, retried while Linux reports ETXTBSY: a parallel test's fork() can briefly
/// hold the freshly written fake app open for writing until its exec (seen on CI, 2026-11-29).
fn run_scenario_with(
    app: &Path,
    script: &Path,
    name: &str,
    mut on_event: impl FnMut(&Event),
) -> metanoia_harness::Result<ui::RunSummary> {
    let mut attempt = 0;
    loop {
        match ui::run_scenario(app, script, name, &mut on_event) {
            Err(metanoia_harness::HarnessError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 50 =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

fn run_scenario(app: &Path, script: &Path, name: &str) -> metanoia_harness::Result<ui::RunSummary> {
    run_scenario_with(app, script, name, |_| {})
}

fn script_file(dir: &Path) -> PathBuf {
    let path = dir.join("scenario.json");
    std::fs::write(&path, r#"{"name":"s","steps":[{"screenshot":"a"}]}"#).unwrap();
    path
}

#[test]
fn parse_event_understands_the_contract() {
    assert_eq!(
        ui::parse_event(r#"{"step":3,"ok":true,"ms":12}"#),
        Event::Step {
            step: 3,
            ok: true,
            ms: Some(12),
            error: None
        }
    );
    assert_eq!(
        ui::parse_event(r#"{"step":4,"ok":false,"error":"no match"}"#),
        Event::Step {
            step: 4,
            ok: false,
            ms: None,
            error: Some("no match".into())
        }
    );
    assert_eq!(
        ui::parse_event(r#"{"done":true,"passed":5,"failed":1}"#),
        Event::Done {
            passed: 5,
            failed: 1
        }
    );
    assert_eq!(
        ui::parse_event("loading fonts"),
        Event::Other("loading fonts".into())
    );
    assert_eq!(
        ui::parse_event(r#"{"unrelated":1}"#),
        Event::Other(r#"{"unrelated":1}"#.into())
    );
}

#[test]
fn passing_app_is_ok_and_events_stream_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = fake_app(
        dir.path(),
        "app_ok",
        "{\"step\":1,\"ok\":true,\"ms\":5}\n{\"step\":2,\"ok\":true,\"ms\":7}\n{\"done\":true,\"passed\":2,\"failed\":0}",
        0,
    );
    let script = script_file(dir.path());
    let mut seen = 0;
    let summary = run_scenario_with(&app, &script, "s", |_| seen += 1).unwrap();
    assert!(summary.ok);
    assert_eq!(summary.done, Some((2, 0)));
    assert_eq!(summary.exit_code, Some(0));
    assert_eq!(summary.events.len(), 3);
    assert_eq!(seen, 3);
    assert_eq!(summary.failed_steps(), 0);
}

#[test]
fn failing_step_makes_run_fail() {
    let dir = tempfile::tempdir().unwrap();
    let app = fake_app(
        dir.path(),
        "app_fail",
        "{\"step\":1,\"ok\":true,\"ms\":5}\n{\"step\":2,\"ok\":false,\"error\":\"assert failed\"}\n{\"done\":true,\"passed\":1,\"failed\":1}",
        1,
    );
    let summary = run_scenario(&app, &script_file(dir.path()), "s").unwrap();
    assert!(!summary.ok);
    assert_eq!(summary.failed_steps(), 1);
    assert_eq!(summary.exit_code, Some(1));
}

#[test]
fn missing_done_line_is_a_failure_even_when_steps_pass() {
    let dir = tempfile::tempdir().unwrap();
    let app = fake_app(
        dir.path(),
        "app_nodone",
        "{\"step\":1,\"ok\":true,\"ms\":1}",
        0,
    );
    let summary = run_scenario(&app, &script_file(dir.path()), "s").unwrap();
    assert_eq!(summary.done, None);
    assert!(!summary.ok);
}

#[test]
fn done_with_failures_but_zero_exit_is_still_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let app = fake_app(
        dir.path(),
        "app_lying",
        "{\"done\":true,\"passed\":0,\"failed\":2}",
        0,
    );
    let summary = run_scenario(&app, &script_file(dir.path()), "s").unwrap();
    assert!(!summary.ok);
}

#[test]
fn missing_app_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let err = ui::run_scenario(
        &dir.path().join("nope"),
        &script_file(dir.path()),
        "s",
        |_| {},
    );
    assert!(err.is_err());
}

#[test]
fn app_receives_script_argument() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("echo_args");
    let script = "#!/bin/sh\nif [ \"$1\" = \"--script\" ] && [ -f \"$2\" ]; then echo '{\"done\":true,\"passed\":1,\"failed\":0}'; else echo '{\"done\":true,\"passed\":0,\"failed\":1}'; fi\n";
    std::fs::write(&app, script).unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    let summary = run_scenario(&app, &script_file(dir.path()), "s").unwrap();
    assert!(summary.ok, "{summary:?}");
}

#[test]
fn bundled_scenario_loads_with_harness_validator() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/reader_navigate.json");
    assert!(scenario::load(&path).is_ok());
    assert!(ui::screens_dir(Path::new("/r"), "x").ends_with("target/mh/screens/x"));
}
