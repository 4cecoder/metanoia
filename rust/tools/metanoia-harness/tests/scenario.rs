#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use metanoia_harness::scenario::{self, Matcher, StepKind};
use serde_json::json;

fn valid_doc(steps: &str) -> String {
    format!("{{\"name\":\"s\",\"steps\":[{steps}]}}")
}

#[test]
fn parses_reader_navigate_spec_example() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/reader_navigate.json");
    let s = scenario::load(&path).unwrap();
    assert_eq!(s.name, "reader_navigate");
    assert_eq!(s.window, Some((1280, 800)));
    assert_eq!(s.step_delay_ms, Some(400));
    let kinds: Vec<&str> = s.steps.iter().map(|st| st.kind.name()).collect();
    assert_eq!(
        kinds,
        vec![
            "dispatch",
            "wait_for",
            "assert",
            "click",
            "assert",
            "screenshot"
        ]
    );
    assert_eq!(s.steps[1].timeout_ms, Some(3000));
    assert_eq!(s.steps[1].index, 2);
    assert_eq!(
        s.steps[1].kind,
        StepKind::WaitFor {
            path: "chapter".into(),
            matcher: Some(Matcher::Variant("ready".into())),
        }
    );
    assert_eq!(
        s.steps[2].kind,
        StepKind::Assert {
            path: "chapter.ready.15.text".into(),
            matcher: Matcher::Contains(json!("For God so loved")),
        }
    );
}

#[test]
fn rejects_unknown_action() {
    let err = scenario::parse(&valid_doc(r#"{"jump":{}}"#)).unwrap_err();
    assert!(err.contains("unknown key `jump`"), "{err}");
}

#[test]
fn rejects_step_with_two_actions_or_none() {
    let two =
        scenario::parse(&valid_doc(r#"{"click":{"label":"a"},"screenshot":"x"}"#)).unwrap_err();
    assert!(two.contains("exactly one action"), "{two}");
    let none = scenario::parse(&valid_doc(r#"{"timeout_ms":5}"#)).unwrap_err();
    assert!(none.contains("found 0"), "{none}");
}

#[test]
fn rejects_bad_payloads() {
    let no_label = scenario::parse(&valid_doc(r#"{"click":{}}"#)).unwrap_err();
    assert!(no_label.contains("`label`"), "{no_label}");
    let no_matcher = scenario::parse(&valid_doc(r#"{"assert":{"path":"a"}}"#)).unwrap_err();
    assert!(no_matcher.contains("needs one of"), "{no_matcher}");
    let two_matchers = scenario::parse(&valid_doc(
        r#"{"assert":{"path":"a","equals":1,"contains":"x"}}"#,
    ))
    .unwrap_err();
    assert!(two_matchers.contains("only one"), "{two_matchers}");
    let empty_shot = scenario::parse(&valid_doc(r#"{"screenshot":""}"#)).unwrap_err();
    assert!(empty_shot.contains("screenshot"), "{empty_shot}");
}

#[test]
fn rejects_missing_name_steps_and_empty_steps() {
    assert!(scenario::parse(r#"{"steps":[{"screenshot":"a"}]}"#).is_err());
    assert!(scenario::parse(r#"{"name":"n","steps":[]}"#).is_err());
    assert!(scenario::parse(r#"{"name":"n"}"#).is_err());
    assert!(scenario::parse("not json").is_err());
}

#[test]
fn accepts_all_six_kinds() {
    let text = valid_doc(
        r#"{"dispatch":{"type":"X"}},
           {"wait_for":{"path":"p"}},
           {"assert":{"path":"p","variant":"idle"}},
           {"click":{"label":"Go"}},
           {"type":{"label":"Search","text":"john"}},
           {"screenshot":"shot"}"#,
    );
    let s = scenario::parse(&text).unwrap();
    assert_eq!(s.steps.len(), 6);
    assert_eq!(
        s.steps[1].kind,
        StepKind::WaitFor {
            path: "p".into(),
            matcher: None
        }
    );
}

#[test]
fn eval_path_walks_objects_and_arrays() {
    let state = json!({"chapter": {"ready": {"15": {"text": "For God"}}}, "passage": {"chapter": 3}, "list": ["a", "b"]});
    assert_eq!(
        scenario::eval_path(&state, "chapter.ready.15.text"),
        Some(&json!("For God"))
    );
    assert_eq!(scenario::eval_path(&state, "list.1"), Some(&json!("b")));
    assert_eq!(
        scenario::eval_path(&state, "passage.chapter"),
        Some(&json!(3))
    );
    assert_eq!(scenario::eval_path(&state, "missing.x"), None);
    assert_eq!(scenario::eval_path(&state, "list.9"), None);
    assert_eq!(scenario::eval_path(&state, "list.x"), None);
    assert_eq!(scenario::eval_path(&state, "passage.chapter.deeper"), None);
    assert_eq!(scenario::eval_path(&state, ""), Some(&state));
}

#[test]
fn equals_contains_and_variant_matchers() {
    let state =
        json!({"job": "idle", "ready": {"text": "For God so loved"}, "nums": [1, 2, 3], "n": 4});
    assert!(scenario::check(&state, "n", &Matcher::Equals(json!(4))).is_ok());
    assert!(scenario::check(&state, "n", &Matcher::Equals(json!(5))).is_err());
    assert!(scenario::check(&state, "ready.text", &Matcher::Contains(json!("God"))).is_ok());
    assert!(scenario::check(&state, "ready.text", &Matcher::Contains(json!("Jesus"))).is_err());
    assert!(scenario::check(&state, "nums", &Matcher::Contains(json!(2))).is_ok());
    assert!(scenario::check(&state, "n", &Matcher::Contains(json!(2))).is_err());
    assert!(scenario::check(&state, "job", &Matcher::Variant("idle".into())).is_ok());
    let loading = json!({"job": {"ready": {"x": 1}}});
    assert!(scenario::check(&loading, "job", &Matcher::Variant("ready".into())).is_ok());
    assert!(scenario::check(&loading, "job", &Matcher::Variant("failed".into())).is_err());
    let err = scenario::check(&state, "nope", &Matcher::Equals(json!(1))).unwrap_err();
    assert_eq!(err, "path not found");
}
