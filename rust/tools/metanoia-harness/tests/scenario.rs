#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use metanoia_harness::scenario::{self, Matcher, StepKind};

// Parsing and matcher/path tests live in metanoia-protocol; this checks the
// harness re-exports and its error mapping still work on the bundled scenario.

#[test]
fn parses_reader_navigate_through_harness_reexport() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/reader_navigate.json");
    let s = scenario::load(&path).unwrap();
    assert_eq!(s.name, "reader_navigate");
    assert_eq!(s.steps.len(), 6);
    assert_eq!(
        s.steps[1].kind,
        StepKind::WaitFor {
            path: "chapter".into(),
            matcher: Some(Matcher::Variant("ready".into())),
        }
    );
}

#[test]
fn invalid_file_maps_to_harness_scenario_error() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, r#"{"name":"n","steps":[]}"#).unwrap();
    let err = scenario::load(&bad).unwrap_err();
    assert!(
        matches!(err, metanoia_harness::HarnessError::Scenario { .. }),
        "{err:?}"
    );
}
