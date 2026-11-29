//! Invariant checkers for `mh qa`. Pure functions over state JSON, UI tree nodes,
//! the user database, the crash directory and the app log. The driver calls them
//! after every step; each returns zero or more [`Finding`]s.

use std::path::{Path, PathBuf};

use metanoia_protocol::control::TreeNode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::gen::{Corpus, TAB_LABELS};
use super::sqlite;

pub const RESPONSIVE: &str = "responsive";
pub const LAUNCH: &str = "app-launch";
pub const APP_PANIC: &str = "app-no-panic";
pub const STATE_VALID: &str = "state-valid";
pub const NO_FAILED_JOBS: &str = "no-failed-jobs";
pub const DISPATCH_REJECTED: &str = "dispatch-rejected";
pub const UI_PRIMARY: &str = "ui-primary-present";
pub const UI_ENABLED: &str = "ui-tabs-enabled";
pub const UI_BOUNDS: &str = "ui-in-bounds";
pub const UI_OVERLAP: &str = "ui-no-overlap";
pub const USER_DATA: &str = "user-data-persisted";
pub const DB_INTEGRITY: &str = "db-integrity";
pub const CRASH_FILES: &str = "no-crash-files";

/// Top-bar controls that must be present while the reader tab is showing.
pub const TOP_BAR_CONTROLS: [&str; 3] = ["Previous chapter", "Next chapter", "Toggle inspector"];

/// Job fields in state that must never sit in `failed` for valid input.
const JOB_FIELDS: [&str; 7] = [
    "chapter",
    "parallel",
    "search",
    "study",
    "notes_list",
    "library",
    "stats",
];

/// Minimum effective window size (`with_min_inner_size` in the app).
pub const MIN_WINDOW: (f32, f32) = (480.0, 320.0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub invariant: String,
    pub detail: String,
}

impl Finding {
    pub fn new(invariant: &str, detail: impl Into<String>) -> Self {
        Self {
            invariant: invariant.to_string(),
            detail: detail.into(),
        }
    }
}

/// Checks passage validity against the corpus, and that no job is `failed`.
pub fn check_state(state: &Value, corpus: &Corpus) -> Vec<Finding> {
    let mut out = Vec::new();
    let passage = &state["passage"];
    let version = passage["version"].as_str().unwrap_or_default();
    let book = passage["book"].as_str().unwrap_or_default();
    let chapter = passage["chapter"].as_u64().unwrap_or(0);
    match corpus.union.get(book) {
        None => out.push(Finding::new(
            STATE_VALID,
            format!("passage.book `{book}` is not in the content"),
        )),
        Some(union_max) => {
            let max = corpus
                .witnesses
                .get(version)
                .and_then(|books| books.get(book).copied())
                .unwrap_or(*union_max);
            if chapter == 0 || chapter > u64::from(max) {
                out.push(Finding::new(
                    STATE_VALID,
                    format!("passage {book} {chapter} (witness `{version}`) is outside 1..={max}"),
                ));
            }
        }
    }
    for field in JOB_FIELDS {
        if let Some(reason) = state[field].get("failed") {
            out.push(Finding::new(
                NO_FAILED_JOBS,
                format!("job `{field}` failed: {reason}"),
            ));
        }
    }
    if let Some(err) = state["user_error"].as_str() {
        out.push(Finding::new(NO_FAILED_JOBS, format!("user_error: {err}")));
    }
    out
}

/// Note texts in state (`annotations.notes`), used to see acknowledged writes.
pub fn note_contents(state: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(notes) = state["annotations"]["notes"].as_object() {
        for list in notes.values() {
            for note in list.as_array().into_iter().flatten() {
                if let Some(content) = note["content"].as_str() {
                    out.push(content.to_string());
                }
            }
        }
    }
    out
}

/// Clamps a requested window size to what the app actually uses.
pub fn effective_window(requested: (u32, u32)) -> (f32, f32) {
    #[allow(clippy::cast_precision_loss)]
    let (w, h) = (requested.0 as f32, requested.1 as f32);
    (w.max(MIN_WINDOW.0), h.max(MIN_WINDOW.1))
}

fn flatten<'a>(nodes: &'a [TreeNode], out: &mut Vec<&'a TreeNode>) {
    for node in nodes {
        out.push(node);
        flatten(&node.children, out);
    }
}

/// Checks the UI tree: primary controls present and enabled, inside the window,
/// and not overlapping each other. `window` is the effective window size.
/// `active_tab` is the state's `active_tab` (top-bar controls are checked on reader only).
pub fn check_tree(
    nodes: &[TreeNode],
    window: (f32, f32),
    active_tab: Option<&str>,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut flat = Vec::new();
    flatten(nodes, &mut flat);
    let labelled = |label: &str| -> Vec<&TreeNode> {
        flat.iter()
            .copied()
            .filter(|n| n.label.as_deref() == Some(label))
            .collect()
    };

    let mut primary: Vec<(&str, &TreeNode)> = Vec::new();
    for label in TAB_LABELS {
        let found = labelled(label);
        if found.is_empty() {
            out.push(Finding::new(
                UI_PRIMARY,
                format!("rail tab `{label}` is missing"),
            ));
        }
        for node in found {
            if !node.enabled {
                out.push(Finding::new(
                    UI_ENABLED,
                    format!("rail tab `{label}` is disabled"),
                ));
            }
            primary.push((label, node));
        }
    }
    if active_tab == Some("reader") {
        for label in TOP_BAR_CONTROLS {
            let found = labelled(label);
            if found.is_empty() {
                out.push(Finding::new(
                    UI_PRIMARY,
                    format!("top-bar control `{label}` is missing on the reader tab"),
                ));
            }
            for node in found {
                primary.push((label, node));
            }
        }
    }

    let (ww, wh) = window;
    for (label, node) in &primary {
        let [x, y, w, h] = node.bounds;
        let inside = x >= -1.0 && y >= -1.0 && x + w <= ww + 1.0 && y + h <= wh + 1.0;
        if !inside {
            out.push(Finding::new(
                UI_BOUNDS,
                format!("`{label}` at [{x},{y},{w},{h}] is outside the {ww}x{wh} window"),
            ));
        }
    }

    for (i, (la, a)) in primary.iter().enumerate() {
        for (lb, b) in primary.iter().skip(i + 1) {
            if la == lb {
                continue;
            }
            if overlap(a.bounds, b.bounds) {
                out.push(Finding::new(
                    UI_OVERLAP,
                    format!("`{la}` {:?} overlaps `{lb}` {:?}", a.bounds, b.bounds),
                ));
            }
        }
    }
    out
}

/// True when two rectangles share more than 1px in both dimensions.
pub fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    let dx = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let dy = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    dx > 1.0 && dy > 1.0
}

/// Checks `user.db`: integrity, and that every acknowledged note marker is present.
pub fn check_user_db(db: &Path, acked: &[String]) -> Vec<Finding> {
    if !db.exists() {
        if acked.is_empty() {
            return Vec::new();
        }
        return vec![Finding::new(
            USER_DATA,
            format!(
                "{} is missing but {} acknowledged note(s) were written",
                db.display(),
                acked.len()
            ),
        )];
    }
    let mut out = Vec::new();
    match sqlite::query(db, "PRAGMA integrity_check") {
        Ok(text) => {
            if let Some(f) = integrity_finding(&text) {
                out.push(f);
            }
        }
        Err(e) => out.push(Finding::new(DB_INTEGRITY, e)),
    }
    for marker in acked {
        let safe = marker.replace('\'', "''");
        let sql = format!("SELECT COUNT(*) FROM notes WHERE content = '{safe}'");
        match sqlite::query(db, &sql) {
            Ok(count) if count.trim() == "0" => out.push(Finding::new(
                USER_DATA,
                format!("acknowledged note `{marker}` is missing after restart"),
            )),
            Ok(_) => {}
            Err(e) => out.push(Finding::new(USER_DATA, e)),
        }
    }
    out
}

/// `PRAGMA integrity_check` prints `ok` for a healthy database.
pub fn integrity_finding(output: &str) -> Option<Finding> {
    if output.trim() == "ok" {
        None
    } else {
        Some(Finding::new(
            DB_INTEGRITY,
            format!("integrity_check: {}", output.trim()),
        ))
    }
}

/// Relative paths of every file under `dir` (empty when the dir does not exist).
pub fn list_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// Any file whose name mentions a crash is a finding (no panic is injected in QA).
pub fn check_crash_files(files: &[PathBuf]) -> Vec<Finding> {
    files
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_lowercase().contains("crash"))
        })
        .map(|p| Finding::new(CRASH_FILES, format!("crash file written: {}", p.display())))
        .collect()
}

/// A panic in the app log is a finding.
pub fn check_log(text: &str) -> Vec<Finding> {
    match text.lines().find(|l| l.contains("panicked at")) {
        Some(line) => vec![Finding::new(APP_PANIC, line.trim().to_string())],
        None => Vec::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    fn healthy_state() -> Value {
        json!({
            "passage": {"version": "eng-web", "book": "John", "chapter": 3, "verse": null},
            "chapter": "idle", "parallel": "idle", "search": "idle", "study": "idle",
            "notes_list": "idle", "library": "idle", "stats": "idle",
            "user_error": null, "active_tab": "reader",
            "annotations": {"highlights": {}, "notes": {"16": [{"id": 1, "content": "hello", "book": "John", "chapter": 3, "verse": 16, "created_at": ""}]}, "bookmarks": {}},
        })
    }

    fn node(label: &str, bounds: [f32; 4], enabled: bool) -> TreeNode {
        TreeNode {
            id: 0,
            role: "Button".into(),
            label: Some(label.into()),
            value: None,
            bounds,
            enabled,
            focused: false,
            children: Vec::new(),
        }
    }

    /// A tree with every rail tab laid out in a column and the top-bar controls in a row.
    fn healthy_tree() -> Vec<TreeNode> {
        let mut nodes = Vec::new();
        for (i, label) in TAB_LABELS.iter().enumerate() {
            nodes.push(node(label, [8.0, 60.0 + 40.0 * i as f32, 48.0, 36.0], true));
        }
        nodes.push(node("Previous chapter", [300.0, 8.0, 32.0, 32.0], true));
        nodes.push(node("Next chapter", [340.0, 8.0, 32.0, 32.0], true));
        nodes.push(node("Toggle inspector", [1000.0, 8.0, 32.0, 32.0], true));
        nodes
    }

    #[test]
    fn healthy_state_has_no_findings() {
        let corpus = Corpus::fixture();
        assert!(check_state(&healthy_state(), &corpus).is_empty());
    }

    #[test]
    fn unknown_book_and_out_of_range_chapter_are_flagged() {
        let corpus = Corpus::fixture();
        let mut state = healthy_state();
        state["passage"]["book"] = json!("Nowhere");
        let f = check_state(&state, &corpus);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].invariant, STATE_VALID);

        let mut state = healthy_state();
        state["passage"]["chapter"] = json!(22); // John has 21 chapters
        let f = check_state(&state, &corpus);
        assert!(f.iter().any(|x| x.invariant == STATE_VALID), "{f:?}");
    }

    #[test]
    fn failed_job_and_user_error_are_flagged() {
        let corpus = Corpus::fixture();
        let mut state = healthy_state();
        state["search"] = json!({"failed": "fts syntax error near \"\""});
        state["user_error"] = json!("disk full");
        let f = check_state(&state, &corpus);
        assert_eq!(
            f.iter().filter(|x| x.invariant == NO_FAILED_JOBS).count(),
            2
        );
    }

    #[test]
    fn note_contents_reads_annotations() {
        assert_eq!(note_contents(&healthy_state()), vec!["hello".to_string()]);
        assert!(note_contents(&json!({})).is_empty());
    }

    #[test]
    fn healthy_tree_passes() {
        let f = check_tree(&healthy_tree(), (1280.0, 800.0), Some("reader"));
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn missing_tab_and_disabled_tab_are_flagged() {
        let mut nodes = healthy_tree();
        nodes.retain(|n| n.label.as_deref() != Some("Library"));
        nodes.iter_mut().for_each(|n| {
            if n.label.as_deref() == Some("Stats") {
                n.enabled = false;
            }
        });
        let f = check_tree(&nodes, (1280.0, 800.0), Some("reader"));
        assert!(f
            .iter()
            .any(|x| x.invariant == UI_PRIMARY && x.detail.contains("Library")));
        assert!(f
            .iter()
            .any(|x| x.invariant == UI_ENABLED && x.detail.contains("Stats")));
    }

    #[test]
    fn offscreen_control_is_flagged() {
        let mut nodes = healthy_tree();
        nodes.iter_mut().for_each(|n| {
            if n.label.as_deref() == Some("Toggle inspector") {
                n.bounds = [1270.0, 8.0, 32.0, 32.0];
            }
        });
        let f = check_tree(&nodes, (1280.0, 800.0), Some("reader"));
        assert!(f.iter().any(|x| x.invariant == UI_BOUNDS), "{f:?}");
    }

    #[test]
    fn overlapping_controls_are_flagged_but_touching_is_not() {
        assert!(overlap([0.0, 0.0, 10.0, 10.0], [5.0, 5.0, 10.0, 10.0]));
        assert!(!overlap([0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 10.0, 10.0]));
        let mut nodes = healthy_tree();
        nodes.iter_mut().for_each(|n| {
            if n.label.as_deref() == Some("Next chapter") {
                n.bounds = [305.0, 10.0, 32.0, 32.0];
            }
        });
        let f = check_tree(&nodes, (1280.0, 800.0), Some("reader"));
        assert!(f.iter().any(|x| x.invariant == UI_OVERLAP), "{f:?}");
    }

    #[test]
    fn top_bar_only_required_on_reader() {
        let mut nodes = healthy_tree();
        nodes.retain(|n| n.label.as_deref() != Some("Next chapter"));
        assert!(check_tree(&nodes, (1280.0, 800.0), Some("settings")).is_empty());
        let f = check_tree(&nodes, (1280.0, 800.0), Some("reader"));
        assert!(f
            .iter()
            .any(|x| x.invariant == UI_PRIMARY && x.detail.contains("Next chapter")));
    }

    #[test]
    fn effective_window_respects_minimum() {
        assert_eq!(effective_window((320, 240)), (480.0, 320.0));
        assert_eq!(effective_window((1920, 1080)), (1920.0, 1080.0));
    }

    #[test]
    fn integrity_output_parsing() {
        assert!(integrity_finding("ok\n").is_none());
        let f =
            integrity_finding("*** in database main ***\nPage 3 is never used").expect("finding");
        assert_eq!(f.invariant, DB_INTEGRITY);
    }

    #[test]
    fn crash_files_and_log_panics_are_flagged() {
        let files = vec![
            PathBuf::from("/d/telemetry/abc.json"),
            PathBuf::from("/d/crash-1.json"),
        ];
        let f = check_crash_files(&files);
        assert_eq!(f.len(), 1);
        assert!(check_log("ok\nthread 'main' panicked at src/x.rs:1:2\n")[0]
            .detail
            .contains("panicked at"));
        assert!(check_log("all good").is_empty());
    }

    #[test]
    fn missing_user_db_is_only_a_finding_when_writes_were_acked() {
        let db = Path::new("/definitely/not/here/user.db");
        assert!(check_user_db(db, &[]).is_empty());
        let f = check_user_db(db, &["qa-1".to_string()]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].invariant, USER_DATA);
    }
}
