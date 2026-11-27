#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use metanoia_harness::bench::{
    render_report, resolve_content_dir, run_bench, summarize, BenchConfig, Budgets,
};

#[test]
fn bench_runs_against_fixture_shards_and_meets_budgets() {
    let tmp = tempfile::tempdir().unwrap();
    let shards = tmp.path().join("shards");
    metanoia_db::corpus::fixture::write_fixture(&shards).unwrap();

    let mut cfg = BenchConfig::new(shards);
    cfg.iters = 5;
    let report = run_bench(&cfg).unwrap();

    assert_eq!(report.metrics.len(), 3);
    assert_eq!(report.metrics[0].name, "cold_shard_open");
    assert_eq!(report.metrics[1].name, "chapter_switch");
    assert_eq!(report.metrics[2].name, "fts_search");
    assert!(!report.witnesses.is_empty());
    assert!(
        report.all_passed,
        "fixture bench should meet default budgets:\n{}",
        render_report(&report)
    );

    let rendered = render_report(&report);
    assert!(rendered.contains("cold_shard_open"));
    assert!(rendered.contains("chapter_switch"));
    assert!(rendered.contains("fts_search"));
    assert!(rendered.contains("bench: PASS"));

    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("\"all_passed\":true"));
}

#[test]
fn summarize_marks_fail_when_p95_exceeds_budget() {
    let m = summarize("chapter_switch", &[1.0, 2.0, 25.0], 16.0, "test".into());
    assert!(!m.passed);
    assert!((m.min_ms - 1.0).abs() < f64::EPSILON);
    assert!((m.max_ms - 25.0).abs() < f64::EPSILON);

    let ok = summarize("chapter_switch", &[1.0, 2.0, 3.0], 16.0, "test".into());
    assert!(ok.passed);
}

#[test]
fn tight_budget_reports_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let shards = tmp.path().join("shards");
    metanoia_db::corpus::fixture::write_fixture(&shards).unwrap();

    let cfg = BenchConfig {
        content_dir: shards,
        iters: 2,
        budgets: Budgets {
            cold_open_ms: 0.0,
            chapter_switch_ms: 0.0,
            fts_search_ms: 0.0,
        },
    };
    let report = run_bench(&cfg).unwrap();
    assert!(!report.all_passed);
    assert!(render_report(&report).contains("bench: FAIL"));
}

#[test]
fn missing_content_dir_is_an_error() {
    let cfg = BenchConfig::new(PathBuf::from("/nonexistent/metanoia/shards/path"));
    assert!(run_bench(&cfg).is_err());
}

#[test]
fn resolve_content_dir_prefers_cli_argument() {
    let explicit = PathBuf::from("/tmp/explicit-shards");
    let got = resolve_content_dir(Some(explicit.clone())).unwrap();
    assert_eq!(got, explicit);
}
