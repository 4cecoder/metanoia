//! Performance benchmarks (`mh bench`) against a sharded content corpus.
//!
//! Measures the `PERF2.app` timing budgets:
//! - Cold shard open (`Corpus::open`) < 300 ms
//! - Chapter switch (`Corpus::chapter`) < 16 ms
//! - FTS search (`Corpus::search`) < 50 ms

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use metanoia_db::corpus::Corpus;
use serde::Serialize;

use crate::{HarnessError, Result};

/// Default timing budgets from `docs/USE_CASES.md` and `PERF2.app`.
pub const DEFAULT_COLD_OPEN_BUDGET_MS: f64 = 300.0;
pub const DEFAULT_CHAPTER_SWITCH_BUDGET_MS: f64 = 16.0;
pub const DEFAULT_FTS_SEARCH_BUDGET_MS: f64 = 50.0;

/// Default number of measured iterations for repeated operations.
pub const DEFAULT_ITERS: usize = 20;

/// Timing budgets in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Budgets {
    pub cold_open_ms: f64,
    pub chapter_switch_ms: f64,
    pub fts_search_ms: f64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            cold_open_ms: DEFAULT_COLD_OPEN_BUDGET_MS,
            chapter_switch_ms: DEFAULT_CHAPTER_SWITCH_BUDGET_MS,
            fts_search_ms: DEFAULT_FTS_SEARCH_BUDGET_MS,
        }
    }
}

/// Configuration for [`run_bench`].
#[derive(Debug, Clone)]
pub struct BenchConfig {
    pub content_dir: PathBuf,
    pub iters: usize,
    pub budgets: Budgets,
}

impl BenchConfig {
    pub fn new(content_dir: PathBuf) -> Self {
        Self {
            content_dir,
            iters: DEFAULT_ITERS,
            budgets: Budgets::default(),
        }
    }
}

/// Summary statistics for one benchmarked operation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BenchMetric {
    pub name: String,
    pub samples: usize,
    pub min_ms: f64,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub budget_ms: f64,
    pub passed: bool,
    pub detail: String,
}

/// Full result of `mh bench`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BenchReport {
    pub content_dir: String,
    pub witnesses: Vec<String>,
    pub metrics: Vec<BenchMetric>,
    pub all_passed: bool,
}

/// Resolves the content shard directory from `--content-dir` or `$METANOIA_CONTENT_DIR`.
pub fn resolve_content_dir(cli: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(dir) = cli {
        return Ok(dir);
    }
    if let Some(env) = std::env::var_os("METANOIA_CONTENT_DIR") {
        if !env.is_empty() {
            return Ok(PathBuf::from(env));
        }
    }
    Err(HarnessError::Other(
        "no shard directory specified: pass --content-dir <DIR> or set METANOIA_CONTENT_DIR".into(),
    ))
}

/// Runs the `PERF2.app` benchmark suite against `config.content_dir`.
pub fn run_bench(config: &BenchConfig) -> Result<BenchReport> {
    if !config.content_dir.is_dir() {
        return Err(HarnessError::Other(format!(
            "content directory does not exist: {}",
            config.content_dir.display()
        )));
    }
    let iters = config.iters.max(1);

    // 1. Cold shard open: open a fresh Corpus handle on each sample (capped at 5 to keep it quick).
    let open_iters = iters.min(5);
    let mut open_samples = Vec::with_capacity(open_iters);
    let mut corpus = None;
    for _ in 0..open_iters {
        let t0 = Instant::now();
        let opened = Corpus::open(&config.content_dir)?;
        open_samples.push(elapsed_ms(t0));
        corpus = Some(opened);
    }
    let corpus = corpus.ok_or_else(|| HarnessError::Other("no corpus opened".into()))?;
    let witnesses = corpus.witness_ids().to_vec();
    let cold_open = summarize(
        "cold_shard_open",
        &open_samples,
        config.budgets.cold_open_ms,
        format!("{} witness shard(s)", witnesses.len()),
    );

    // 2. Chapter switch across representative books and available witnesses.
    let chapter_targets = build_chapter_targets(&corpus);
    if chapter_targets.is_empty() {
        return Err(HarnessError::Other(format!(
            "no witness shards found in {}",
            config.content_dir.display()
        )));
    }
    // Warm up one read per witness so SQLite page cache reflects normal switching.
    for (witness, work, ch) in &chapter_targets {
        let _ = corpus.chapter(witness, work, *ch)?;
    }
    let mut switch_samples = Vec::with_capacity(iters * chapter_targets.len());
    let mut total_verses = 0usize;
    for _ in 0..iters {
        for (witness, work, ch) in &chapter_targets {
            let t0 = Instant::now();
            let verses = corpus.chapter(witness, work, *ch)?;
            switch_samples.push(elapsed_ms(t0));
            total_verses += verses.len();
        }
    }
    let chapter_switch = summarize(
        "chapter_switch",
        &switch_samples,
        config.budgets.chapter_switch_ms,
        format!(
            "{} routes, {} verses read",
            chapter_targets.len(),
            total_verses
        ),
    );

    // 3. FTS search over available witnesses (English + Greek when present).
    let search_targets = build_search_targets(&corpus);
    let mut search_samples = Vec::with_capacity(iters * search_targets.len());
    let mut total_hits = 0usize;
    for _ in 0..iters {
        for (query, witness) in &search_targets {
            let t0 = Instant::now();
            let hits = corpus.search(query, &[witness.as_str()], 50)?;
            search_samples.push(elapsed_ms(t0));
            total_hits += hits.len();
        }
    }
    let fts_search = summarize(
        "fts_search",
        &search_samples,
        config.budgets.fts_search_ms,
        format!(
            "{} queries, {} hits total",
            search_targets.len(),
            total_hits
        ),
    );

    let metrics = vec![cold_open, chapter_switch, fts_search];
    let all_passed = metrics.iter().all(|m| m.passed);
    Ok(BenchReport {
        content_dir: display_path(&config.content_dir),
        witnesses,
        metrics,
        all_passed,
    })
}

fn build_chapter_targets(corpus: &Corpus) -> Vec<(String, &'static str, u32)> {
    let available = corpus.witness_ids();
    let has = |id: &str| available.iter().any(|w| w == id);
    let mut targets = Vec::new();
    if has("eng-web") {
        targets.push(("eng-web".to_string(), "John", 3));
        targets.push(("eng-web".to_string(), "John", 4));
        targets.push(("eng-web".to_string(), "Genesis", 1));
    }
    if has("eng-lxxe") {
        targets.push(("eng-lxxe".to_string(), "Genesis", 1));
        targets.push(("eng-lxxe".to_string(), "Psalms", 22));
    }
    if has("grc-rp2018") {
        targets.push(("grc-rp2018".to_string(), "John", 3));
        targets.push(("grc-rp2018".to_string(), "John", 4));
    }
    if targets.is_empty() {
        if let Some(first) = available.first() {
            targets.push((first.clone(), "John", 3));
        }
    }
    targets
}

fn build_search_targets(corpus: &Corpus) -> Vec<(&'static str, String)> {
    let available = corpus.witness_ids();
    let has = |id: &str| available.iter().any(|w| w == id);
    let mut targets = Vec::new();
    if has("eng-web") {
        targets.push(("living water", "eng-web".to_string()));
        targets.push(("love", "eng-web".to_string()));
    }
    if has("eng-lxxe") {
        targets.push(("shepherd", "eng-lxxe".to_string()));
    }
    if has("grc-rp2018") {
        targets.push(("αγαπη", "grc-rp2018".to_string()));
    }
    if targets.is_empty() {
        if let Some(first) = available.first() {
            targets.push(("love", first.clone()));
        }
    }
    targets
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn display_path(path: &Path) -> String {
    path.display().to_string()
}

/// Computes min, median, p95, max and budget pass/fail from raw sample latencies (ms).
pub fn summarize(name: &str, samples: &[f64], budget_ms: f64, detail: String) -> BenchMetric {
    let mut sorted: Vec<f64> = samples.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let n = sorted.len();
    let min_ms = sorted.first().copied().unwrap_or(0.0);
    let max_ms = sorted.last().copied().unwrap_or(0.0);
    let median_ms = percentile(&sorted, 0.50);
    let p95_ms = percentile(&sorted, 0.95);
    let passed = n > 0 && p95_ms <= budget_ms;
    BenchMetric {
        name: name.to_string(),
        samples: n,
        min_ms,
        median_ms,
        p95_ms,
        max_ms,
        budget_ms,
        passed,
        detail,
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let last = sorted.len() - 1;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let idx = ((last as f64) * p.clamp(0.0, 1.0)).ceil() as usize;
    sorted[idx.min(last)]
}

/// Renders a human-readable budget table for `mh bench`.
pub fn render_report(report: &BenchReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Corpus:    {}", report.content_dir);
    let _ = writeln!(out, "Witnesses: {}", report.witnesses.join(", "));
    out.push('\n');
    let _ = writeln!(
        out,
        "{:<18}  {:>7}  {:>9}  {:>9}  {:>9}  {:>9}  {:>6}  DETAIL",
        "METRIC", "SAMPLES", "MEDIAN ms", "P95 ms", "MAX ms", "BUDGET ms", "STATUS"
    );
    for m in &report.metrics {
        let status = if m.passed { "PASS" } else { "FAIL" };
        let _ = writeln!(
            out,
            "{:<18}  {:>7}  {:>9.2}  {:>9.2}  {:>9.2}  {:>9.1}  {:>6}  {}",
            m.name, m.samples, m.median_ms, m.p95_ms, m.max_ms, m.budget_ms, status, m.detail
        );
    }
    out.push('\n');
    if report.all_passed {
        out.push_str("bench: PASS (all timing budgets met)\n");
    } else {
        let failed = report.metrics.iter().filter(|m| !m.passed).count();
        let _ = writeln!(out, "bench: FAIL ({failed} budget(s) exceeded)");
    }
    out
}
