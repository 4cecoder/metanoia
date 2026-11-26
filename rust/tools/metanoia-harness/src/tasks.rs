//! Task ledger (`rust/migration/tasks.toml`): parsing, problem detection,
//! ready-next selection and board rendering for `mh tasks`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{HarnessError, Result};

/// At most this many tasks may be `active` at once.
pub const MAX_ACTIVE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Active,
    Review,
    Blocked,
    Todo,
    Done,
}

impl TaskStatus {
    /// Board order: active first, done last.
    pub const ORDER: [TaskStatus; 5] = [
        TaskStatus::Active,
        TaskStatus::Review,
        TaskStatus::Blocked,
        TaskStatus::Todo,
        TaskStatus::Done,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Active => "active",
            TaskStatus::Review => "review",
            TaskStatus::Blocked => "blocked",
            TaskStatus::Todo => "todo",
            TaskStatus::Done => "done",
        }
    }
}

impl FromStr for TaskStatus {
    type Err = HarnessError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "active" => Ok(TaskStatus::Active),
            "review" => Ok(TaskStatus::Review),
            "blocked" => Ok(TaskStatus::Blocked),
            "todo" => Ok(TaskStatus::Todo),
            "done" => Ok(TaskStatus::Done),
            other => Err(HarnessError::Other(format!(
                "unknown status `{other}` (use active, review, blocked, todo, done)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub wave: u32,
    pub status: TaskStatus,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default, rename = "crate")]
    pub krate: Option<String>,
    #[serde(default)]
    pub deps: Vec<String>,
    #[serde(default)]
    pub accept: Option<String>,
}

#[derive(Deserialize)]
struct Ledger {
    #[serde(default, rename = "task")]
    tasks: Vec<Task>,
}

/// Parses the ledger text. Duplicate ids are kept (they are reported by
/// [`analyze`]), but unknown statuses or missing required fields are errors.
pub fn parse_ledger(text: &str) -> Result<Vec<Task>> {
    let ledger: Ledger = toml::from_str(text)?;
    Ok(ledger.tasks)
}

pub fn load_ledger(path: &Path) -> Result<Vec<Task>> {
    let text = crate::read_to_string(path)?;
    parse_ledger(&text)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    DuplicateId { id: String },
    UnknownDep { task: String, dep: String },
    NoOwner { task: String },
    TooManyActive { count: usize, max: usize },
    ActiveBlocked { task: String, deps: Vec<String> },
}

impl Problem {
    pub fn message(&self) -> String {
        match self {
            Problem::DuplicateId { id } => format!("duplicate id {id}"),
            Problem::UnknownDep { task, dep } => {
                format!("{task} depends on unknown id {dep}")
            }
            Problem::NoOwner { task } => format!("{task} is active with no owner"),
            Problem::TooManyActive { count, max } => {
                format!("{count} tasks active (max {max})")
            }
            Problem::ActiveBlocked { task, deps } => {
                format!("{task} is active but blocked by {}", deps.join(", "))
            }
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Analysis {
    pub problems: Vec<Problem>,
}

/// A dep counts as done when some task with that id has status `done`.
/// Unknown ids are never done.
pub fn unmet_deps(tasks: &[Task], task: &Task) -> Vec<String> {
    task.deps
        .iter()
        .filter(|dep| {
            !tasks
                .iter()
                .any(|t| &t.id == *dep && t.status == TaskStatus::Done)
        })
        .cloned()
        .collect()
}

/// Ledger-wide problems. Todo tasks waiting on unfinished deps are normal
/// and are not problems; an *active* task waiting on them is.
pub fn analyze(tasks: &[Task]) -> Analysis {
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    let mut reported_dup = BTreeSet::new();
    let known: BTreeSet<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    for task in tasks {
        if !seen.insert(task.id.as_str()) && reported_dup.insert(task.id.as_str()) {
            problems.push(Problem::DuplicateId {
                id: task.id.clone(),
            });
        }
    }
    for task in tasks {
        for dep in &task.deps {
            if !known.contains(dep.as_str()) {
                problems.push(Problem::UnknownDep {
                    task: task.id.clone(),
                    dep: dep.clone(),
                });
            }
        }
        if task.status == TaskStatus::Active {
            if task.owner.as_deref().is_none_or(|o| o.trim().is_empty()) {
                problems.push(Problem::NoOwner {
                    task: task.id.clone(),
                });
            }
            let unmet = unmet_deps(tasks, task);
            if !unmet.is_empty() {
                problems.push(Problem::ActiveBlocked {
                    task: task.id.clone(),
                    deps: unmet,
                });
            }
        }
    }
    let active = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Active)
        .count();
    if active > MAX_ACTIVE {
        problems.push(Problem::TooManyActive {
            count: active,
            max: MAX_ACTIVE,
        });
    }
    Analysis { problems }
}

/// Todo tasks whose deps are all done, sorted by wave (ledger order within a wave).
pub fn ready_next(tasks: &[Task]) -> Vec<&Task> {
    let mut ready: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Todo && unmet_deps(tasks, t).is_empty())
        .collect();
    ready.sort_by_key(|t| t.wave);
    ready
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Filter {
    pub wave: Option<u32>,
    pub status: Option<TaskStatus>,
}

impl Filter {
    fn keeps(&self, task: &Task) -> bool {
        self.wave.is_none_or(|w| task.wave == w) && self.status.is_none_or(|s| task.status == s)
    }
}

/// Cuts `text` to at most `max` chars, ending in `…` when cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let kept: String = text.chars().take(max - 1).collect();
    format!("{kept}…")
}

fn pad(text: &str, width: usize) -> String {
    let len = text.chars().count();
    format!("{text}{}", " ".repeat(width.saturating_sub(len)))
}

const OWNER_WIDTH: usize = 16;
const DEPS_WIDTH: usize = 28;
const MIN_TITLE: usize = 16;

/// Renders the board as plain text, `width` columns wide.
pub fn render_board(tasks: &[Task], filter: &Filter, width: usize) -> String {
    let mut out = String::new();
    let id_width = tasks
        .iter()
        .map(|t| t.id.chars().count())
        .max()
        .unwrap_or(4)
        .min(24);
    let fixed = 4 + id_width + 2 + OWNER_WIDTH + 2 + DEPS_WIDTH + 2;
    let title_width = width.saturating_sub(fixed).max(MIN_TITLE);

    for status in TaskStatus::ORDER {
        let rows: Vec<&Task> = tasks
            .iter()
            .filter(|t| t.status == status && filter.keeps(t))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{} ({})", status.label().to_uppercase(), rows.len());
        for task in rows {
            let unmet = unmet_deps(tasks, task);
            let deps_text = if !unmet.is_empty() && task.status != TaskStatus::Done {
                format!("blocked by {}", unmet.join(", "))
            } else {
                task.deps.join(", ")
            };
            let line = format!(
                "  w{:<2} {}  {}  {}  {}",
                task.wave,
                pad(&truncate(&task.id, id_width), id_width),
                pad(&truncate(&task.title, title_width), title_width),
                pad(
                    &truncate(task.owner.as_deref().unwrap_or("-"), OWNER_WIDTH),
                    OWNER_WIDTH
                ),
                truncate(&deps_text, DEPS_WIDTH),
            );
            let _ = writeln!(out, "{}", line.trim_end());
        }
        out.push('\n');
    }

    let analysis = analyze(tasks);
    if analysis.problems.is_empty() {
        out.push_str("PROBLEMS (0)\n  none\n\n");
    } else {
        let _ = writeln!(out, "PROBLEMS ({})", analysis.problems.len());
        for problem in &analysis.problems {
            let _ = writeln!(out, "  ✗ {}", truncate(&problem.message(), width.max(20)));
        }
        out.push('\n');
    }

    let ready: Vec<&Task> = ready_next(tasks)
        .into_iter()
        .filter(|t| filter.wave.is_none_or(|w| t.wave == w))
        .collect();
    let _ = writeln!(out, "READY NEXT ({})", ready.len());
    for task in ready {
        let _ = writeln!(
            out,
            "  w{:<2} {}  {}",
            task.wave,
            task.id,
            truncate(&task.title, width.saturating_sub(10).max(MIN_TITLE))
        );
    }
    out
}

#[derive(Serialize)]
struct JsonTask<'a> {
    #[serde(flatten)]
    task: &'a Task,
    unmet_deps: Vec<String>,
}

#[derive(Serialize)]
struct JsonBoard<'a> {
    tasks: Vec<JsonTask<'a>>,
    problems: Vec<Problem>,
    ready: Vec<&'a str>,
}

/// JSON for agents: filtered tasks with unmet deps, all problems, ready ids.
pub fn render_json(tasks: &[Task], filter: &Filter) -> Result<String> {
    let board = JsonBoard {
        tasks: tasks
            .iter()
            .filter(|t| filter.keeps(t))
            .map(|t| JsonTask {
                task: t,
                unmet_deps: unmet_deps(tasks, t),
            })
            .collect(),
        problems: analyze(tasks).problems,
        ready: ready_next(tasks).iter().map(|t| t.id.as_str()).collect(),
    };
    Ok(serde_json::to_string_pretty(&board)?)
}
