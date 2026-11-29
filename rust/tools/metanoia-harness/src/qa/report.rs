//! Report and regression output for `mh qa`: the replayable scenario JSON, the
//! Markdown and JSON run report, and the date stamp used in file names.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::gen::QaStep;
use crate::{HarnessError, Result};

/// One confirmed violation with its shrunk reproduction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViolationRecord {
    pub invariant: String,
    pub detail: String,
    pub episode: String,
    pub seed: u64,
    /// Step index (1-based) where the invariant first failed in the original run.
    pub step: usize,
    pub original_steps: usize,
    pub shrunk_steps: usize,
    pub shrink_tries: usize,
    /// True when the final re-run of the shrunk sequence still shows the invariant failing.
    pub reproduced: bool,
    /// Scenario path under `rust/scenarios/regressions/` (replay with `mh ui`).
    pub scenario: Option<PathBuf>,
    /// Steps the scenario format cannot express (resize, kill, key, scroll, pause) are dropped.
    pub dropped_steps: usize,
    pub screenshot: Option<PathBuf>,
    pub replay: Vec<QaStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QaReport {
    pub run_id: String,
    pub seed: u64,
    pub minutes: u64,
    pub app: String,
    pub content_dir: String,
    pub started_unix: u64,
    pub finished_unix: u64,
    pub episodes: usize,
    pub steps: usize,
    pub notes: Vec<String>,
    pub violations: Vec<ViolationRecord>,
}

/// Converts a QA sequence into the scenario format of `metanoia_protocol::scenario`.
/// Returns the JSON and the number of steps that could not be expressed in it.
pub fn scenario_json(
    name: &str,
    window: (u32, u32),
    steps: &[QaStep],
    meta: Value,
) -> (Value, usize) {
    let mut out = Vec::new();
    let mut dropped = 0usize;
    for step in steps {
        match step {
            QaStep::Click { label } => out.push(json!({"click": {"label": label}})),
            QaStep::Type { label, text } => {
                out.push(json!({"type": {"label": label, "text": text}}));
            }
            QaStep::Dispatch { action } => out.push(json!({"dispatch": action})),
            QaStep::Key { key, modifiers } => {
                out.push(json!({"key": {"key": key, "modifiers": modifiers}}));
            }
            QaStep::Scroll { label, dy } => {
                let mut payload = json!({"dy": dy});
                if let Some(label) = label {
                    payload["label"] = json!(label);
                }
                out.push(json!({"scroll": payload}));
            }
            QaStep::Resize { w, h } => out.push(json!({"resize": {"w": w, "h": h}})),
            QaStep::Pause { ms } => out.push(json!({"pause": {"ms": ms}})),
            // A kill -9 needs the harness to own the process; scenarios cannot express it.
            QaStep::Kill { .. } => dropped += 1,
        }
    }
    // Always end with a screenshot so the scenario is non-empty and captures the failure.
    out.push(json!({"screenshot": "violation"}));
    let value = json!({
        "name": name,
        "window": [window.0, window.1],
        "step_delay_ms": 150,
        "qa": meta,
        "steps": out,
    });
    (value, dropped)
}

/// `YYYY-MM-DD` (UTC) for a unix timestamp.
pub fn date_stamp(unix: u64) -> String {
    let days = i64::try_from(unix / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Writes `rust/scenarios/regressions/<date>-<invariant>-<seed>.json`, adding a
/// numeric suffix instead of overwriting an earlier regression.
pub fn save_regression(
    dir: &Path,
    date: &str,
    invariant: &str,
    seed: u64,
    scenario: &Value,
) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).map_err(|source| HarnessError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    let mut path = dir.join(format!("{date}-{invariant}-{seed}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{date}-{invariant}-{seed}-{n}.json"));
        n += 1;
    }
    let text = serde_json::to_string_pretty(scenario)?;
    std::fs::write(&path, format!("{text}\n")).map_err(|source| HarnessError::Io {
        path: path.clone(),
        source,
    })?;
    Ok(path)
}

/// Markdown rendering of a run report.
pub fn render_markdown(report: &QaReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("# mh qa run {}\n\n", report.run_id));
    out.push_str(&format!(
        "- seed: `{}`, budget: {} min, episodes: {}, steps: {}\n",
        report.seed, report.minutes, report.episodes, report.steps
    ));
    out.push_str(&format!("- app: `{}`\n", report.app));
    out.push_str(&format!("- content: `{}`\n", report.content_dir));
    for note in &report.notes {
        out.push_str(&format!("- note: {note}\n"));
    }
    out.push('\n');
    if report.violations.is_empty() {
        out.push_str("No invariant violations.\n");
        return out;
    }
    out.push_str(&format!("## {} violation(s)\n\n", report.violations.len()));
    for (i, v) in report.violations.iter().enumerate() {
        out.push_str(&format!("### {}. `{}`\n\n", i + 1, v.invariant));
        out.push_str(&format!("- detail: {}\n", v.detail));
        out.push_str(&format!(
            "- found in {} at step {} (seed {})\n",
            v.episode, v.step, v.seed
        ));
        out.push_str(&format!(
            "- shrunk {} -> {} steps in {} tries; reproduced on final run: {}\n",
            v.original_steps, v.shrunk_steps, v.shrink_tries, v.reproduced
        ));
        if let Some(path) = &v.scenario {
            out.push_str(&format!(
                "- scenario: `{}` ({} step(s) not expressible in the scenario format were dropped)\n",
                path.display(),
                v.dropped_steps
            ));
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                out.push_str(&format!("- replay: `cargo mh ui regressions/{stem}`\n"));
            }
        }
        if let Some(shot) = &v.screenshot {
            out.push_str(&format!("- screenshot: `{}`\n", shot.display()));
        }
        out.push('\n');
    }
    out
}

/// Writes `report.md` and `report.json` into `run_dir`.
pub fn write_report(run_dir: &Path, report: &QaReport) -> Result<()> {
    std::fs::create_dir_all(run_dir).map_err(|source| HarnessError::Io {
        path: run_dir.to_path_buf(),
        source,
    })?;
    let md = run_dir.join("report.md");
    std::fs::write(&md, render_markdown(report)).map_err(|source| HarnessError::Io {
        path: md.clone(),
        source,
    })?;
    let js = run_dir.join("report.json");
    std::fs::write(&js, serde_json::to_string_pretty(report)?).map_err(|source| {
        HarnessError::Io {
            path: js.clone(),
            source,
        }
    })?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use metanoia_protocol::scenario::parse;

    #[test]
    fn scenario_round_trips_through_the_scenario_parser() {
        let steps = vec![
            QaStep::Click {
                label: "Reader".into(),
            },
            QaStep::Type {
                label: "Go to".into(),
                text: "🙂".into(),
            },
            QaStep::Dispatch {
                action: json!({"type": "toggle_inspector"}),
            },
            QaStep::Resize { w: 320, h: 240 },
            QaStep::Kill { await_marker: None },
        ];
        let (value, dropped) = scenario_json("qa_test", (1280, 800), &steps, json!({"seed": 1}));
        assert_eq!(dropped, 1);
        let text = serde_json::to_string(&value).expect("encode");
        let scenario = parse(&text).expect("valid scenario");
        assert_eq!(scenario.name, "qa_test");
        assert_eq!(scenario.window, Some((1280, 800)));
        assert_eq!(
            scenario.steps.len(),
            5,
            "four expressible steps plus screenshot"
        );
        assert_eq!(
            scenario.steps.last().map(|s| s.kind.name()),
            Some("screenshot")
        );
    }

    #[test]
    fn key_scroll_resize_and_pause_survive_the_round_trip() {
        use metanoia_protocol::scenario::StepKind;
        let steps = vec![
            QaStep::Key {
                key: "k".into(),
                modifiers: vec!["cmd".into()],
            },
            QaStep::Scroll {
                label: None,
                dy: -300.0,
            },
            QaStep::Resize { w: 900, h: 600 },
            QaStep::Pause { ms: 60 },
        ];
        let (value, dropped) = scenario_json("lossless", (1280, 800), &steps, json!({}));
        assert_eq!(dropped, 0);
        let scenario = parse(&value.to_string()).expect("valid scenario");
        let kinds: Vec<_> = scenario.steps.iter().map(|s| s.kind.clone()).collect();
        assert_eq!(
            kinds[0],
            StepKind::Key {
                key: "k".into(),
                modifiers: vec!["cmd".into()]
            }
        );
        assert_eq!(
            kinds[1],
            StepKind::Scroll {
                label: None,
                dy: -300.0
            }
        );
        assert_eq!(kinds[2], StepKind::Resize { w: 900, h: 600 });
        assert_eq!(kinds[3], StepKind::Pause { ms: 60 });
    }

    #[test]
    fn empty_sequence_still_yields_a_valid_scenario() {
        let (value, _) = scenario_json("empty", (800, 600), &[], json!({}));
        assert!(parse(&value.to_string()).is_ok());
    }

    #[test]
    fn qa_steps_round_trip_as_json() {
        let step = QaStep::Kill {
            await_marker: Some("qa-1".into()),
        };
        let text = serde_json::to_string(&step).expect("encode");
        let back: QaStep = serde_json::from_str(&text).expect("decode");
        assert_eq!(back, step);
    }

    #[test]
    fn date_stamp_matches_known_dates() {
        assert_eq!(date_stamp(0), "1970-01-01");
        assert_eq!(date_stamp(1_767_225_600), "2026-01-01");
        assert_eq!(date_stamp(1_795_651_200), "2026-11-26");
    }

    #[test]
    fn regressions_never_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let scenario = json!({"name": "x"});
        let a =
            save_regression(dir.path(), "2026-11-26", "ui-no-overlap", 1, &scenario).expect("save");
        let b =
            save_regression(dir.path(), "2026-11-26", "ui-no-overlap", 1, &scenario).expect("save");
        assert_ne!(a, b);
        assert!(b.to_string_lossy().ends_with("-2.json"));
    }

    #[test]
    fn markdown_lists_violations_and_replay_command() {
        let report = QaReport {
            run_id: "r1".into(),
            seed: 1,
            minutes: 1,
            app: "/a".into(),
            content_dir: "/c".into(),
            started_unix: 0,
            finished_unix: 1,
            episodes: 1,
            steps: 10,
            notes: vec![],
            violations: vec![ViolationRecord {
                invariant: "ui-no-overlap".into(),
                detail: "d".into(),
                episode: "ep000".into(),
                seed: 1,
                step: 4,
                original_steps: 40,
                shrunk_steps: 3,
                shrink_tries: 12,
                reproduced: true,
                scenario: Some(PathBuf::from(
                    "/s/regressions/2026-11-26-ui-no-overlap-1.json",
                )),
                dropped_steps: 0,
                screenshot: None,
                replay: vec![],
            }],
        };
        let md = render_markdown(&report);
        assert!(md.contains("ui-no-overlap"));
        assert!(md.contains("cargo mh ui regressions/2026-11-26-ui-no-overlap-1"));
        let clean = QaReport {
            violations: vec![],
            ..report
        };
        assert!(render_markdown(&clean).contains("No invariant violations"));
    }
}
