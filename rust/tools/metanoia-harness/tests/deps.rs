#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_harness::deps::{analyze_metadata, render_report, tier_of_dir};

const METADATA: &str = r#"{
  "workspace_root": "/ws/rust",
  "packages": [
    {"name": "metanoia-core", "manifest_path": "/ws/rust/foundation/metanoia-core/Cargo.toml",
     "dependencies": [
       {"name": "serde", "kind": null, "path": null},
       {"name": "metanoia-assets", "kind": null, "path": "/ws/rust/foundation/metanoia-assets"}
     ]},
    {"name": "metanoia-assets", "manifest_path": "/ws/rust/foundation/metanoia-assets/Cargo.toml",
     "dependencies": []},
    {"name": "metanoia-db", "manifest_path": "/ws/rust/data/metanoia-db/Cargo.toml",
     "dependencies": [
       {"name": "metanoia-core", "kind": null, "path": "/ws/rust/foundation/metanoia-core"},
       {"name": "metanoia-state", "kind": null, "path": "/ws/rust/app/metanoia-state"},
       {"name": "tempfile", "kind": "dev", "path": null}
     ]},
    {"name": "metanoia-state", "manifest_path": "/ws/rust/app/metanoia-state/Cargo.toml",
     "dependencies": [
       {"name": "metanoia-db", "kind": null, "path": "/ws/rust/data/metanoia-db"}
     ]},
    {"name": "metanoia-desktop", "manifest_path": "/ws/rust/apps/metanoia-desktop/Cargo.toml",
     "dependencies": [
       {"name": "metanoia-state", "kind": null, "path": "/ws/rust/app/metanoia-state"}
     ]},
    {"name": "metanoia-harness", "manifest_path": "/ws/rust/tools/metanoia-harness/Cargo.toml",
     "dependencies": [
       {"name": "metanoia-desktop", "kind": "dev", "path": "/ws/rust/apps/metanoia-desktop"}
     ]},
    {"name": "mystery", "manifest_path": "/ws/rust/weird/mystery/Cargo.toml",
     "dependencies": []}
  ]
}"#;

#[test]
fn tier_order_matches_the_rule() {
    assert_eq!(tier_of_dir("foundation"), Some(0));
    assert_eq!(tier_of_dir("data"), Some(1));
    assert_eq!(tier_of_dir("app"), Some(2));
    assert_eq!(tier_of_dir("adapters"), Some(3));
    assert_eq!(tier_of_dir("engines"), Some(4));
    assert_eq!(tier_of_dir("apps"), Some(5));
    assert_eq!(tier_of_dir("tools"), Some(6));
    assert_eq!(tier_of_dir("weird"), None);
}

#[test]
fn data_to_app_is_a_violation_and_app_to_data_is_not() {
    let report = analyze_metadata(METADATA).unwrap();
    assert_eq!(report.violations.len(), 1, "{:?}", report.violations);
    let v = &report.violations[0];
    assert_eq!(v.krate, "metanoia-db");
    assert_eq!(v.dep, "metanoia-state");
    assert_eq!(v.krate_tier, 1);
    assert_eq!(v.dep_tier, 2);
}

#[test]
fn dev_dependencies_and_external_crates_are_ignored() {
    let report = analyze_metadata(METADATA).unwrap();
    let db = report
        .crates
        .iter()
        .find(|c| c.name == "metanoia-db")
        .unwrap();
    assert_eq!(
        db.deps,
        vec!["metanoia-core".to_string(), "metanoia-state".to_string()]
    );
    // harness -> desktop is a dev-dependency, so it is not checked.
    assert!(!report
        .violations
        .iter()
        .any(|v| v.krate == "metanoia-harness"));
    let core = report
        .crates
        .iter()
        .find(|c| c.name == "metanoia-core")
        .unwrap();
    assert_eq!(core.deps, vec!["metanoia-assets".to_string()]);
}

#[test]
fn unclassified_crates_are_reported() {
    let report = analyze_metadata(METADATA).unwrap();
    assert_eq!(report.unclassified, vec!["mystery".to_string()]);
}

#[test]
fn rendered_report_lists_violations() {
    let report = analyze_metadata(METADATA).unwrap();
    let text = render_report(&report);
    assert!(text.contains("metanoia-db"));
    assert!(text.contains("metanoia-state"));
    assert!(text.contains("violation"));
}

#[test]
fn clean_graph_reports_ok() {
    let clean = r#"{"workspace_root":"/ws/rust","packages":[
      {"name":"metanoia-core","manifest_path":"/ws/rust/foundation/metanoia-core/Cargo.toml","dependencies":[]},
      {"name":"metanoia-db","manifest_path":"/ws/rust/data/metanoia-db/Cargo.toml","dependencies":[
        {"name":"metanoia-core","kind":null,"path":"/ws/rust/foundation/metanoia-core"}]}]}"#;
    let report = analyze_metadata(clean).unwrap();
    assert!(report.violations.is_empty());
    assert!(render_report(&report).contains("ok"));
}

#[test]
fn bad_json_is_an_error() {
    assert!(analyze_metadata("{not json").is_err());
}
