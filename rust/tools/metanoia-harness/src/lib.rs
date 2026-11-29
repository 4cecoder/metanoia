//! Migration and test harness library behind the `mh` binary.
//!
//! Logic lives here and returns `Result`s; the binary handles CLI parsing and
//! printing. `scenario` is the shared UI scenario contract that
//! `metanoia-desktop` depends on, so it stays free of CLI and color crates.

pub mod agents;
pub mod app;
pub mod bench;
pub mod build;
pub mod deps;
pub mod doctor;
pub mod icon;
pub mod legacy;
pub mod loc;
pub mod parity;
pub mod qa;
pub mod scenario;
pub mod status;
pub mod tasks;
pub mod testrun;
pub mod ui;

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid parity manifest: {0}")]
    Parity(String),
    #[error("invalid scenario {path}: {msg}")]
    Scenario { path: PathBuf, msg: String },
    #[error("invalid glob `{pattern}`: {msg}")]
    Glob { pattern: String, msg: String },
    #[error("toml error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("app control: {0}")]
    Protocol(#[from] metanoia_protocol::control::ProtocolError),
    #[error("content pipeline: {0}")]
    Content(#[from] metanoia_content::ContentError),
    #[error("corpus error: {0}")]
    Corpus(#[from] metanoia_db::corpus::CorpusError),
    #[error("could not find the rust workspace root above {0}")]
    RootNotFound(PathBuf),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, HarnessError>;

/// Reads a file, attaching the path to any io error.
pub fn read_to_string(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|source| HarnessError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Finds the `rust/` workspace root by walking up from `start` to the
/// nearest directory whose `Cargo.toml` declares a `[workspace]`.
pub fn find_rust_root(start: &Path) -> Result<PathBuf> {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                return Ok(dir.to_path_buf());
            }
        }
    }
    Err(HarnessError::RootNotFound(start.to_path_buf()))
}

/// Repo root is the parent of the rust workspace root.
pub fn repo_root_of(rust_root: &Path) -> PathBuf {
    rust_root
        .parent()
        .map_or_else(|| rust_root.to_path_buf(), Path::to_path_buf)
}
