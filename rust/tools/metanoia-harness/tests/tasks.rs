#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_harness::tasks::{
    analyze, parse_ledger, ready_next, render_board, render_json, truncate, unmet_deps, Filter,
    Problem, TaskStatus,
};

const FIXTURE: &str = r#"
[[task]]
id = "W1.a"
title = "Foundation thing"
wave = 1
status = "done"
crate = "metanoia-core"

[[task]]
id = "W1.b"
title = "Data thing that is quite a long title to exercise truncation in narrow terminals"
wave = 1
status = "done"
accept = "cargo test -p metanoia-db"

[[task]]
id = "W2.c"
title = "Active with owner"
wave = 2
status = "active"
owner = "worker-1"
deps = ["W1.a"]

[[task]]
id = "W3.todo-ready"
title = "Ready todo wave 3"
wave = 3
status = "todo"
deps = ["W1.a", "W1.b"]

[[task]]
id = "W2.todo-ready"
title = "Ready todo wave 2"
wave = 2
status = "todo"
"#;

fn ledger(extra: &str) -> String {
    format!("{FIXTURE}\n{extra}")
}

fn task_block(id: &str, wave: u32, status: &str, owner: Option<&str>, deps: &[&str]) -> String {
    let owner_line = owner
        .map(|o| format!("owner = \"{o}\"\n"))
        .unwrap_or_default();
    let deps_line = if deps.is_empty() {
        String::new()
    } else {
        let quoted: Vec<String> = deps.iter().map(|d| format!("\"{d}\"")).collect();
        format!("deps = [{}]\n", quoted.join(", "))
    };
    format!(
        "[[task]]\nid = \"{id}\"\ntitle = \"t {id}\"\nwave = {wave}\nstatus = \"{status}\"\n{owner_line}{deps_line}"
    )
}

#[test]
fn parses_fields_and_defaults() {
    let tasks = parse_ledger(FIXTURE).unwrap();
    assert_eq!(tasks.len(), 5);
    let first = &tasks[0];
    assert_eq!(first.id, "W1.a");
    assert_eq!(first.status, TaskStatus::Done);
    assert_eq!(first.krate.as_deref(), Some("metanoia-core"));
    assert_eq!(first.owner, None);
    assert!(first.deps.is_empty());
    assert_eq!(tasks[2].owner.as_deref(), Some("worker-1"));
    assert_eq!(tasks[2].deps, vec!["W1.a".to_string()]);
    assert_eq!(
        tasks[1].accept.as_deref(),
        Some("cargo test -p metanoia-db")
    );
}

#[test]
fn rejects_unknown_status() {
    let bad = "[[task]]\nid = \"x\"\ntitle = \"x\"\nwave = 1\nstatus = \"maybe\"\n";
    assert!(parse_ledger(bad).is_err());
}

#[test]
fn parses_the_real_ledger() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migration/tasks.toml");
    let text = std::fs::read_to_string(path).unwrap();
    let tasks = parse_ledger(&text).unwrap();
    assert!(tasks.len() > 10);
}

#[test]
fn clean_ledger_has_no_problems() {
    let text = ledger("");
    let tasks = parse_ledger(&text).unwrap();
    assert!(analyze(&tasks).problems.is_empty());
}

#[test]
fn flags_unknown_dep() {
    let text = ledger(&task_block("W4.x", 4, "todo", None, &["W9.nope"]));
    let tasks = parse_ledger(&text).unwrap();
    let problems = analyze(&tasks).problems;
    assert!(problems.contains(&Problem::UnknownDep {
        task: "W4.x".into(),
        dep: "W9.nope".into(),
    }));
}

#[test]
fn flags_active_without_owner() {
    let text = ledger(&task_block("W5.orphan", 5, "active", None, &[]));
    let tasks = parse_ledger(&text).unwrap();
    let problems = analyze(&tasks).problems;
    assert!(problems.contains(&Problem::NoOwner {
        task: "W5.orphan".into()
    }));
}

#[test]
fn flags_more_than_four_active() {
    let mut extra = String::new();
    for i in 0..5 {
        extra.push_str(&task_block(&format!("A{i}"), 2, "active", Some("w"), &[]));
    }
    let tasks = parse_ledger(&ledger(&extra)).unwrap();
    let problems = analyze(&tasks).problems;
    assert!(problems.contains(&Problem::TooManyActive { count: 6, max: 4 }));
}

#[test]
fn four_active_is_fine() {
    let mut extra = String::new();
    // The fixture already has one active task, so three more makes four.
    for i in 0..3 {
        extra.push_str(&task_block(&format!("B{i}"), 2, "active", Some("w"), &[]));
    }
    let tasks = parse_ledger(&ledger(&extra)).unwrap();
    let problems = analyze(&tasks).problems;
    assert!(!problems
        .iter()
        .any(|p| matches!(p, Problem::TooManyActive { .. })));
}

#[test]
fn flags_duplicate_ids() {
    let text = ledger(&task_block("W1.a", 1, "todo", None, &[]));
    let tasks = parse_ledger(&text).unwrap();
    let problems = analyze(&tasks).problems;
    assert!(problems.contains(&Problem::DuplicateId { id: "W1.a".into() }));
}

#[test]
fn flags_active_blocked_by_unfinished_dep_but_not_todo() {
    let extra = format!(
        "{}{}",
        task_block("W6.active", 6, "active", Some("w"), &["W6.todo"]),
        task_block("W6.todo", 6, "todo", None, &[]),
    );
    let tasks = parse_ledger(&ledger(&extra)).unwrap();
    let report = analyze(&tasks);
    assert!(report.problems.contains(&Problem::ActiveBlocked {
        task: "W6.active".into(),
        deps: vec!["W6.todo".into()],
    }));
    // A todo waiting on a todo is normal ledger state, not a problem.
    let blocked_todo = tasks.iter().find(|t| t.id == "W3.todo-ready").unwrap();
    assert!(unmet_deps(&tasks, blocked_todo).is_empty());
    assert!(!report
        .problems
        .iter()
        .any(|p| matches!(p, Problem::ActiveBlocked { task, .. } if task == "W3.todo-ready")));
}

#[test]
fn ready_next_is_todo_with_done_deps_sorted_by_wave() {
    let extra = format!(
        "{}{}",
        task_block("W9.waits", 1, "todo", None, &["W9.pending"]),
        task_block("W9.pending", 7, "todo", None, &[]),
    );
    let tasks = parse_ledger(&ledger(&extra)).unwrap();
    let ready: Vec<&str> = ready_next(&tasks).iter().map(|t| t.id.as_str()).collect();
    // W3 needs W1.b (done) so it is ready; W2.todo-ready has no deps; W9.waits
    // is blocked by W9.pending; W9.pending is ready at wave 7.
    assert_eq!(ready, vec!["W2.todo-ready", "W3.todo-ready", "W9.pending"]);
}

#[test]
fn unknown_dep_keeps_task_out_of_ready() {
    let text = ledger(&task_block("W4.x", 1, "todo", None, &["W9.nope"]));
    let tasks = parse_ledger(&text).unwrap();
    assert!(!ready_next(&tasks).iter().any(|t| t.id == "W4.x"));
}

#[test]
fn board_groups_by_status_and_filters() {
    let tasks = parse_ledger(FIXTURE).unwrap();
    let all = render_board(&tasks, &Filter::default(), 120);
    assert!(all.contains("ACTIVE"));
    assert!(all.contains("TODO"));
    assert!(all.contains("DONE"));
    assert!(all.contains("READY NEXT"));
    let only_wave_2 = render_board(
        &tasks,
        &Filter {
            wave: Some(2),
            status: None,
        },
        120,
    );
    assert!(only_wave_2.contains("W2.c"));
    assert!(!only_wave_2.contains("W1.b"));
    let only_todo = render_board(
        &tasks,
        &Filter {
            wave: None,
            status: Some(TaskStatus::Todo),
        },
        120,
    );
    assert!(only_todo.contains("W3.todo-ready"));
    assert!(!only_todo.contains("W2.c"));
}

#[test]
fn board_shows_blocked_by_and_truncates_titles() {
    let tasks = parse_ledger(FIXTURE).unwrap();
    let board = render_board(&tasks, &Filter::default(), 100);
    assert!(board.contains("W3.todo-ready"));
    for line in board.lines() {
        assert!(line.chars().count() <= 100, "line over width: {line:?}");
    }
    assert!(board.contains('…'));
}

#[test]
fn board_lists_problems() {
    let text = ledger(&task_block("W4.x", 4, "todo", None, &["W9.nope"]));
    let tasks = parse_ledger(&text).unwrap();
    let board = render_board(&tasks, &Filter::default(), 120);
    assert!(board.contains("PROBLEMS"));
    assert!(board.contains("W9.nope"));
}

#[test]
fn json_has_tasks_problems_and_ready() {
    let text = ledger(&task_block("W4.x", 4, "todo", None, &["W9.nope"]));
    let tasks = parse_ledger(&text).unwrap();
    let out = render_json(&tasks, &Filter::default()).unwrap();
    let value: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(value["tasks"].as_array().unwrap().len() >= 6);
    assert!(!value["problems"].as_array().unwrap().is_empty());
    assert!(value["ready"].is_array());
}

#[test]
fn truncate_marks_cut_text() {
    assert_eq!(truncate("abcdef", 4), "abc…");
    assert_eq!(truncate("abc", 4), "abc");
    assert_eq!(truncate("abcdef", 1), "…");
}
