#![allow(clippy::print_stdout)]
//! `mh`: migration/test harness CLI. Logic lives in the library; this file
//! parses arguments and prints.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use metanoia_content::sync as content_sync;
use metanoia_harness::app::{
    self, control_command, format_tree, split_words, AppArgs, AppCli, AppCmd, LaunchOpts,
};
use metanoia_harness::legacy::{self, LegacyKind};
use metanoia_harness::parity::{self, Status};
use metanoia_harness::scenario::{self, Scenario};
use metanoia_harness::status::{self, Outcome, StatusReport, ZigGroup};
use metanoia_harness::testrun::{self, CrateRun, LastRun};
use metanoia_harness::ui::{self, Event, RunSummary, DEFAULT_APP};
use metanoia_harness::{agents, bench, build, deps, doctor, icon, tasks};
use metanoia_harness::{find_rust_root, repo_root_of, HarnessError, Result};
use metanoia_protocol::control::{Client, Response, TreeNode};
use owo_colors::OwoColorize;
use std::io::{BufRead, Write};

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
    /// Run desktop UI scenarios from rust/scenarios (over the control socket).
    Ui {
        /// Scenario names; default is every scenario.
        scenarios: Vec<String>,
        /// Desktop app binary (default target/debug/metanoia-desktop).
        #[arg(long)]
        app: Option<PathBuf>,
        /// Use the legacy `--script` replay instead of the control socket.
        #[arg(long)]
        script: bool,
    },
    /// Drive the running desktop app: launch, state, click, tree, repl, ...
    App {
        #[command(flatten)]
        args: AppArgs,
    },
    /// Zig files and LOC grouped by feature.
    Zig,
    /// Legacy removal gate: inventory Zig, Python, and legacy Kotlin files against parity.toml.
    Legacy {
        /// Exit 1 if any scanned legacy file is blocked or unmapped, or LESSONS.md is missing.
        #[arg(long)]
        check: bool,
        /// Filter by legacy kind: zig, python, or kotlin.
        #[arg(long, value_enum)]
        kind: Option<LegacyKindArg>,
        /// Filter to files mapped to a specific parity feature id.
        #[arg(long)]
        feature: Option<String>,
        /// Print JSON report instead of the table.
        #[arg(long)]
        json: bool,
    },
    /// Content ingestion and packaging commands (`mh content sync`).
    Content {
        #[command(subcommand)]
        cmd: ContentCommand,
    },
    /// Task board from rust/migration/tasks.toml: by status, problems, ready next.
    Tasks {
        /// Only tasks in this wave.
        #[arg(long)]
        wave: Option<u32>,
        /// Only tasks with this status: active, review, blocked, todo, done.
        #[arg(long)]
        status: Option<String>,
        /// Print JSON for agents instead of the board.
        #[arg(long)]
        json: bool,
        /// Exit 1 when the ledger has problems.
        #[arg(long)]
        check: bool,
    },
    /// Crate tier rule via cargo metadata: a crate may depend only on equal or lower tiers.
    Deps {
        /// Exit 1 on any tier violation.
        #[arg(long)]
        check: bool,
    },
    /// Toolchain, Android, model, data and disk checks, with fix hints.
    Doctor,
    /// Build the desktop app, the Android JNI library, or the content packs.
    Build {
        #[command(subcommand)]
        target: BuildCommand,
    },
    /// Capture the whole screen to a PNG (macOS). For the app window use `mh app screenshot`.
    Screenshot {
        /// Output file, relative to rust/ unless absolute.
        #[arg(long, default_value = "target/mh/screens/screenshot.png")]
        out: PathBuf,
    },
    /// Write the app icon (.icns) from the legacy gen_icon design. Pure Rust, any OS.
    Icon {
        /// Output path, relative to the repository root.
        #[arg(long, default_value = icon::DEFAULT_OUTPUT)]
        output: PathBuf,
        /// Background colour, hex (0x1A6CF5 or 1A6CF5).
        #[arg(long, value_parser = icon::parse_hex_color, default_value = "1A6CF5")]
        color: u32,
    },
    /// Measure PERF2.app timing budgets (cold shard open, chapter switch, FTS search).
    Bench {
        /// Shard directory with core.db and witness-*.db (default: $METANOIA_CONTENT_DIR).
        #[arg(long, value_name = "DIR")]
        content_dir: Option<PathBuf>,
        /// Iterations per operation (default: 20).
        #[arg(long, default_value_t = bench::DEFAULT_ITERS)]
        iters: usize,
        /// Print JSON report instead of the table.
        #[arg(long)]
        json: bool,
    },
    /// Active ledger tasks with owners, plus running cargo, rustc and metanoia processes.
    Agents,
    /// Adversarial headed QA: seeded sequences, invariant checks, shrunk regressions.
    Qa {
        /// Time budget in minutes.
        #[arg(long, default_value_t = 3)]
        minutes: u64,
        /// Generator seed (default: the current unix time; printed so runs can be repeated).
        #[arg(long)]
        seed: Option<u64>,
        /// Requested for locked screens. Not implemented: the run stays headed and the report says so.
        #[arg(long)]
        headless_fallback: bool,
        /// Desktop app binary (default target/debug/metanoia).
        #[arg(long)]
        app: Option<PathBuf>,
        /// Shard directory with witness-*.db files (default: $METANOIA_CONTENT_DIR).
        #[arg(long)]
        content_dir: Option<PathBuf>,
    },
    /// test, then ui (skipped if the app is not built), then status.
    All {
        /// Desktop app binary (default target/debug/metanoia-desktop).
        #[arg(long)]
        app: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum BuildCommand {
    /// Desktop app (`cargo build -p metanoia-desktop`).
    Desktop {
        #[arg(long)]
        release: bool,
    },
    /// Android JNI library into mobile/app/src/main/jniLibs (`cargo ndk`).
    Android {
        #[arg(long)]
        release: bool,
    },
    /// Content packs: runs `mh content sync` with the arguments that follow.
    Packs {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum LegacyKindArg {
    Zig,
    Python,
    Kotlin,
}

impl From<LegacyKindArg> for LegacyKind {
    fn from(arg: LegacyKindArg) -> Self {
        match arg {
            LegacyKindArg::Zig => LegacyKind::Zig,
            LegacyKindArg::Python => LegacyKind::Python,
            LegacyKindArg::Kotlin => LegacyKind::Kotlin,
        }
    }
}

#[derive(Debug, Subcommand)]
enum ContentCommand {
    /// Reproducible offline-capable content ingestion: fetch/cache, verify sha256, import, shards, packs.
    Sync {
        /// Optional TOML source manifest (defaults to Tier-A: rp2018, web, brenton, strongs).
        #[arg(long, value_name = "FILE.toml")]
        manifest: Option<PathBuf>,
        /// Local source cache directory (default: $METANOIA_CACHE_DIR or target/mh/cache/sources).
        #[arg(long, value_name = "DIR")]
        cache_dir: Option<PathBuf>,
        /// Output directory for corpus.db, shards/, and packs/ (default: target/mh/content).
        #[arg(long, value_name = "DIR")]
        out_dir: Option<PathBuf>,
        /// Offline mode: never hit the network; fail if any enabled source is missing from --cache-dir.
        #[arg(long)]
        offline: bool,
        /// Minimum delay in milliseconds between remote downloads.
        #[arg(long, default_value_t = 500)]
        rate_limit_ms: u64,
        /// Pack version number.
        #[arg(long, default_value_t = 1)]
        version: u32,
        /// Write Android OBB filenames (`patch.<ver>.<pkg>.<pack>.obb`).
        #[arg(long)]
        obb: bool,
        /// Android application package name for OBB filenames.
        #[arg(long, default_value = "com.bytecats.metanoia")]
        pkg: String,
        /// Minimum core version stamped in pack manifests.
        #[arg(long, default_value = "0.1.0")]
        min_core: String,
        /// Build corpus.db and shards only; skip building layer packs.
        #[arg(long)]
        skip_packs: bool,
        /// Only run these source ids (comma separated).
        #[arg(long, value_delimiter = ',')]
        only: Option<Vec<String>>,
        /// Optional Swete OCR work directory (containing `ocr/`) to run Swete assembly.
        #[arg(long, value_name = "DIR")]
        swete_work_dir: Option<PathBuf>,
        /// Also build `local-<id>.db` shards for `local_only = true` manifest entries (never packed).
        #[arg(long)]
        include_local_only: bool,
        /// Print JSON report.
        #[arg(long)]
        json: bool,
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
        Command::Ui {
            scenarios,
            app,
            script,
        } => {
            let app = app.unwrap_or_else(|| rust_root.join(DEFAULT_APP));
            if !app.is_file() {
                return Err(HarnessError::Other(format!(
                    "desktop app not found at {} (build it or pass --app)",
                    app.display()
                )));
            }
            if script {
                cmd_ui(&rust_root, &scenarios, &app)
            } else {
                cmd_ui_control(&rust_root, &scenarios, &app)
            }
        }
        Command::App { args } => cmd_app(&rust_root, &args),
        Command::Qa {
            minutes,
            seed,
            headless_fallback,
            app,
            content_dir,
        } => cmd_qa(
            &rust_root,
            minutes,
            seed,
            headless_fallback,
            app,
            content_dir,
        ),
        Command::Zig => {
            cmd_zig(&rust_root)?;
            Ok(true)
        }
        Command::Legacy {
            check,
            kind,
            feature,
            json,
        } => cmd_legacy(
            &rust_root,
            check,
            kind.map(Into::into),
            feature.as_deref(),
            json,
        ),
        Command::Content { cmd } => cmd_content(&rust_root, cmd),
        Command::Tasks {
            wave,
            status,
            json,
            check,
        } => cmd_tasks(&rust_root, wave, status.as_deref(), json, check),
        Command::Deps { check } => cmd_deps(&rust_root, check),
        Command::Doctor => cmd_doctor(&rust_root),
        Command::Icon { output, color } => cmd_icon(&rust_root, &output, color),
        Command::Build { target } => cmd_build(&rust_root, target),
        Command::Screenshot { out } => cmd_screenshot(&rust_root, &out),
        Command::Bench {
            content_dir,
            iters,
            json,
        } => cmd_bench(content_dir, iters, json),
        Command::Agents => {
            cmd_agents()?;
            Ok(true)
        }
        Command::All { app } => {
            let tests_ok = cmd_test(&rust_root, None)?;
            println!();
            let app = app.unwrap_or_else(|| rust_root.join(DEFAULT_APP));
            let ui_ok = if app.is_file() {
                cmd_ui_control(&rust_root, &[], &app)?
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

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.trim().parse().ok())
        .filter(|w: &usize| *w >= 40)
        .unwrap_or(100)
}

fn cmd_tasks(
    rust_root: &Path,
    wave: Option<u32>,
    status: Option<&str>,
    json: bool,
    check: bool,
) -> Result<bool> {
    let tasks = tasks::load_ledger(&rust_root.join("migration/tasks.toml"))?;
    let filter = tasks::Filter {
        wave,
        status: status.map(str::parse).transpose()?,
    };
    if json {
        println!("{}", tasks::render_json(&tasks, &filter)?);
    } else {
        print!("{}", tasks::render_board(&tasks, &filter, terminal_width()));
    }
    let clean = tasks::analyze(&tasks).problems.is_empty();
    Ok(!check || clean)
}

fn cmd_deps(rust_root: &Path, check: bool) -> Result<bool> {
    let report = deps::load_report(rust_root)?;
    print!("{}", deps::render_report(&report));
    let clean = report.violations.is_empty() && report.unclassified.is_empty();
    Ok(!check || clean)
}

fn cmd_build(rust_root: &Path, target: BuildCommand) -> Result<bool> {
    match target {
        BuildCommand::Desktop { release } => {
            build::run(rust_root, "cargo", &build::desktop_args(release))?;
        }
        BuildCommand::Android { release } => {
            build::run(rust_root, "cargo", &build::android_args(release))?;
        }
        BuildCommand::Packs { args } => {
            let exe = std::env::current_exe().map_err(|e| HarnessError::Other(e.to_string()))?;
            let mut full = vec!["content".to_string(), "sync".to_string()];
            full.extend(args);
            build::run(rust_root, &exe.display().to_string(), &full)?;
        }
    }
    Ok(true)
}

fn cmd_screenshot(rust_root: &Path, out: &Path) -> Result<bool> {
    let out = if out.is_absolute() {
        out.to_path_buf()
    } else {
        rust_root.join(out)
    };
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|source| HarnessError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    let (program, args) =
        build::screenshot_command(std::env::consts::OS, &out).map_err(HarnessError::Other)?;
    build::run(rust_root, &program, &args)?;
    println!("{} {}", "saved".green().bold(), out.display());
    Ok(true)
}

fn cmd_icon(rust_root: &Path, output: &Path, color: u32) -> Result<bool> {
    let path = icon::write_icon(&repo_root_of(rust_root), output, color)?;
    println!("{} {}", "wrote".green().bold(), path.display());
    Ok(true)
}

fn cmd_doctor(rust_root: &Path) -> Result<bool> {
    let repo_root = repo_root_of(rust_root);
    let checks = doctor::run_all(&doctor::RealEnv, &repo_root, rust_root);
    let (text, all_ok) = doctor::render_checks(&checks);
    print!("{text}");
    Ok(all_ok)
}

fn cmd_bench(content_dir: Option<PathBuf>, iters: usize, json: bool) -> Result<bool> {
    let dir = bench::resolve_content_dir(content_dir)?;
    let mut cfg = bench::BenchConfig::new(dir);
    cfg.iters = iters.max(1);
    let report = bench::run_bench(&cfg)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", bench::render_report(&report));
    }
    Ok(report.all_passed)
}

fn cmd_agents() -> Result<()> {
    let rust_root =
        find_rust_root(&std::env::current_dir().map_err(|source| HarnessError::Io {
            path: PathBuf::from("."),
            source,
        })?)?;
    let tasks = tasks::load_ledger(&rust_root.join("migration/tasks.toml"))?;
    let procs = agents::load_procs()?;
    print!(
        "{}",
        agents::render_agents(&tasks, &procs, terminal_width(), std::process::id())
    );
    Ok(())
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

fn cmd_legacy(
    rust_root: &Path,
    check: bool,
    kind: Option<LegacyKind>,
    feature: Option<&str>,
    json: bool,
) -> Result<bool> {
    let repo_root = repo_root_of(rust_root);
    let manifest = load_manifest(rust_root)?;
    let report = legacy::scan_legacy(&repo_root, &manifest, kind, feature)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", legacy::render_report(&report));
    }
    Ok(!check || report.gate_clean())
}

fn cmd_content(rust_root: &Path, cmd: ContentCommand) -> Result<bool> {
    match cmd {
        ContentCommand::Sync {
            manifest,
            cache_dir,
            out_dir,
            offline,
            rate_limit_ms,
            version,
            obb,
            pkg,
            min_core,
            skip_packs,
            only,
            swete_work_dir,
            include_local_only,
            json,
        } => {
            let manifest = match manifest {
                Some(path) => content_sync::load_manifest(&path)?,
                None => content_sync::default_manifest(),
            };
            let cache_dir = cache_dir
                .or_else(|| std::env::var_os("METANOIA_CACHE_DIR").map(PathBuf::from))
                .unwrap_or_else(|| rust_root.join("target/mh/cache/sources"));
            let out_dir = out_dir.unwrap_or_else(|| rust_root.join("target/mh/content"));
            let opts = content_sync::SyncOptions {
                manifest,
                cache_dir,
                out_dir,
                offline,
                rate_limit_ms,
                pack_version: version,
                obb_package: obb.then_some(pkg),
                min_core,
                skip_packs,
                only,
                swete_work_dir,
                include_local_only,
            };
            let report = content_sync::sync(&opts)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for src in &report.sources {
                    println!(
                        "source {:<12} {:?}{}",
                        src.id,
                        src.status,
                        if src.local_only { " (local-only)" } else { "" }
                    );
                }
                println!(
                    "shards: {} file(s) -> {}",
                    report.shard_files.len(),
                    report.shards_dir.display()
                );
                if let Some(n) = report.lexicon_entries {
                    println!("lexicon: {n} entries");
                }
                if !report.local_shards.is_empty() {
                    println!("local-only shards: {}", report.local_shards.len());
                }
                if let Some(sw) = &report.swete {
                    println!(
                        "swete: {} book(s) -> {}",
                        sw.books_assembled,
                        sw.out_dir.display()
                    );
                }
                for pack in &report.packs {
                    println!(
                        "pack {:<20} {} bytes -> {}",
                        pack.pack_id,
                        pack.bytes,
                        pack.path.display()
                    );
                }
            }
            Ok(true)
        }
    }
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
        report_scenario(&summary, &mut scenarios_ok, &mut scenarios_failed);
    }
    print_totals(scenarios_ok, scenarios_failed);
    Ok(scenarios_failed == 0)
}

/// Runs the named scenarios by driving the app over its control socket: one
/// app per scenario, launched with the scenario's window size and a screenshot
/// directory under target/mh/screens/<name>. Returns `Ok(true)` if all passed.
fn cmd_ui_control(rust_root: &Path, names: &[String], app: &Path) -> Result<bool> {
    let selected = if names.is_empty() {
        scenario_names(rust_root)?
    } else {
        names.to_vec()
    };
    let mut scenarios_ok = 0usize;
    let mut scenarios_failed = 0usize;
    for name in &selected {
        let script = rust_root.join("scenarios").join(format!("{name}.json"));
        let scenario = scenario::load(&script)?;
        println!(
            "{} {} ({} steps)",
            "▶".cyan(),
            name.bold(),
            scenario.steps.len()
        );
        let screens = ui::screens_dir(rust_root, name);
        std::fs::create_dir_all(&screens).map_err(|source| HarnessError::Io {
            path: screens.clone(),
            source,
        })?;
        let info = app::launch(
            rust_root,
            &LaunchOpts {
                app: Some(app.to_path_buf()),
                window: scenario.window.map(|(w, h)| format!("{w}x{h}")),
                screens: Some(screens),
                ..LaunchOpts::default()
            },
        )?;
        let summary = app::connect(&info.socket).and_then(|mut client| {
            ui::drive_scenario(&mut client, &scenario, name, |event| {
                print_event(event, &scenario);
            })
        });
        app::stop(&info.socket, std::time::Duration::from_secs(10));
        let summary = summary?;
        report_scenario(&summary, &mut scenarios_ok, &mut scenarios_failed);
    }
    print_totals(scenarios_ok, scenarios_failed);
    Ok(scenarios_failed == 0)
}

fn report_scenario(summary: &RunSummary, ok_count: &mut usize, failed_count: &mut usize) {
    match summary.done {
        Some((passed, failed)) => println!("  {passed} passed, {failed} failed"),
        None => println!("  {}", "no done line from app".red()),
    }
    if summary.ok {
        *ok_count += 1;
        println!("  {}", "PASS".green().bold());
    } else {
        *failed_count += 1;
        println!("  {} (exit {:?})", "FAIL".red().bold(), summary.exit_code);
    }
}

fn print_totals(ok: usize, failed: usize) {
    println!();
    let line = format!("{ok} scenario(s) passed, {failed} failed");
    if failed == 0 {
        println!("{}", line.green().bold());
    } else {
        println!("{}", line.red().bold());
    }
}

fn cmd_qa(
    rust_root: &Path,
    minutes: u64,
    seed: Option<u64>,
    headless_fallback: bool,
    app: Option<PathBuf>,
    content_dir: Option<PathBuf>,
) -> Result<bool> {
    use metanoia_harness::qa::gen::Corpus;
    use metanoia_harness::qa::run::{self as qa_run, QaConfig, EPISODE_LEN, SHRINK_TRIES};
    let seed = seed.unwrap_or_else(qa_run::now_unix);
    let app = app.unwrap_or_else(|| rust_root.join(DEFAULT_APP));
    if !app.is_file() {
        return Err(HarnessError::Other(format!(
            "desktop app not found at {} (build it or pass --app)",
            app.display()
        )));
    }
    let content_dir = content_dir
        .or_else(|| std::env::var_os("METANOIA_CONTENT_DIR").map(PathBuf::from))
        .ok_or_else(|| {
            HarnessError::Other("pass --content-dir DIR (folder with witness-*.db shards)".into())
        })?;
    let corpus = Corpus::load(&content_dir).map_err(HarnessError::Other)?;
    let run_id = qa_run::new_run_id(seed);
    let run_dir = qa_run::run_dir(rust_root, &run_id);
    let cfg = QaConfig {
        rust_root: rust_root.to_path_buf(),
        app,
        content_dir,
        run_dir: run_dir.clone(),
        scenarios_dir: rust_root.join("scenarios/regressions"),
        corpus,
        episode_len: EPISODE_LEN,
        shrink_tries: SHRINK_TRIES,
    };
    println!(
        "{} seed {seed}, {minutes} min, output {}",
        "mh qa".bold(),
        run_dir.display()
    );
    if headless_fallback {
        println!(
            "{} --headless-fallback is not implemented (egui_kittest needs desktop internals); running headed",
            "warning:".yellow().bold()
        );
    }
    let mut progress = |line: String| println!("  {line}");
    let report = qa_run::run_qa(&cfg, &run_id, minutes, seed, &mut progress)?;
    metanoia_harness::qa::report::write_report(&run_dir, &report)?;
    let line = format!(
        "{} episode(s), {} step(s), {} violation(s)",
        report.episodes,
        report.steps,
        report.violations.len()
    );
    if report.violations.is_empty() {
        println!("{}", line.green().bold());
    } else {
        println!("{}", line.red().bold());
    }
    println!("report: {}", run_dir.join("report.md").display());
    Ok(report.violations.is_empty())
}

fn cmd_app(rust_root: &Path, args: &AppArgs) -> Result<bool> {
    app::check_target(args).map_err(HarnessError::Other)?;
    match &args.cmd {
        AppCmd::Launch {
            release,
            app,
            window,
            screens,
        } => {
            let info = app::launch(
                rust_root,
                &LaunchOpts {
                    release: *release,
                    app: app.clone(),
                    window: window.clone(),
                    screens: screens.clone(),
                    socket: args.socket.clone(),
                    ..LaunchOpts::default()
                },
            )?;
            println!(
                "{} pid {} socket {}",
                "launched".green().bold(),
                info.pid,
                info.socket.display()
            );
            Ok(true)
        }
        AppCmd::Repl => repl(rust_root, args),
        cmd => {
            let socket = app::resolve_socket(rust_root, args.socket.as_deref());
            let mut client = app::connect(&socket)?;
            run_one(&mut client, cmd, args.raw)
        }
    }
}

/// Sends one command and prints its result. Returns `Ok(true)` when the app said ok.
fn run_one(client: &mut Client, cmd: &AppCmd, raw: bool) -> Result<bool> {
    let resp = match app::extra_command(cmd) {
        Some((name, args)) => client.call_extra(name, args)?,
        None => {
            let wire = control_command(cmd).map_err(HarnessError::Other)?;
            client.call(wire)?
        }
    };
    print_response(cmd, &resp, raw);
    Ok(resp.ok)
}

fn print_response(cmd: &AppCmd, resp: &Response, raw: bool) {
    if raw {
        println!("{}", serde_json::to_string(resp).unwrap_or_default());
        return;
    }
    if !resp.ok {
        eprintln!(
            "{} {}",
            "error:".red().bold(),
            resp.error.as_deref().unwrap_or("failed")
        );
        return;
    }
    match (&resp.value, cmd) {
        (Some(value), AppCmd::Tree) => match serde_json::from_value::<Vec<TreeNode>>(value.clone())
        {
            Ok(nodes) => print!("{}", format_tree(&nodes)),
            Err(_) => println!(
                "{}",
                serde_json::to_string_pretty(value).unwrap_or_default()
            ),
        },
        (Some(value), _) => println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_default()
        ),
        (None, _) => println!("{}", "ok".green()),
    }
}

/// Interactive driver. One command per line, same syntax as `mh app`.
fn repl(rust_root: &Path, args: &AppArgs) -> Result<bool> {
    let socket = app::resolve_socket(rust_root, args.socket.as_deref());
    let mut client = app::connect(&socket)?;
    let stdin = std::io::stdin();
    loop {
        print!("mh> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let read = stdin
            .lock()
            .read_line(&mut line)
            .map_err(|e| HarnessError::Other(e.to_string()))?;
        if read == 0 {
            break;
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let words = match split_words(text) {
            Ok(words) => words,
            Err(e) => {
                eprintln!("{} {e}", "error:".red().bold());
                continue;
            }
        };
        let parsed =
            match AppCli::try_parse_from(std::iter::once("mh-app".to_string()).chain(words)) {
                Ok(parsed) => parsed,
                Err(e) => {
                    eprintln!("{e}");
                    continue;
                }
            };
        let cmd = &parsed.args.cmd;
        if matches!(cmd, AppCmd::Launch { .. } | AppCmd::Repl) {
            eprintln!("{} not available inside the repl", "error:".red().bold());
            continue;
        }
        let raw = args.raw || parsed.args.raw;
        match run_one(&mut client, cmd, raw) {
            Ok(_) => {}
            Err(e) => eprintln!("{} {e}", "error:".red().bold()),
        }
        if matches!(cmd, AppCmd::Quit) {
            break;
        }
    }
    Ok(true)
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
