#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_harness::agents::{is_tool_process, parse_ps, render_agents};
use metanoia_harness::tasks::parse_ledger;

const PS: &str = "  PID     ELAPSED COMMAND
 4242       03:12 /Users/t/.rustup/toolchains/stable/bin/cargo build -p metanoia-db
 4243       03:10 /Users/t/.rustup/toolchains/stable/bin/rustc --crate-name metanoia_db --edition=2021
 5000    1-02:03:04 /Applications/Metanoia.app/Contents/MacOS/metanoia-desktop --control x.sock
 6000         00:01 /bin/zsh -l
 7000         00:02 /usr/bin/vim notes.txt
";

#[test]
fn parses_ps_rows_and_skips_header() {
    let procs = parse_ps(PS);
    assert_eq!(procs.len(), 5);
    assert_eq!(procs[0].pid, 4242);
    assert_eq!(procs[0].elapsed, "03:12");
    assert!(procs[0].command.starts_with("/Users/t/.rustup"));
    assert!(procs[0].command.ends_with("-p metanoia-db"));
    assert_eq!(procs[2].elapsed, "1-02:03:04");
}

#[test]
fn filters_to_cargo_rustc_and_metanoia() {
    let procs = parse_ps(PS);
    let tools: Vec<u32> = procs
        .iter()
        .filter(|p| is_tool_process(&p.command))
        .map(|p| p.pid)
        .collect();
    assert_eq!(tools, vec![4242, 4243, 5000]);
}

#[test]
fn garbage_lines_are_ignored() {
    assert!(parse_ps("not a process line\n").is_empty());
    assert!(parse_ps("").is_empty());
}

#[test]
fn render_lists_active_owners_and_processes() {
    let tasks = parse_ledger(
        r#"
[[task]]
id = "W6.inspect"
title = "Inspect commands"
wave = 6
status = "active"
owner = "worker-7"
"#,
    )
    .unwrap();
    let procs = parse_ps(PS);
    let out = render_agents(&tasks, &procs, 120, 1);
    assert!(out.contains("W6.inspect"));
    assert!(out.contains("worker-7"));
    assert!(out.contains("4242"));
    assert!(out.contains("rustc"));
    assert!(!out.contains("vim"));
    assert!(!out.contains("zsh"));
}

#[test]
fn render_skips_own_pid() {
    let procs = parse_ps(PS);
    let out = render_agents(&[], &procs, 120, 4242);
    assert!(!out.lines().any(|l| l.trim_start().starts_with("4242")));
    assert!(out.contains("4243"));
}

#[test]
fn render_says_when_nothing_is_running() {
    let out = render_agents(&[], &[], 120, 1);
    assert!(out.contains("no cargo/rustc/metanoia processes"));
}
