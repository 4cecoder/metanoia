//! Tier rule check (`mh deps`): a workspace crate may depend only on workspace
//! crates of equal or lower tier. Tiers come from the top-level directory a
//! crate lives in, read from `cargo metadata`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::{HarnessError, Result};

/// Tier directories in rule order (lower may not depend on higher).
pub const TIERS: [(&str, u8); 8] = [
    ("foundation", 0),
    ("libs", 0),
    ("data", 1),
    ("app", 2),
    ("adapters", 3),
    ("engines", 4),
    ("apps", 5),
    ("tools", 6),
];

pub fn tier_of_dir(dir: &str) -> Option<u8> {
    TIERS.iter().find(|(d, _)| *d == dir).map(|(_, t)| *t)
}

fn tier_name(tier: u8) -> &'static str {
    TIERS
        .iter()
        .find(|(_, t)| *t == tier)
        .map_or("?", |(d, _)| d)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateInfo {
    pub name: String,
    /// Top-level dir under the workspace root (e.g. `data`), if any.
    pub dir: Option<String>,
    pub tier: Option<u8>,
    /// Workspace crates this crate depends on (normal and build deps only).
    pub deps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub krate: String,
    pub krate_tier: u8,
    pub dep: String,
    pub dep_tier: u8,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub crates: Vec<CrateInfo>,
    pub violations: Vec<Violation>,
    /// Workspace crates whose dir is not a known tier.
    pub unclassified: Vec<String>,
}

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    /// `null` for normal, `"dev"` or `"build"`.
    #[serde(default)]
    kind: Option<String>,
}

/// Runs `cargo metadata --no-deps` in the workspace and analyses it.
pub fn load_report(rust_root: &Path) -> Result<Report> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(rust_root)
        .output()
        .map_err(|source| HarnessError::Io {
            path: rust_root.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(HarnessError::Other(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    analyze_metadata(&text)
}

/// Pure analysis of `cargo metadata --no-deps` JSON.
pub fn analyze_metadata(json: &str) -> Result<Report> {
    let meta: Metadata = serde_json::from_str(json)?;
    let workspace: BTreeMap<&str, &Package> =
        meta.packages.iter().map(|p| (p.name.as_str(), p)).collect();

    let mut crates = Vec::new();
    for pkg in &meta.packages {
        let dir = pkg
            .manifest_path
            .strip_prefix(&meta.workspace_root)
            .ok()
            .and_then(|rel| rel.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            // A manifest directly at the root has no tier dir.
            .filter(|d| d != "Cargo.toml");
        let tier = dir.as_deref().and_then(tier_of_dir);
        let mut deps: Vec<String> = pkg
            .dependencies
            .iter()
            .filter(|d| d.kind.as_deref() != Some("dev"))
            .filter(|d| workspace.contains_key(d.name.as_str()))
            .map(|d| d.name.clone())
            .collect();
        deps.sort();
        deps.dedup();
        crates.push(CrateInfo {
            name: pkg.name.clone(),
            dir,
            tier,
            deps,
        });
    }
    crates.sort_by(|a, b| (a.tier, &a.name).cmp(&(b.tier, &b.name)));

    let tier_by_name: BTreeMap<&str, Option<u8>> =
        crates.iter().map(|c| (c.name.as_str(), c.tier)).collect();
    let mut violations = Vec::new();
    let mut unclassified = Vec::new();
    for krate in &crates {
        let Some(krate_tier) = krate.tier else {
            unclassified.push(krate.name.clone());
            continue;
        };
        for dep in &krate.deps {
            let Some(Some(dep_tier)) = tier_by_name.get(dep.as_str()) else {
                continue;
            };
            if *dep_tier > krate_tier {
                violations.push(Violation {
                    krate: krate.name.clone(),
                    krate_tier,
                    dep: dep.clone(),
                    dep_tier: *dep_tier,
                });
            }
        }
    }
    Ok(Report {
        crates,
        violations,
        unclassified,
    })
}

/// Crate table (tier and workspace deps) plus violations; ends with a verdict line.
pub fn render_report(report: &Report) -> String {
    let mut out = String::new();
    let name_width = report
        .crates
        .iter()
        .map(|c| c.name.len())
        .max()
        .unwrap_or(5)
        .max(5);
    let _ = writeln!(out, "{:<name_width$}  {:<12}  DEPENDS ON", "CRATE", "TIER");
    for krate in &report.crates {
        let tier = match krate.tier {
            Some(t) => format!("{t} {}", tier_name(t)),
            None => "unclassified".to_string(),
        };
        let deps = if krate.deps.is_empty() {
            "-".to_string()
        } else {
            krate
                .deps
                .iter()
                .map(|d| {
                    let t = report
                        .crates
                        .iter()
                        .find(|c| &c.name == d)
                        .and_then(|c| c.tier)
                        .map_or("?".to_string(), |t| t.to_string());
                    format!("{d}({t})")
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let _ = writeln!(out, "{:<name_width$}  {:<12}  {deps}", krate.name, tier);
    }
    out.push('\n');
    for name in &report.unclassified {
        let _ = writeln!(out, "? {name}: not under a known tier directory");
    }
    for v in &report.violations {
        let _ = writeln!(
            out,
            "✗ {} ({} {}) -> {} ({} {}): depends on a higher tier",
            v.krate,
            v.krate_tier,
            tier_name(v.krate_tier),
            v.dep,
            v.dep_tier,
            tier_name(v.dep_tier),
        );
    }
    if report.violations.is_empty() {
        out.push_str("tier rule: ok\n");
    } else {
        let _ = writeln!(out, "tier rule: {} violation(s)", report.violations.len());
    }
    out
}
