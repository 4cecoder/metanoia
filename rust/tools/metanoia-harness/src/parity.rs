//! Parity manifest (`rust/migration/parity.toml`): one row per feature, mapping
//! it to legacy Zig, Kotlin and Rust sources, tests and UI scenarios.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{HarnessError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Todo,
    Porting,
    Ported,
    Verified,
    ZigRemoved,
}

impl Status {
    /// `ported` or further along the migration.
    pub fn is_ported(self) -> bool {
        self >= Status::Ported
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Todo => "todo",
            Status::Porting => "porting",
            Status::Ported => "ported",
            Status::Verified => "verified",
            Status::ZigRemoved => "zig-removed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub zig: Vec<String>,
    #[serde(default)]
    pub python: Vec<String>,
    #[serde(default)]
    pub kotlin: Vec<String>,
    #[serde(default)]
    pub rust: Vec<String>,
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default)]
    pub scenarios: Vec<String>,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    #[serde(default, rename = "feature")]
    pub features: Vec<Feature>,
}

/// A glob in the manifest that matched nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingPath {
    pub feature: String,
    pub kind: &'static str,
    pub pattern: String,
}

/// Parses and validates a manifest. An unknown `status` is a parse error.
pub fn parse_manifest(text: &str) -> Result<Manifest> {
    let manifest: Manifest = toml::from_str(text)?;
    validate(&manifest)?;
    Ok(manifest)
}

fn validate(manifest: &Manifest) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for feature in &manifest.features {
        if feature.id.trim().is_empty() {
            return Err(HarnessError::Parity("feature with empty id".into()));
        }
        if !seen.insert(feature.id.as_str()) {
            return Err(HarnessError::Parity(format!(
                "duplicate feature id `{}`",
                feature.id
            )));
        }
        for test in &feature.tests {
            match test.split_once("::") {
                Some((krate, target)) if !krate.is_empty() && !target.is_empty() => {}
                _ => {
                    return Err(HarnessError::Parity(format!(
                        "feature `{}`: test `{test}` must be `<crate>::<target>`",
                        feature.id
                    )))
                }
            }
        }
        let blank = feature
            .zig
            .iter()
            .chain(&feature.python)
            .chain(&feature.kotlin)
            .chain(&feature.rust)
            .chain(&feature.scenarios)
            .any(|p| p.trim().is_empty());
        if blank {
            return Err(HarnessError::Parity(format!(
                "feature `{}`: empty path or scenario entry",
                feature.id
            )));
        }
    }
    Ok(())
}

/// Expands `pattern` relative to `base`. Returns every match, possibly none.
pub fn expand(base: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
    let full = base.join(pattern);
    let text = full.to_string_lossy().into_owned();
    let entries = glob::glob(&text).map_err(|e| HarnessError::Glob {
        pattern: pattern.to_string(),
        msg: e.to_string(),
    })?;
    Ok(entries.filter_map(std::result::Result::ok).collect())
}

/// Checks every zig/kotlin glob against `repo_root` and every rust glob
/// against `rust_root`, reporting patterns that match nothing.
pub fn missing_paths(
    manifest: &Manifest,
    repo_root: &Path,
    rust_root: &Path,
) -> Result<Vec<MissingPath>> {
    let mut missing = Vec::new();
    for feature in &manifest.features {
        let groups: [(&'static str, &Vec<String>, &Path); 4] = [
            ("zig", &feature.zig, repo_root),
            ("python", &feature.python, repo_root),
            ("kotlin", &feature.kotlin, repo_root),
            ("rust", &feature.rust, rust_root),
        ];
        for (kind, patterns, base) in groups {
            for pattern in patterns {
                if expand(base, pattern)?.is_empty() {
                    missing.push(MissingPath {
                        feature: feature.id.clone(),
                        kind,
                        pattern: pattern.clone(),
                    });
                }
            }
        }
    }
    Ok(missing)
}

/// Reads and parses `parity.toml` from disk.
pub fn load(path: &Path) -> Result<Manifest> {
    parse_manifest(&crate::read_to_string(path)?)
}
