//! `mh agents`: active ledger tasks with owners, plus running cargo, rustc and
//! metanoia processes from `ps`, so stale workers are visible.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use crate::tasks::{Task, TaskStatus};
use crate::{HarnessError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// `ps` elapsed time as printed, e.g. `03:12` or `1-02:03:04`.
    pub elapsed: String,
    pub command: String,
}

/// Parses `ps -axo pid,etime,command` output. The header and malformed lines are skipped.
pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, rest) = split_token(line)?;
            let pid: u32 = pid.parse().ok()?;
            let (elapsed, command) = split_token(rest)?;
            let command = command.trim();
            if command.is_empty() {
                return None;
            }
            Some(Proc {
                pid,
                elapsed: elapsed.to_string(),
                command: command.to_string(),
            })
        })
        .collect()
}

/// The first whitespace-delimited token and the remainder (leading space trimmed).
fn split_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if end == 0 {
        return None;
    }
    Some((&text[..end], text[end..].trim_start()))
}

/// True for cargo, rustc and metanoia binaries (by executable basename).
pub fn is_tool_process(command: &str) -> bool {
    let exe = command.split_whitespace().next().unwrap_or("");
    let base = exe.rsplit('/').next().unwrap_or(exe);
    matches!(base, "cargo" | "rustc") || base.starts_with("metanoia")
}

/// Runs `ps -axo pid,etime,command` and parses it.
pub fn load_procs() -> Result<Vec<Proc>> {
    let output = Command::new("ps")
        .args(["-axo", "pid,etime,command"])
        .output()
        .map_err(|source| HarnessError::Io {
            path: Path::new("ps").to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(HarnessError::Other("ps failed".into()));
    }
    Ok(parse_ps(&String::from_utf8_lossy(&output.stdout)))
}

fn truncate(text: &str, max: usize) -> String {
    crate::tasks::truncate(text, max)
}

/// Active tasks with owners, then the tool processes. `self_pid` (this mh
/// process) is hidden so the command does not list itself.
pub fn render_agents(tasks: &[Task], procs: &[Proc], width: usize, self_pid: u32) -> String {
    let mut out = String::new();
    let active: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Active)
        .collect();
    let _ = writeln!(out, "ACTIVE TASKS ({})", active.len());
    if active.is_empty() {
        out.push_str("  none\n");
    }
    for task in active {
        let owner = task.owner.as_deref().unwrap_or("NO OWNER");
        let _ = writeln!(
            out,
            "  {}  {}  {}",
            task.id,
            truncate(owner, 28),
            truncate(&task.title, width.saturating_sub(40).max(16)),
        );
    }
    out.push('\n');

    let tools: Vec<&Proc> = procs
        .iter()
        .filter(|p| p.pid != self_pid && is_tool_process(&p.command))
        .collect();
    let _ = writeln!(out, "PROCESSES ({})", tools.len());
    if tools.is_empty() {
        out.push_str("  no cargo/rustc/metanoia processes running\n");
    } else {
        let _ = writeln!(out, "  {:>7}  {:>12}  COMMAND", "PID", "ELAPSED");
    }
    for proc in tools {
        let _ = writeln!(
            out,
            "  {:>7}  {:>12}  {}",
            proc.pid,
            proc.elapsed,
            truncate(&proc.command, width.saturating_sub(24).max(20)),
        );
    }
    out
}
