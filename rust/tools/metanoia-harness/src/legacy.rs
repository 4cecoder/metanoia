//! Legacy removal gate scanner and checker (`mh legacy [--check]`).
//!
//! Enforces criteria 1-4 of the legacy removal gate in `docs/RUST_MIGRATION.md`:
//! 1. Mapped: file matches at least one feature in `rust/migration/parity.toml`.
//! 2. Parity verified: every matching feature has status `verified` (or `zig-removed`).
//! 3. Behaviour captured: every matching feature has at least one Rust test or UI scenario.
//! 4. Knowledge captured: `docs/legacy/LESSONS.md` exists and references the file,
//!    its filename, or one of its owning feature IDs.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::loc::{self, Lang};
use crate::parity::{self, Manifest, Status};
use crate::Result;

/// Category of legacy source file subject to the removal gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LegacyKind {
    Zig,
    Python,
    Kotlin,
}

impl LegacyKind {
    pub fn label(self) -> &'static str {
        match self {
            LegacyKind::Zig => "zig",
            LegacyKind::Python => "python",
            LegacyKind::Kotlin => "kotlin",
        }
    }
}

/// Gate verdict for a single legacy file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GateVerdict {
    /// All 4 mechanical gate checks pass; file is eligible for per-feature removal.
    Removable,
    /// One or more gate checks failed; file must not be removed yet.
    Blocked,
}

/// Evaluation of one legacy file against the removal gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegacyFileReport {
    pub kind: LegacyKind,
    /// Relative path from repo root (forward-slash normalized).
    pub path: String,
    pub loc: usize,
    pub features: Vec<String>,
    pub mapped: bool,
    pub parity_verified: bool,
    pub parity_ported: bool,
    pub behaviour_captured: bool,
    pub lessons_captured: bool,
    pub verdict: GateVerdict,
    pub blockers: Vec<String>,
}

/// Aggregate counts per legacy language kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct KindSummary {
    pub total: usize,
    pub mapped: usize,
    pub unmapped: usize,
    pub removable: usize,
    pub blocked: usize,
    pub loc: usize,
}

/// Complete report returned by [`scan_legacy`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LegacyReport {
    pub lessons_path: String,
    pub lessons_exists: bool,
    pub files: Vec<LegacyFileReport>,
    pub by_kind: BTreeMap<String, KindSummary>,
    pub total_files: usize,
    pub removable_files: usize,
    pub blocked_files: usize,
    pub unmapped_files: usize,
}

impl LegacyReport {
    /// True when `docs/legacy/LESSONS.md` exists and every scanned legacy file
    /// satisfies all 4 mechanical removal gate criteria.
    pub fn gate_clean(&self) -> bool {
        self.lessons_exists && self.blocked_files == 0 && self.unmapped_files == 0
    }
}

fn normalize_rel(repo_root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(repo_root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

/// Counts non-blank, non-comment Python lines (`#` comments excluded).
pub fn count_python_loc(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .count()
}

/// True when a Kotlin path under `mobile/app/src/main` is permanent UI/JNI glue
/// rather than legacy duplicated business logic.
pub fn is_permanent_kotlin(rel: &str) -> bool {
    rel.contains("/ui/") || rel.contains("/core/") || rel.ends_with("/MainActivity.kt")
}

/// Collects all legacy files (Zig, Python, legacy Kotlin) under `repo_root`.
pub fn collect_legacy_files(repo_root: &Path) -> Result<Vec<(LegacyKind, PathBuf, usize)>> {
    let mut out = Vec::new();

    // 1. Zig: src/, aikit/src/, build.zig
    for (path, n) in loc::count_roots(&loc::zig_roots(repo_root), Lang::Zig)? {
        out.push((LegacyKind::Zig, path, n));
    }

    // 2. Python: tools/**/*.py
    let tools_root = repo_root.join("tools");
    for path in loc::collect_files(&tools_root, "py")? {
        let text = crate::read_to_string(&path)?;
        out.push((LegacyKind::Python, path, count_python_loc(&text)));
    }

    // 3. Legacy Kotlin: mobile/app/src/main/**/*.kt excluding permanent ui/, core/, MainActivity.kt
    let kt_root = loc::kotlin_root(repo_root);
    for (path, n) in loc::count_roots(std::slice::from_ref(&kt_root), Lang::Kotlin)? {
        let rel = normalize_rel(repo_root, &path);
        if !is_permanent_kotlin(&rel) {
            out.push((LegacyKind::Kotlin, path, n));
        }
    }

    out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(out)
}

fn lessons_mentions(lessons_text: &str, rel_path: &str, feature_ids: &[String]) -> bool {
    if lessons_text.is_empty() {
        return false;
    }
    if lessons_text.contains(rel_path) {
        return true;
    }
    if let Some(file_name) = Path::new(rel_path).file_name().and_then(|s| s.to_str()) {
        if lessons_text.contains(file_name) {
            return true;
        }
    }
    feature_ids
        .iter()
        .any(|id| lessons_text.contains(id.as_str()))
}

/// Scans legacy Zig, Python, and Kotlin files under `repo_root`, maps them against
/// `manifest`, and evaluates each file against the 4 mechanical removal gate criteria.
pub fn scan_legacy(
    repo_root: &Path,
    manifest: &Manifest,
    kind_filter: Option<LegacyKind>,
    feature_filter: Option<&str>,
) -> Result<LegacyReport> {
    let lessons_rel = "docs/legacy/LESSONS.md";
    let lessons_abs = repo_root.join(lessons_rel);
    let lessons_exists = lessons_abs.is_file();
    let lessons_text = if lessons_exists {
        crate::read_to_string(&lessons_abs)?
    } else {
        String::new()
    };

    // Build path -> matching feature indices map from parity.toml.
    let mut owners: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, feature) in manifest.features.iter().enumerate() {
        let patterns = feature
            .zig
            .iter()
            .chain(&feature.python)
            .chain(&feature.kotlin);
        for pattern in patterns {
            for matched in parity::expand(repo_root, pattern)? {
                let rel = normalize_rel(repo_root, &matched);
                let list = owners.entry(rel).or_default();
                if !list.contains(&idx) {
                    list.push(idx);
                }
            }
        }
    }

    let raw_files = collect_legacy_files(repo_root)?;
    let mut files = Vec::new();
    let mut by_kind: BTreeMap<String, KindSummary> = BTreeMap::new();

    for (kind, path, loc_count) in raw_files {
        if kind_filter.is_some_and(|k| k != kind) {
            continue;
        }
        let rel = normalize_rel(repo_root, &path);
        let feat_indices = owners.get(&rel).cloned().unwrap_or_default();
        let feature_ids: Vec<String> = feat_indices
            .iter()
            .map(|&i| manifest.features[i].id.clone())
            .collect();

        if let Some(wanted) = feature_filter {
            if !feature_ids.iter().any(|id| id == wanted) {
                continue;
            }
        }

        let mapped = !feat_indices.is_empty();
        let parity_verified = mapped
            && feat_indices
                .iter()
                .all(|&i| manifest.features[i].status >= Status::Verified);
        let parity_ported = mapped
            && feat_indices
                .iter()
                .all(|&i| manifest.features[i].status.is_ported());
        let behaviour_captured = mapped
            && feat_indices.iter().all(|&i| {
                let f = &manifest.features[i];
                !f.tests.is_empty() || !f.scenarios.is_empty()
            });
        let lessons_captured =
            lessons_exists && lessons_mentions(&lessons_text, &rel, &feature_ids);

        let mut blockers = Vec::new();
        if !mapped {
            blockers.push("unmapped in parity.toml".to_string());
        } else {
            for &i in &feat_indices {
                let f = &manifest.features[i];
                if f.status < Status::Verified {
                    blockers.push(format!(
                        "feature {} is {} (needs verified)",
                        f.id,
                        f.status.label()
                    ));
                }
                if f.tests.is_empty() && f.scenarios.is_empty() {
                    blockers.push(format!("feature {} has no Rust tests or scenarios", f.id));
                }
            }
        }
        if !lessons_exists {
            blockers.push("docs/legacy/LESSONS.md missing".to_string());
        } else if !lessons_captured {
            blockers.push("not documented in docs/legacy/LESSONS.md".to_string());
        }

        let verdict = if mapped && parity_verified && behaviour_captured && lessons_captured {
            GateVerdict::Removable
        } else {
            GateVerdict::Blocked
        };

        let entry = by_kind.entry(kind.label().to_string()).or_default();
        entry.total += 1;
        entry.loc += loc_count;
        if mapped {
            entry.mapped += 1;
        } else {
            entry.unmapped += 1;
        }
        match verdict {
            GateVerdict::Removable => entry.removable += 1,
            GateVerdict::Blocked => entry.blocked += 1,
        }

        files.push(LegacyFileReport {
            kind,
            path: rel,
            loc: loc_count,
            features: feature_ids,
            mapped,
            parity_verified,
            parity_ported,
            behaviour_captured,
            lessons_captured,
            verdict,
            blockers,
        });
    }

    let total_files = files.len();
    let removable_files = files
        .iter()
        .filter(|f| f.verdict == GateVerdict::Removable)
        .count();
    let blocked_files = total_files - removable_files;
    let unmapped_files = files.iter().filter(|f| !f.mapped).count();

    Ok(LegacyReport {
        lessons_path: lessons_rel.to_string(),
        lessons_exists,
        files,
        by_kind,
        total_files,
        removable_files,
        blocked_files,
        unmapped_files,
    })
}

/// Renders a human-readable legacy removal gate report.
pub fn render_report(report: &LegacyReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Legacy removal gate ({} file(s): {} removable, {} blocked, {} unmapped)",
        report.total_files, report.removable_files, report.blocked_files, report.unmapped_files
    );
    let _ = writeln!(
        out,
        "Lessons doc: {} ({})",
        report.lessons_path,
        if report.lessons_exists {
            "present"
        } else {
            "MISSING"
        }
    );
    out.push('\n');

    let _ = writeln!(
        out,
        "{:<8} {:>6} {:>7} {:>9} {:>10} {:>8} {:>8}",
        "KIND", "FILES", "MAPPED", "UNMAPPED", "REMOVABLE", "BLOCKED", "LOC"
    );
    for (kind, s) in &report.by_kind {
        let _ = writeln!(
            out,
            "{:<8} {:>6} {:>7} {:>9} {:>10} {:>8} {:>8}",
            kind, s.total, s.mapped, s.unmapped, s.removable, s.blocked, s.loc
        );
    }

    let removable: Vec<&LegacyFileReport> = report
        .files
        .iter()
        .filter(|f| f.verdict == GateVerdict::Removable)
        .collect();
    if !removable.is_empty() {
        out.push('\n');
        let _ = writeln!(out, "Removable ({}):", removable.len());
        for f in removable {
            let _ = writeln!(
                out,
                "  [ok] {:<6} {:>5} LOC  {}  [{}]",
                f.kind.label(),
                f.loc,
                f.path,
                f.features.join(", ")
            );
        }
    }

    let blocked: Vec<&LegacyFileReport> = report
        .files
        .iter()
        .filter(|f| f.verdict == GateVerdict::Blocked)
        .collect();
    if !blocked.is_empty() {
        out.push('\n');
        let _ = writeln!(out, "Blocked ({}):", blocked.len());
        for f in blocked {
            let feats = if f.features.is_empty() {
                "unmapped".to_string()
            } else {
                f.features.join(", ")
            };
            let _ = writeln!(
                out,
                "  [..] {:<6} {:>5} LOC  {}  [{}] -> {}",
                f.kind.label(),
                f.loc,
                f.path,
                feats,
                f.blockers.join("; ")
            );
        }
    }

    out
}
