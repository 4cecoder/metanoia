//! Runs `cargo test` per workspace crate and parses libtest's human output
//! into per-target results, saved to `rust/target/mh/last.json`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::{HarnessError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetResult {
    pub crate_name: String,
    pub target: String,
    pub passed: u32,
    pub failed: u32,
}

impl TargetResult {
    /// `<crate>::<target>`, the id used by `parity.toml`.
    pub fn id(&self) -> String {
        format!("{}::{}", self.crate_name, self.target)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRun {
    pub ran_at_unix: u64,
    pub targets: Vec<TargetResult>,
    /// Crates whose build failed before any test ran.
    pub build_failed: Vec<String>,
}

/// Outcome for one crate of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateRun {
    pub name: String,
    pub targets: Vec<TargetResult>,
    pub build_failed: bool,
}

/// Target name for a libtest `Running ...` header: `unittests src/lib.rs`
/// becomes `lib`, `tests/canon.rs` becomes `canon`.
fn target_from_running(rest: &str) -> Option<String> {
    let path_part = rest.split(" (").next()?.trim();
    let stem = |p: &str| {
        Path::new(p)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string)
    };
    if let Some(p) = path_part.strip_prefix("unittests ") {
        return match p {
            "src/lib.rs" => Some("lib".to_string()),
            "src/main.rs" => Some("bin".to_string()),
            other => stem(other),
        };
    }
    if path_part.starts_with("tests/") {
        return stem(path_part);
    }
    None
}

/// Parses `test result: ok. 5 passed; 1 failed; ...` into (passed, failed).
fn parse_result_counts(line: &str) -> Option<(u32, u32)> {
    let body = line.strip_prefix("test result:")?;
    let mut passed = None;
    let mut failed = None;
    for segment in body.split(';') {
        let words: Vec<&str> = segment.split_whitespace().collect();
        for pair in words.windows(2) {
            let Ok(n) = pair[0].parse::<u32>() else {
                continue;
            };
            match pair[1].trim_end_matches(['.', ';']) {
                "passed" => passed = Some(n),
                "failed" => failed = Some(n),
                _ => {}
            }
        }
    }
    Some((passed?, failed?))
}

/// Pure parser for libtest human output as printed by `cargo test`.
pub fn parse_libtest(crate_name: &str, output: &str) -> Vec<TargetResult> {
    let mut results = Vec::new();
    let mut current: Option<String> = None;
    for raw in output.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Running ") {
            current = target_from_running(rest);
        } else if line.starts_with("Doc-tests ") {
            current = Some("doc".to_string());
        } else if line.starts_with("test result:") {
            if let (Some(target), Some((passed, failed))) =
                (current.take(), parse_result_counts(line))
            {
                results.push(TargetResult {
                    crate_name: crate_name.to_string(),
                    target,
                    passed,
                    failed,
                });
            }
        }
    }
    results
}

/// Workspace crate names: directory names under each volatility tier
/// (`rust/<tier>/<crate>`, see [`crate::loc::RUST_TIERS`]) that hold a
/// `Cargo.toml`, sorted.
pub fn list_crates(rust_root: &Path) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for tier in crate::loc::RUST_TIERS {
        let dir = rust_root.join(tier);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(|source| HarnessError::Io {
                path: dir.clone(),
                source,
            })?;
            let path = entry.path();
            if path.join("Cargo.toml").is_file() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.push(name.to_string());
                }
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Runs `cargo test -p <crate> --no-fail-fast` for each crate (or only
/// `only`), in `rust_root`. Test failures are results, not errors.
pub fn run_tests(rust_root: &Path, only: Option<&str>) -> Result<Vec<CrateRun>> {
    let names = match only {
        Some(name) => vec![name.to_string()],
        None => list_crates(rust_root)?,
    };
    let mut runs = Vec::new();
    for name in names {
        let command = format!("cargo test -p {name} --no-fail-fast --color never 2>&1");
        let output = Command::new("sh")
            .arg("-c")
            .arg(&command)
            .current_dir(rust_root)
            .output()
            .map_err(|source| HarnessError::Io {
                path: rust_root.to_path_buf(),
                source,
            })?;
        let text = String::from_utf8_lossy(&output.stdout);
        let targets = parse_libtest(&name, &text);
        let build_failed = targets.is_empty() && !output.status.success();
        runs.push(CrateRun {
            name,
            targets,
            build_failed,
        });
    }
    Ok(runs)
}

/// Where the last run is recorded.
pub fn last_path(rust_root: &Path) -> PathBuf {
    rust_root.join("target/mh/last.json")
}

pub fn save_last(rust_root: &Path, runs: &[CrateRun], ran_at_unix: u64) -> Result<LastRun> {
    let last = LastRun {
        ran_at_unix,
        targets: runs.iter().flat_map(|r| r.targets.clone()).collect(),
        build_failed: runs
            .iter()
            .filter(|r| r.build_failed)
            .map(|r| r.name.clone())
            .collect(),
    };
    let path = last_path(rust_root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| HarnessError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let text = serde_json::to_string_pretty(&last)?;
    std::fs::write(&path, text).map_err(|source| HarnessError::Io { path, source })?;
    Ok(last)
}

/// Loads the last recorded run, if any.
pub fn load_last(rust_root: &Path) -> Result<Option<LastRun>> {
    let path = last_path(rust_root);
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&crate::read_to_string(&path)?)?))
}
