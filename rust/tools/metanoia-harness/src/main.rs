#![allow(clippy::print_stdout)]
//! `mh`: migration/test harness CLI. Logic lives in the library; this file
//! parses arguments and prints.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use metanoia_harness::parity::{self, Status};
use metanoia_harness::scenario::{self, Scenario};
use metanoia_harness::status::{self, Outcome, StatusReport, ZigGroup};
use metanoia_harness::testrun::{self, CrateRun, LastRun};
use metanoia_harness::ui::{self, Event, DEFAULT_APP};
use metanoia_harness::{find_rust_root, repo_root_of, HarnessError, Result};
use owo_colors::OwoColorize;

#[derive(Debug, Parser)]
#[command(name = "mh", about = "Metanoia migration and test harness")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Migration dashboard: feature table, LOC totals, progress.
    Status,
    /// Run cargo tests per crate and record results.
    Test {
        /// Only this crate (e.g. metanoia-db).
        krate: Option<String>,
    },
    /// Run desktop UI scenarios from rust/scenarios.
    Ui {
        /// Scenario names; default is every scenario.
        scenarios: Vec<String>,
        /// Desktop app binary (default target/debug/metanoia-desktop).
        #[arg(long)]
        app: Option<PathBuf>,
    },
    /// Zig files and LOC grouped by feature.
    Zig,
    /// test, then ui (skipped if the app is not built), then status.
    All {
        /// Desktop app binary (default target/debug/metanoia-desktop).
        #[arg(long)]
        app: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("{} {err}", "mh:".red().bold());
            ExitCode::from(2)
        }
    }
}

/// Returns `Ok(true)` when the command succeeded.
fn run() -> Result<bool> {
    let cli = Cli::parse();
    let cwd = std::env::current_dir().map_err(|source| HarnessError::Io {
        path: PathBuf::from("."),
        source,
    })?;
    let rust_root = find_rust_root(&cwd)?;
    match cli.command {
        Command::Status => {
            cmd_status(&rust_root)?;
            Ok(true)
        }
        Command::Test { krate } => cmd_test(&rust_root, krate.as_deref()),
        Command::Ui { scenarios, app } => {
            let app = app.unwrap_or_else(|| rust_root.join(DEFAULT_APP));
            if !app.is_file() {
                return Err(HarnessError::Other(format!(
                    "desktop app not found at {} (build it or pass --app)",
                    app.display()
                )));
            }
            cmd_ui(&rust_root, &scenarios, &app)
        }
        Command::Zig => {
            cmd_zig(&rust_root)?;
            Ok(true)
        }
        Command::All { app } => {
            let tests_ok = cmd_test(&rust_root, None)?;
            println!();
            let app = app.unwrap_or_else(|| rust_root.join(DEFAULT_APP));
            let ui_ok = if app.is_file() {
                cmd_ui(&rust_root, &[], &app)?
            } else {
                println!(
                    "{} desktop app not built at {}; skipping ui scenarios",
                    "warning:".yellow().bold(),
                    app.display()
                );
                true
            };
            println!();
            cmd_status(&rust_root)?;
            Ok(tests_ok && ui_ok)
        }
    }
}

fn load_manifest(rust_root: &Path) -> Result<parity::Manifest> {
    parity::load(&rust_root.join("migration/parity.toml"))
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cmd_status(rust_root: &Path) -> Result<()> {
    let repo_root = repo_root_of(rust_root);
    let manifest = load_manifest(rust_root)?;
    let last = testrun::load_last(rust_root)?;
    let report = status::build_status(&repo_root, rust_root, &manifest, last.as_ref())?;
    print_status(&report, last.as_ref());
    Ok(())
}

/// Pads plain text to `width` columns (display width is char count here).
fn pad(text: &str, width: usize) -> String {
    let len = text.chars().count();
    format!("{text}{}", " ".repeat(width.saturating_sub(len)))
}

fn status_label(status: Status) -> String {
    let label = status.label();
    match status {
        Status::Todo => label.dimmed().to_string(),
        Status::Porting => label.yellow().to_string(),
        Status::Ported | Status::Verified | Status::ZigRemoved => label.green().to_string(),
    }
}

fn print_status(report: &StatusReport, last: Option<&LastRun>) {
    // Each cell: (plain text, colored text). Widths use the plain text.
    let mut table: Vec<[(String, String); 5]> = Vec::new();
    for row in &report.rows {
        let tests_plain: Vec<String> = row
            .tests
            .iter()
            .map(|t| format!("{} {}", outcome_glyph(t.outcome), t.id))
            .collect();
        let tests_colored: Vec<String> = row
            .tests
            .iter()
            .map(|t| color_outcome(t.outcome, &format!("{} {}", outcome_glyph(t.outcome), t.id)))
            .collect();
        let scen_plain: Vec<String> = row
            .scenarios
            .iter()
            .map(|s| format!("{} {}", if s.exists { "✓" } else { "✗" }, s.name))
            .collect();
        let scen_colored: Vec<String> = row
            .scenarios
            .iter()
            .map(|s| {
                let text = format!("{} {}", if s.exists { "✓" } else { "✗" }, s.name);
                if s.exists {
                    text.green().to_string()
                } else {
                    text.red().to_string()
                }
            })
            .collect();
        table.push([
            (row.id.clone(), row.id.bold().to_string()),
            (row.title.clone(), row.title.clone()),
            (row.status.label().to_string(), status_label(row.status)),
            (tests_plain.join(" "), tests_colored.join(" ")),
            (scen_plain.join(" "), scen_colored.join(" ")),
        ]);
    }
    let headers = ["FEATURE", "TITLE", "STATUS", "TESTS", "SCENARIOS"];
    let mut widths = headers.map(str::len);
    for row in &table {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.0.chars().count());
        }
    }
    let header_line: Vec<String> = headers
        .iter()
        .enumerate()
        .map(|(i, h)| pad(h, widths[i]).bold().to_string())
        .collect();
    println!("{}", header_line.join("  "));
    for row in &table {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(i, (plain, colored))| {
                let fill = " ".repeat(widths[i].saturating_sub(plain.chars().count()));
                format!("{colored}{fill}")
            })
            .collect();
        println!("{}", cells.join("  "));
    }

    println!();
    println!("{}", "Summary".bold());
    println!(
        "  Zig LOC remaining     {}",
        report.zig_loc_remaining.to_string().cyan()
    );
    println!(
        "  Kotlin logic LOC      {}",
        report.kotlin_logic_loc.to_string().cyan()
    );
    println!(
        "  Rust LOC              {}",
        report.rust_loc.to_string().cyan()
    );
    println!(
        "  Features ported+      {}/{} ({:.0}%)",
        report.ported_count,
        report.total,
        report.ported_pct()
    );
    println!(
        "  Progress              {}",
        progress_bar(report.ported_pct(), 30)
    );
    match last {
        Some(run) => println!(
            "  Last test run        {} target(s), at unix {}",
            run.targets.len(),
            run.ran_at_unix
        ),
        None => println!("  Last test run        {}", "none (run `mh test`)".dimmed()),
    }
    if !report.missing.is_empty() {
        println!();
        println!(
            "{} {} manifest path(s) match nothing:",
            "warning:".yellow().bold(),
            report.missing.len()
        );
        for m in &report.missing {
            println!("  {} [{}] {}", m.feature, m.kind, m.pattern);
        }
    }
}

fn outcome_glyph(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Pass => "✓",
        Outcome::Fail => "✗",
        Outcome::NotRun => "·",
    }
}

fn color_outcome(outcome: Outcome, text: &str) -> String {
    match outcome {
        Outcome::Pass => text.green().to_string(),
        Outcome::Fail => text.red().to_string(),
        Outcome::NotRun => text.dimmed().to_string(),
    }
}

/// `[#####-----] 50%`-style bar for a percentage in 0..=100.
fn progress_bar(pct: f64, width: usize) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    // Clamped to 0..=width, so the truncating cast is in range.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    format!(
        "[{}{}]",
        "█".repeat(filled).green(),
        "░".repeat(width - filled).dimmed()
    )
}

fn cmd_test(rust_root: &Path, krate: Option<&str>) -> Result<bool> {
    if let Some(name) = krate {
        if !testrun::list_crates(rust_root)?.iter().any(|c| c == name) {
            return Err(HarnessError::Other(format!("unknown crate `{name}`")));
        }
    }
    println!("{}", "Running cargo test per crate...".bold());
    let runs = testrun::run_tests(rust_root, krate)?;
    testrun::save_last(rust_root, &runs, now_unix())?;
    print_test_runs(&runs);
    let ok = runs
        .iter()
        .all(|r| !r.build_failed && r.targets.iter().all(|t| t.failed == 0));
    let (passed, failed) = runs
        .iter()
        .flat_map(|r| r.targets.iter())
        .fold((0u32, 0u32), |(p, f), t| (p + t.passed, f + t.failed));
    println!();
    let summary = format!("{passed} passed, {failed} failed");
    if ok {
        println!("{}", summary.green().bold());
    } else {
        println!("{}", summary.red().bold());
    }
    Ok(ok)
}

fn print_test_runs(runs: &[CrateRun]) {
    for run in runs {
        if run.build_failed {
            println!("{} {} (build failed)", "✗".red().bold(), run.name.bold());
            continue;
        }
        let failed: u32 = run.targets.iter().map(|t| t.failed).sum();
        let mark = if failed == 0 {
            "✓".green().to_string()
        } else {
            "✗".red().to_string()
        };
        println!("{mark} {}", run.name.bold());
        for t in &run.targets {
            let line = format!(
                "    {:<16} {} passed, {} failed",
                t.target, t.passed, t.failed
            );
            if t.failed == 0 {
                println!("{}", line.dimmed());
            } else {
                println!("{}", line.red());
            }
        }
    }
}

fn cmd_zig(rust_root: &Path) -> Result<()> {
    let repo_root = repo_root_of(rust_root);
    let manifest = load_manifest(rust_root)?;
    let groups = status::zig_report(&repo_root, &manifest)?;
    let mut remaining = 0usize;
    for group in &groups {
        print_zig_group(group, &repo_root);
        if group.is_remaining() {
            remaining += group.total;
        }
    }
    println!();
    println!(
        "{} {}",
        "Remaining Zig LOC:".bold(),
        remaining.to_string().cyan()
    );
    let unmapped = groups
        .iter()
        .filter(|g| g.feature.is_none())
        .map(|g| g.files.len())
        .sum::<usize>();
    if unmapped > 0 {
        println!(
            "{} {unmapped} unmapped Zig file(s)",
            "warning:".yellow().bold()
        );
    }
    Ok(())
}

fn print_zig_group(group: &ZigGroup, repo_root: &Path) {
    let (title, status_text) = match (&group.feature, group.status) {
        (Some(id), Some(status)) => (id.bold().to_string(), status_label(status)),
        _ => ("(unmapped)".yellow().bold().to_string(), String::new()),
    };
    println!("{title} {status_text} {} LOC", group.total);
    for (path, n) in &group.files {
        let rel = path.strip_prefix(repo_root).unwrap_or(path);
        println!("    {:>6}  {}", n, rel.display());
    }
}

fn scenario_names(rust_root: &Path) -> Result<Vec<String>> {
    let dir = rust_root.join("scenarios");
    let mut names = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|source| HarnessError::Io {
        path: dir.clone(),
        source,
    })?;
    for entry in entries {
        let path = entry
            .map_err(|source| HarnessError::Io {
                path: dir.clone(),
                source,
            })?
            .path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                names.push(stem.to_string());
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Runs the named scenarios (or all). Returns `Ok(true)` if all passed.
fn cmd_ui(rust_root: &Path, names: &[String], app: &Path) -> Result<bool> {
    let selected = if names.is_empty() {
        scenario_names(rust_root)?
    } else {
        names.to_vec()
    };
    let mut scenarios_ok = 0usize;
    let mut scenarios_failed = 0usize;
    for name in &selected {
        let script = rust_root.join("scenarios").join(format!("{name}.json"));
        let scenario: Scenario = scenario::load(&script)?;
        println!(
            "{} {} ({} steps)",
            "▶".cyan(),
            name.bold(),
            scenario.steps.len()
        );
        std::fs::create_dir_all(ui::screens_dir(rust_root, name)).map_err(|source| {
            HarnessError::Io {
                path: ui::screens_dir(rust_root, name),
                source,
            }
        })?;
        let summary = ui::run_scenario(app, &script, name, |event| print_event(event, &scenario))?;
        match summary.done {
            Some((passed, failed)) => println!("  {passed} passed, {failed} failed"),
            None => println!("  {}", "no done line from app".red()),
        }
        if summary.ok {
            scenarios_ok += 1;
            println!("  {}", "PASS".green().bold());
        } else {
            scenarios_failed += 1;
            println!("  {} (exit {:?})", "FAIL".red().bold(), summary.exit_code);
        }
    }
    println!();
    let line = format!("{scenarios_ok} scenario(s) passed, {scenarios_failed} failed");
    if scenarios_failed == 0 {
        println!("{}", line.green().bold());
    } else {
        println!("{}", line.red().bold());
    }
    Ok(scenarios_failed == 0)
}

fn print_event(event: &Event, scenario: &Scenario) {
    match event {
        Event::Step {
            step,
            ok,
            ms,
            error,
        } => {
            let kind = scenario
                .steps
                .iter()
                .find(|s| s.index == *step)
                .map_or("?", |s| s.kind.name());
            let timing = ms.map_or(String::new(), |m| format!(" {m}ms"));
            if *ok {
                println!("  {} #{step} {kind}{}", "✓".green(), timing.dimmed());
            } else {
                let why = error.as_deref().unwrap_or("failed");
                println!(
                    "  {} #{step} {kind}{} {}",
                    "✗".red().bold(),
                    timing.dimmed(),
                    why.red()
                );
            }
        }
        Event::Done { .. } => {}
        Event::Other(line) => println!("    {} {}", "│".dimmed(), line.dimmed()),
    }
}
