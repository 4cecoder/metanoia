//! Foundation-tier protocol shared by the desktop app and its test tooling.
//!
//! - [`control`]: app-control wire types (`Request`, `Response`, `Command`,
//!   `TreeNode`), NDJSON framing, and a blocking Unix-socket `Client`.
//! - [`scenario`]: UI scenario parsing, dotted-path evaluation and matchers.
//!   Each scenario step converts to a [`control::Command`].
//!
//! This crate depends only on serde, serde_json and thiserror so every tier
//! can use it. It must not depend on other metanoia crates.

pub mod control;
pub mod scenario;
