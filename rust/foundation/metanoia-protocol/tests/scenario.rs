#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use metanoia_protocol::control::{Command, Matcher};
use metanoia_protocol::scenario::{self, StepKind, DEFAULT_WAIT_TIMEOUT_MS};
use serde_json::json;

fn valid_doc(steps: &str) -> String {
    format!("{{\"name\":\"s\",\"steps\":[{steps}]}}")
}

fn reader_navigate_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/reader_navigate.json")
}

#[test]
fn parses_reader_navigate_spec_example() {
    let s = scenario::load(&reader_navigate_path()).unwrap();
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
fn reader_navigate_converts_to_control_commands() {
    let s = scenario::load(&reader_navigate_path()).unwrap();
    let cmds: Vec<Command> = s.steps.iter().map(|st| st.to_command()).collect();
    assert_eq!(
        cmds[0],
        Command::Dispatch {
            action: json!({"type": "navigate", "passage": {"version": "eng-web", "book": "John", "chapter": 3, "verse": null}}),
        }
    );
    assert_eq!(
        cmds[1],
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Variant("ready".into()),
            timeout_ms: 3000,
        }
    );
    assert_eq!(
        cmds[3],
        Command::Click {
            label: "Next chapter".into()
        }
    );
    assert_eq!(
        cmds[4],
        Command::Assert {
            path: "passage.chapter".into(),
            matcher: Matcher::Equals(json!(4)),
        }
    );
    assert_eq!(
        cmds[5],
        Command::Screenshot {
            name: "john4".into()
        }
    );
}

#[test]
fn wait_for_without_matcher_waits_for_existence_and_default_timeout() {
    let s = scenario::parse(&valid_doc(r#"{"wait_for":{"path":"p"}}"#)).unwrap();
    assert_eq!(
        s.steps[0].to_command(),
        Command::WaitFor {
            path: "p".into(),
            matcher: Matcher::Exists,
            timeout_ms: DEFAULT_WAIT_TIMEOUT_MS,
        }
    );
}

#[test]
fn type_step_converts_to_type_command() {
    let s = scenario::parse(&valid_doc(r#"{"type":{"label":"Search","text":"john"}}"#)).unwrap();
    assert_eq!(
        s.steps[0].to_command(),
        Command::Type {
            label: "Search".into(),
            text: "john".into()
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
fn load_reports_missing_file_and_invalid_scenario() {
    let dir = tempfile::tempdir().unwrap();
    let missing = scenario::load(&dir.path().join("nope.json"));
    assert!(matches!(missing, Err(scenario::LoadError::Io { .. })));
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{}").unwrap();
    match scenario::load(&bad) {
        Err(scenario::LoadError::Invalid { msg, .. }) => assert!(msg.contains("`name`"), "{msg}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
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
fn equals_contains_variant_and_exists_matchers() {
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
    assert!(scenario::check(&state, "n", &Matcher::Exists).is_ok());
    assert!(scenario::check(&state, "nope", &Matcher::Exists).is_err());
    let err = scenario::check(&state, "nope", &Matcher::Equals(json!(1))).unwrap_err();
    assert_eq!(err, "path not found");
}

#[test]
fn matcher_json_shapes_are_stable() {
    assert_eq!(
        serde_json::to_string(&Matcher::Equals(json!(4))).unwrap(),
        r#"{"equals":4}"#
    );
    assert_eq!(
        serde_json::to_string(&Matcher::Contains(json!("x"))).unwrap(),
        r#"{"contains":"x"}"#
    );
    assert_eq!(
        serde_json::to_string(&Matcher::Variant("ready".into())).unwrap(),
        r#"{"variant":"ready"}"#
    );
    assert_eq!(
        serde_json::to_string(&Matcher::Exists).unwrap(),
        r#""exists""#
    );
}

#[test]
fn scroll_step_parses_and_maps_to_control_scroll() {
    let json = r#"{"name":"s","steps":[{"scroll":{"label":"Reader","dy":-1200.0}},{"scroll":{"dy":400}}]}"#;
    let sc = scenario::parse(json).unwrap();
    assert_eq!(sc.steps[0].kind.name(), "scroll");
    match sc.steps[0].to_command() {
        Command::Scroll { label, dy } => {
            assert_eq!(label.as_deref(), Some("Reader"));
            assert!((dy + 1200.0).abs() < f32::EPSILON);
        }
        other => panic!("unexpected {other:?}"),
    }
    match sc.steps[1].to_command() {
        Command::Scroll { label, dy } => {
            assert!(label.is_none());
            assert!((dy - 400.0).abs() < f32::EPSILON);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn resize_key_and_pause_steps_parse_and_map() {
    let json = r#"{"name":"s","steps":[
        {"resize":{"w":900,"h":600}},
        {"key":{"key":"k","modifiers":["cmd","shift"]}},
        {"key":{"key":"Escape"}},
        {"pause":{"ms":60}}]}"#;
    let sc = scenario::parse(json).unwrap();
    let names: Vec<_> = sc.steps.iter().map(|s| s.kind.name()).collect();
    assert_eq!(names, ["resize", "key", "key", "pause"]);
    assert_eq!(sc.steps[0].to_command(), Command::Resize { w: 900, h: 600 });
    assert_eq!(
        sc.steps[1].to_command(),
        Command::Key {
            key: "k".into(),
            modifiers: vec!["cmd".into(), "shift".into()]
        }
    );
    assert_eq!(
        sc.steps[2].to_command(),
        Command::Key {
            key: "Escape".into(),
            modifiers: vec![]
        }
    );
    // A pause is a client-side wait; the app only sees a liveness ping.
    assert_eq!(sc.steps[3].to_command(), Command::Ping);
    assert_eq!(sc.steps[3].kind, StepKind::Pause { ms: 60 });
}

#[test]
fn resize_key_and_pause_reject_bad_payloads() {
    for bad in [
        r#"{"resize":{"w":900}}"#,
        r#"{"resize":{"w":-1,"h":5}}"#,
        r#"{"key":{"modifiers":[]}}"#,
        r#"{"key":{"key":"a","modifiers":"cmd"}}"#,
        r#"{"pause":{"ms":"x"}}"#,
        r#"{"pause":{}}"#,
    ] {
        let json = format!(r#"{{"name":"s","steps":[{bad}]}}"#);
        assert!(scenario::parse(&json).is_err(), "{bad}");
    }
}
