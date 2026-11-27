//! Runs a UI scenario against the desktop app: `<app> --script <file>`. The
//! app prints one JSON line per step and a final `{"done":...}` line; this
//! module parses that stream and never prints (the binary does).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use metanoia_protocol::control::{Client, Response};
use serde_json::Value;

use crate::scenario::{Scenario, StepKind};
use crate::{HarnessError, Result};

/// Default app binary, relative to the rust workspace root.
pub const DEFAULT_APP: &str = "target/debug/metanoia";

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Step {
        step: usize,
        ok: bool,
        ms: Option<u64>,
        error: Option<String>,
    },
    Done {
        passed: u64,
        failed: u64,
    },
    /// Any other stdout line (app logging).
    Other(String),
}

/// Parses one stdout line. Lines that are not the step or done contract are
/// returned as `Other`.
pub fn parse_event(line: &str) -> Event {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Event::Other(line.to_string());
    };
    if value.get("done").and_then(Value::as_bool) == Some(true) {
        if let (Some(passed), Some(failed)) = (
            value.get("passed").and_then(Value::as_u64),
            value.get("failed").and_then(Value::as_u64),
        ) {
            return Event::Done { passed, failed };
        }
        return Event::Other(line.to_string());
    }
    if let (Some(step), Some(ok)) = (
        value.get("step").and_then(Value::as_u64),
        value.get("ok").and_then(Value::as_bool),
    ) {
        return Event::Step {
            step: usize::try_from(step).unwrap_or(usize::MAX),
            ok,
            ms: value.get("ms").and_then(Value::as_u64),
            error: value
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string),
        };
    }
    Event::Other(line.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunSummary {
    pub scenario: String,
    pub events: Vec<Event>,
    /// `(passed, failed)` from the done line, if it arrived.
    pub done: Option<(u64, u64)>,
    pub exit_code: Option<i32>,
    /// True iff the done line arrived, nothing failed, and the app exited 0.
    pub ok: bool,
}

impl RunSummary {
    pub fn failed_steps(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::Step { ok: false, .. }))
            .count()
    }
}

/// Screenshot output directory for a scenario: `target/mh/screens/<name>`.
pub fn screens_dir(rust_root: &Path, scenario: &str) -> PathBuf {
    rust_root.join("target/mh/screens").join(scenario)
}

/// Runs `app --script script`, calling `on_event` for each parsed line as it
/// arrives. A missing done line makes the run fail.
pub fn run_scenario(
    app: &Path,
    script: &Path,
    scenario: &str,
    mut on_event: impl FnMut(&Event),
) -> Result<RunSummary> {
    let mut child = Command::new(app)
        .arg("--script")
        .arg(script)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|source| HarnessError::Io {
            path: app.to_path_buf(),
            source,
        })?;
    let mut events = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines() {
            let line = line.map_err(|source| HarnessError::Io {
                path: app.to_path_buf(),
                source,
            })?;
            if line.trim().is_empty() {
                continue;
            }
            let event = parse_event(&line);
            on_event(&event);
            events.push(event);
        }
    }
    let status = child.wait().map_err(|source| HarnessError::Io {
        path: app.to_path_buf(),
        source,
    })?;
    let done = events.iter().find_map(|e| match e {
        Event::Done { passed, failed } => Some((*passed, *failed)),
        _ => None,
    });
    let any_step_failed = events
        .iter()
        .any(|e| matches!(e, Event::Step { ok: false, .. }));
    let ok = matches!(done, Some((_, 0))) && status.success() && !any_step_failed;
    Ok(RunSummary {
        scenario: scenario.to_string(),
        events,
        done,
        exit_code: status.code(),
        ok,
    })
}

/// Maps one control response to the event the scenario printer shows.
pub fn step_event(step: usize, resp: &Response) -> Event {
    Event::Step {
        step,
        ok: resp.ok,
        ms: Some(u64::from(resp.ms)),
        error: resp.error.clone(),
    }
}

/// Runs a scenario's steps over an open control connection, in order. Stops at
/// the first failed step; later steps are not run. The app is not stopped here.
pub fn drive_scenario(
    client: &mut Client,
    scenario: &Scenario,
    name: &str,
    mut on_event: impl FnMut(&Event),
) -> Result<RunSummary> {
    let mut events = Vec::new();
    let mut passed = 0u64;
    let mut failed = 0u64;
    for (i, step) in scenario.steps.iter().enumerate() {
        if i > 0 {
            if let Some(ms) = scenario.step_delay_ms {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
        }
        if let StepKind::Pause { ms } = &step.kind {
            std::thread::sleep(std::time::Duration::from_millis(*ms));
        }
        let resp = client.call(step.to_command())?;
        let event = step_event(step.index, &resp);
        on_event(&event);
        events.push(event);
        if !resp.ok {
            failed += 1;
            break;
        }
        passed += 1;
        if let (StepKind::Screenshot { .. }, Some(path)) = (
            &step.kind,
            resp.value
                .as_ref()
                .and_then(|v| v.get("path"))
                .and_then(Value::as_str),
        ) {
            let saved = Event::Other(format!("saved {path}"));
            on_event(&saved);
            events.push(saved);
        }
    }
    Ok(RunSummary {
        scenario: name.to_string(),
        events,
        done: Some((passed, failed)),
        exit_code: None,
        ok: failed == 0 && passed == scenario.steps.len() as u64,
    })
}
