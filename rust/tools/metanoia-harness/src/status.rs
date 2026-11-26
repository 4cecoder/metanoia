//! Migration dashboard data: feature rows, LOC totals and Zig inventory.
//! Rendering lives in the binary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::loc::{self, Lang};
use crate::parity::{self, Manifest, MissingPath, Status};
use crate::testrun::LastRun;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCell {
    pub id: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioCell {
    pub name: String,
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureRow {
    pub id: String,
    pub title: String,
    pub status: Status,
    pub tests: Vec<TestCell>,
    pub scenarios: Vec<ScenarioCell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub rows: Vec<FeatureRow>,
    pub zig_loc_remaining: usize,
    pub kotlin_logic_loc: usize,
    pub rust_loc: usize,
    pub ported_count: usize,
    pub total: usize,
    pub missing: Vec<MissingPath>,
}

impl StatusReport {
    /// Percentage of features at `ported` or further, 0.0 when empty.
    pub fn ported_pct(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        let ported = u32::try_from(self.ported_count).unwrap_or(u32::MAX);
        let total = u32::try_from(self.total).unwrap_or(u32::MAX);
        f64::from(ported) * 100.0 / f64::from(total)
    }
}

/// Outcome of one `<crate>::<target>` id in the last run.
pub fn outcome_for(id: &str, last: Option<&LastRun>) -> Outcome {
    let Some(last) = last else {
        return Outcome::NotRun;
    };
    let Some(target) = last.targets.iter().find(|t| t.id() == id) else {
        return Outcome::NotRun;
    };
    if target.failed > 0 {
        Outcome::Fail
    } else if target.passed > 0 {
        Outcome::Pass
    } else {
        Outcome::NotRun
    }
}

/// Builds the dashboard. `scenario_dir` is `rust/scenarios`.
pub fn build_status(
    repo_root: &Path,
    rust_root: &Path,
    manifest: &Manifest,
    last: Option<&LastRun>,
) -> Result<StatusReport> {
    let scenario_dir = rust_root.join("scenarios");
    let rows: Vec<FeatureRow> = manifest
        .features
        .iter()
        .map(|f| FeatureRow {
            id: f.id.clone(),
            title: f.title.clone(),
            status: f.status,
            tests: f
                .tests
                .iter()
                .map(|id| TestCell {
                    id: id.clone(),
                    outcome: outcome_for(id, last),
                })
                .collect(),
            scenarios: f
                .scenarios
                .iter()
                .map(|name| ScenarioCell {
                    name: name.clone(),
                    exists: scenario_dir.join(format!("{name}.json")).is_file(),
                })
                .collect(),
        })
        .collect();

    let zig = zig_report(repo_root, manifest)?;
    let zig_loc_remaining = zig
        .iter()
        .filter(|g| g.is_remaining())
        .map(|g| g.total)
        .sum();

    let kotlin_root = loc::kotlin_root(repo_root);
    let kotlin_logic_loc = loc::count_roots(std::slice::from_ref(&kotlin_root), Lang::Kotlin)?
        .iter()
        .filter(|(path, _)| {
            path.strip_prefix(&kotlin_root)
                .map(|rel| !rel.components().any(|c| c.as_os_str() == "ui"))
                .unwrap_or(true)
        })
        .map(|(_, n)| *n)
        .sum();

    let rust_loc = loc::count_roots(&loc::rust_roots(rust_root)?, Lang::Rust)?
        .iter()
        .map(|(_, n)| *n)
        .sum();

    let ported_count = manifest
        .features
        .iter()
        .filter(|f| f.status.is_ported())
        .count();
    let missing = parity::missing_paths(manifest, repo_root, rust_root)?;

    Ok(StatusReport {
        total: manifest.features.len(),
        rows,
        zig_loc_remaining,
        kotlin_logic_loc,
        rust_loc,
        ported_count,
        missing,
    })
}

/// Zig files grouped by the first feature whose `zig` globs match them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZigGroup {
    /// `None` for unmapped files.
    pub feature: Option<String>,
    pub status: Option<Status>,
    pub files: Vec<(PathBuf, usize)>,
    pub total: usize,
}

impl ZigGroup {
    /// Unmapped files and features not yet `zig-removed` still count as remaining.
    pub fn is_remaining(&self) -> bool {
        self.status != Some(Status::ZigRemoved)
    }
}

/// Maps every Zig source file to its owning feature and LOC.
pub fn zig_report(repo_root: &Path, manifest: &Manifest) -> Result<Vec<ZigGroup>> {
    let mut owner: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for (index, feature) in manifest.features.iter().enumerate() {
        for pattern in &feature.zig {
            for path in parity::expand(repo_root, pattern)? {
                owner.entry(path).or_insert(index);
            }
        }
    }

    let files = loc::count_roots(&loc::zig_roots(repo_root), Lang::Zig)?;
    let mut groups: BTreeMap<Option<usize>, Vec<(PathBuf, usize)>> = BTreeMap::new();
    for (path, n) in files {
        let key = owner.get(&path).copied();
        groups.entry(key).or_default().push((path, n));
    }

    // Manifest order first, unmapped last.
    let mut out = Vec::new();
    for (key, files) in groups {
        let total = files.iter().map(|(_, n)| *n).sum();
        let (feature, status) = match key {
            Some(i) => (
                Some(manifest.features[i].id.clone()),
                Some(manifest.features[i].status),
            ),
            None => (None, None),
        };
        out.push(ZigGroup {
            feature,
            status,
            files,
            total,
        });
    }
    out.sort_by_key(|g| g.feature.is_none());
    Ok(out)
}
