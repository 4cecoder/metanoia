//! Line counting for Zig, Kotlin and Rust sources. Counts non-blank lines
//! that contain code; pure comment lines (`//`, and `/* */` for C-like
//! languages) are excluded.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::{HarnessError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Zig,
    Kotlin,
    Rust,
}

impl Lang {
    pub fn ext(self) -> &'static str {
        match self {
            Lang::Zig => "zig",
            Lang::Kotlin => "kt",
            Lang::Rust => "rs",
        }
    }

    fn has_block_comments(self) -> bool {
        !matches!(self, Lang::Zig)
    }
}

/// Directories never scanned.
pub fn is_excluded_dir(name: &OsStr) -> bool {
    matches!(
        name.to_str(),
        Some("target" | "build" | "vendor" | ".git" | "node_modules")
    )
}

/// Counts code lines in `text`.
pub fn count_loc(text: &str, lang: Lang) -> usize {
    let mut in_block = false;
    let mut count = 0;
    for line in text.lines() {
        let mut rest = line.trim();
        let mut has_code = false;
        while !rest.is_empty() {
            if in_block {
                match rest.find("*/") {
                    Some(i) => {
                        in_block = false;
                        rest = rest[i + 2..].trim_start();
                    }
                    None => break,
                }
            } else if rest.starts_with("//") {
                break;
            } else if lang.has_block_comments() && rest.starts_with("/*") {
                in_block = true;
                rest = rest[2..].trim_start();
            } else {
                has_code = true;
                break;
            }
        }
        if has_code {
            count += 1;
        }
    }
    count
}

/// Reads and counts one file.
pub fn count_file(path: &Path, lang: Lang) -> Result<usize> {
    Ok(count_loc(&crate::read_to_string(path)?, lang))
}

/// Collects files with extension `ext` under `root` (sorted). `root` may be a
/// single file, which is returned if it has that extension. A missing root
/// yields no files.
pub fn collect_files(root: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    collect_into(root, ext, &mut out)?;
    out.sort();
    Ok(out)
}

fn collect_into(path: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    if path.is_file() {
        if path.extension().and_then(OsStr::to_str) == Some(ext) {
            out.push(path.to_path_buf());
        }
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry.map_err(|source| HarnessError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let child = entry.path();
        if child.is_dir() {
            if child.file_name().is_some_and(is_excluded_dir) {
                continue;
            }
            collect_into(&child, ext, out)?;
        } else if child.extension().and_then(OsStr::to_str) == Some(ext) {
            out.push(child);
        }
    }
    Ok(())
}

/// Zig sources: repo `src/`, `aikit/src/` and `build.zig`.
pub fn zig_roots(repo_root: &Path) -> Vec<PathBuf> {
    vec![
        repo_root.join("src"),
        repo_root.join("aikit/src"),
        repo_root.join("build.zig"),
    ]
}

/// Kotlin sources: `mobile/app/src/main`.
pub fn kotlin_root(repo_root: &Path) -> PathBuf {
    repo_root.join("mobile/app/src/main")
}

/// Volatility tiers that hold crates, matching the workspace `members` globs.
pub const RUST_TIERS: &[&str] = &[
    "foundation",
    "data",
    "app",
    "adapters",
    "engines",
    "apps",
    "tools",
    "crates",
];

/// Rust sources: `rust/<tier>/*/src` for every tier in [`RUST_TIERS`].
pub fn rust_roots(rust_root: &Path) -> Result<Vec<PathBuf>> {
    let mut roots = Vec::new();
    for tier in RUST_TIERS {
        let dir = rust_root.join(tier);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let entry = entry.map_err(|source| HarnessError::Io {
                path: dir.clone(),
                source,
            })?;
            let src = entry.path().join("src");
            if src.is_dir() {
                roots.push(src);
            }
        }
    }
    roots.sort();
    Ok(roots)
}

/// Total LOC over every file with `lang`'s extension under `roots`, along with
/// the per-file counts.
pub fn count_roots(roots: &[PathBuf], lang: Lang) -> Result<Vec<(PathBuf, usize)>> {
    let mut files = Vec::new();
    for root in roots {
        for file in collect_files(root, lang.ext())? {
            let loc = count_file(&file, lang)?;
            files.push((file, loc));
        }
    }
    files.sort();
    Ok(files)
}
