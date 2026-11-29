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

#[test]
fn all_bundled_scenarios_and_usecases_parse_with_valid_actions() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
    let mut stems = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
        let sc = scenario::load(&path)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
        assert_eq!(
            sc.name,
            stem,
            "scenario name mismatch in {}",
            path.display()
        );
        for step in &sc.steps {
            if let StepKind::Dispatch(val) = &step.kind {
                let parsed: Result<metanoia_state::Action, _> = serde_json::from_value(val.clone());
                assert!(
                    parsed.is_ok(),
                    "{} step {} has invalid Action JSON {val}: {:?}",
                    path.display(),
                    step.index,
                    parsed.err()
                );
            }
        }
        stems.push(stem);
    }
    for required in [
        "usecase_u1",
        "usecase_u2",
        "usecase_u3",
        "usecase_u4",
        "usecase_u5",
        "usecase_u6",
        "usecase_u7",
        "usecase_u8",
        "usecase_u9",
        "usecase_u11",
    ] {
        assert!(
            stems.iter().any(|s| s == required),
            "missing required scenario {required}.json in {}",
            dir.display()
        );
    }
}
