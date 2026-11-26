#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_harness::testrun::{self, CrateRun, TargetResult};

const SAMPLE: &str = "\
   Compiling metanoia-db v0.1.0 (/x/rust/crates/metanoia-db)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 2.11s
     Running unittests src/lib.rs (target/debug/deps/metanoia_db-4f1e2a.rlib)
running 2 tests
test tests::a ... ok
test tests::b ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

     Running tests/content.rs (target/debug/deps/content-9a8b7c)
running 3 tests
test verse_lookup ... ok
test search_hits ... FAILED
test chapter_count ... ok

failures:

---- search_hits stdout ----
thread 'search_hits' panicked at tests/content.rs:12:5:
assertion failed

failures:
    search_hits

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

error: test failed, to rerun pass `-p metanoia-db --test content`
     Running tests/study.rs (target/debug/deps/study-1c2d3e)
running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests metanoia_db

running 1 test
test src/lib.rs - Foo (line 3) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.20s
";

#[test]
fn parses_each_target_with_counts() {
    let results = testrun::parse_libtest("metanoia-db", SAMPLE);
    let got: Vec<(String, u32, u32)> = results
        .iter()
        .map(|r| (r.id(), r.passed, r.failed))
        .collect();
    assert_eq!(
        got,
        vec![
            ("metanoia-db::lib".to_string(), 2, 0),
            ("metanoia-db::content".to_string(), 2, 1),
            ("metanoia-db::study".to_string(), 0, 0),
            ("metanoia-db::doc".to_string(), 1, 0),
        ]
    );
}

#[test]
fn ignores_cargo_noise_and_unrelated_results() {
    let text = "error[E0425]: cannot find value\n   Compiling x\n";
    assert!(testrun::parse_libtest("x", text).is_empty());
}

#[test]
fn bin_targets_and_benches_are_named() {
    let text = "     Running unittests src/main.rs (target/debug/deps/mh-1)\n\
                test result: ok. 1 passed; 0 failed; 0 ignored\n\
                     Running benches/speed.rs (target/debug/deps/speed-2)\n\
                test result: ok. 9 passed; 0 failed; 0 ignored\n";
    let results = testrun::parse_libtest("metanoia-harness", text);
    // Benches are not test targets: their result line has no header to attach to.
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].target, "bin");
}

#[test]
fn save_and_load_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    assert!(testrun::load_last(dir.path()).unwrap().is_none());
    let runs = vec![
        CrateRun {
            name: "metanoia-db".into(),
            targets: vec![TargetResult {
                crate_name: "metanoia-db".into(),
                target: "content".into(),
                passed: 5,
                failed: 0,
            }],
            build_failed: false,
        },
        CrateRun {
            name: "metanoia-core".into(),
            targets: vec![],
            build_failed: true,
        },
    ];
    let saved = testrun::save_last(dir.path(), &runs, 1234).unwrap();
    assert_eq!(saved.targets.len(), 1);
    assert_eq!(saved.build_failed, vec!["metanoia-core".to_string()]);
    let loaded = testrun::load_last(dir.path()).unwrap().unwrap();
    assert_eq!(loaded, saved);
    assert!(dir.path().join("target/mh/last.json").is_file());
}

#[test]
fn list_crates_reads_workspace_dirs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("crates/zeta")).unwrap();
    std::fs::create_dir_all(dir.path().join("crates/alpha")).unwrap();
    std::fs::write(dir.path().join("crates/alpha/Cargo.toml"), "").unwrap();
    std::fs::write(dir.path().join("crates/zeta/Cargo.toml"), "").unwrap();
    std::fs::create_dir_all(dir.path().join("crates/no-manifest")).unwrap();
    assert_eq!(
        testrun::list_crates(dir.path()).unwrap(),
        vec!["alpha", "zeta"]
    );
}
