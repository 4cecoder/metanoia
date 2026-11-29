//! UI scenario contract. The implementation (parsing, path evaluation,
//! matchers, step-to-command conversion) lives in `metanoia-protocol`; this
//! module re-exports it and maps its load errors into [`HarnessError`].

use std::path::Path;

use metanoia_protocol::scenario::LoadError;

pub use metanoia_protocol::control::Matcher;
pub use metanoia_protocol::scenario::{
    check, eval_path, matches, parse, Scenario, Step, StepKind, DEFAULT_WAIT_TIMEOUT_MS,
};

use crate::{HarnessError, Result};

/// Loads and validates a scenario file.
pub fn load(path: &Path) -> Result<Scenario> {
    metanoia_protocol::scenario::load(path).map_err(|e| match e {
        LoadError::Io { path, source } => HarnessError::Io { path, source },
        LoadError::Invalid { path, msg } => HarnessError::Scenario { path, msg },
    })
}
