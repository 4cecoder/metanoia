//! App-control server for desktop and mobile UIs.
//!
//! UI-framework-agnostic. The app implements [`ControlTarget`] on its UI
//! thread and calls [`ControlServer::pump`] once per frame. Connection threads
//! only read and write sockets; every command executes inside `pump`.
//!
//! Wire types and the blocking client live in `metanoia-protocol::control`.
//! This crate depends on that protocol crate and nothing else from metanoia.

use metanoia_protocol::control::TreeNode;
use serde_json::Value;
use std::path::Path;

#[cfg(unix)]
mod server;

#[cfg(unix)]
pub use server::{ControlError, ControlResult, ControlServer};

/// Implemented by the app on its UI thread.
pub trait ControlTarget {
    /// Serialized app state; dotted paths are evaluated against this.
    fn state_json(&self) -> Value;
    /// Applies a serialized `Action` to the app.
    fn dispatch_json(&mut self, action: Value) -> Result<(), String>;
    /// Accessibility tree snapshot.
    fn tree(&self) -> Vec<TreeNode>;
    /// Queues a synthetic click on the node with that label.
    fn click(&mut self, label: &str) -> Result<(), String>;
    /// Queues typing `text` into the node with that label.
    fn type_text(&mut self, label: &str, text: &str) -> Result<(), String>;
    /// Queues a key press with modifiers such as `"cmd"`.
    fn key(&mut self, key: &str, modifiers: &[String]) -> Result<(), String>;
    /// Scrolls the labelled node, or the default area when `label` is `None`.
    fn scroll(&mut self, label: Option<&str>, dy: f32) -> Result<(), String>;
    /// Requests a PNG at `path`. May complete asynchronously; return `Ok` once requested.
    fn screenshot(&mut self, path: &Path) -> Result<(), String>;
    /// Resizes the window to `w` x `h` logical pixels.
    fn resize(&mut self, w: u32, h: u32) -> Result<(), String>;
    /// Current UI frame number, echoed in every response.
    fn frame(&self) -> u64;
    /// Extension hook for commands the protocol does not define (events, crashes, metrics).
    /// `None` means the command is unknown.
    fn extra(&mut self, cmd: &str, args: &Value) -> Option<Result<Value, String>> {
        let _ = (cmd, args);
        None
    }
}

/// Depth-first search for nodes whose label (case-insensitive substring) and
/// role (case-insensitive equality) match. Filters that are `None` match
/// everything. Returned nodes have their children cleared (the list is flat).
/// Returns nothing when both filters are `None`.
pub fn find_nodes(nodes: &[TreeNode], label: Option<&str>, role: Option<&str>) -> Vec<TreeNode> {
    let mut out = Vec::new();
    if label.is_none() && role.is_none() {
        return out;
    }
    let label_lc = label.map(str::to_lowercase);
    for node in nodes {
        let label_ok = label_lc.as_deref().is_none_or(|l| {
            node.label
                .as_deref()
                .is_some_and(|nl| nl.to_lowercase().contains(l))
        });
        let role_ok = role.is_none_or(|r| node.role.eq_ignore_ascii_case(r));
        if label_ok && role_ok {
            let mut flat = node.clone();
            flat.children = Vec::new();
            out.push(flat);
        }
        out.extend(find_nodes(&node.children, label, role));
    }
    out
}
