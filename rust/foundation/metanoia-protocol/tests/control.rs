#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_protocol::control::{
    decode_line, encode_line, Command, Matcher, Request, Response, TreeNode,
};
use serde_json::{json, Value};

fn every_command() -> Vec<Command> {
    vec![
        Command::Ping,
        Command::State { path: None },
        Command::State {
            path: Some("chapter.ready".into()),
        },
        Command::Dispatch {
            action: json!({"type": "Navigate", "passage": {"book": "John", "chapter": 3}}),
        },
        Command::Click {
            label: "Next chapter".into(),
        },
        Command::Type {
            label: "Search".into(),
            text: "john 3:16".into(),
        },
        Command::Key {
            key: "Enter".into(),
            modifiers: vec!["ctrl".into(), "shift".into()],
        },
        Command::Scroll {
            label: None,
            dy: -120.5,
        },
        Command::Scroll {
            label: Some("verses".into()),
            dy: 3.0,
        },
        Command::Tree,
        Command::Find {
            label: Some("Next".into()),
            role: None,
        },
        Command::Find {
            label: None,
            role: Some("button".into()),
        },
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Variant("ready".into()),
            timeout_ms: 3000,
        },
        Command::WaitFor {
            path: "passage.chapter".into(),
            matcher: Matcher::Equals(json!(4)),
            timeout_ms: 10,
        },
        Command::WaitFor {
            path: "chapter.ready.15.text".into(),
            matcher: Matcher::Contains(json!("For God")),
            timeout_ms: 10,
        },
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Exists,
            timeout_ms: 10,
        },
        Command::Assert {
            path: "passage.chapter".into(),
            matcher: Matcher::Equals(json!(4)),
        },
        Command::Screenshot {
            name: "john4".into(),
        },
        Command::Resize { w: 1280, h: 800 },
        Command::Quit,
    ]
}

#[test]
fn every_command_roundtrips_through_json() {
    for cmd in every_command() {
        let text = serde_json::to_string(&cmd).unwrap();
        let back: Command = serde_json::from_str(&text).unwrap();
        assert_eq!(back, cmd, "roundtrip failed for {text}");
    }
}

#[test]
fn every_command_is_tagged_with_snake_case_cmd_field() {
    let tags: Vec<String> = every_command()
        .iter()
        .map(|c| {
            let v = serde_json::to_value(c).unwrap();
            v["cmd"].as_str().unwrap().to_string()
        })
        .collect();
    let mut uniq = tags.clone();
    uniq.dedup();
    assert!(tags.contains(&"wait_for".to_string()));
    assert!(tags.contains(&"state".to_string()));
    assert!(tags.contains(&"ping".to_string()));
    assert!(tags.contains(&"quit".to_string()));
    assert!(tags.contains(&"tree".to_string()));
    assert!(tags.contains(&"assert".to_string()));
}

#[test]
fn request_and_response_roundtrip() {
    for cmd in every_command() {
        let req = Request { id: 7, cmd };
        let text = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&text).unwrap();
        assert_eq!(back, req);
    }
    let ok = Response {
        id: 1,
        ok: true,
        value: Some(json!({"passage": {"chapter": 4}})),
        error: None,
        frame: 42,
        ms: 3,
    };
    let err = Response {
        id: 2,
        ok: false,
        value: None,
        error: Some("no widget labelled `Next`".into()),
        frame: 43,
        ms: 0,
    };
    for resp in [ok, err] {
        let text = serde_json::to_string(&resp).unwrap();
        let back: Response = serde_json::from_str(&text).unwrap();
        assert_eq!(back, resp);
    }
}

#[test]
fn tree_node_roundtrips_with_children() {
    let node = TreeNode {
        id: 1,
        role: "window".into(),
        label: None,
        value: None,
        bounds: [0.0, 0.0, 1280.0, 800.0],
        enabled: true,
        focused: false,
        children: vec![TreeNode {
            id: 2,
            role: "button".into(),
            label: Some("Next chapter".into()),
            value: Some("".into()),
            bounds: [10.0, 20.5, 100.0, 30.0],
            enabled: false,
            focused: true,
            children: vec![],
        }],
    };
    let text = serde_json::to_string(&node).unwrap();
    let back: TreeNode = serde_json::from_str(&text).unwrap();
    assert_eq!(back, node);
}

#[test]
fn click_request_has_documented_shape() {
    let req = Request {
        id: 1,
        cmd: Command::Click {
            label: "Next chapter".into(),
        },
    };
    assert_eq!(
        serde_json::to_string(&req).unwrap(),
        r#"{"id":1,"cmd":{"cmd":"click","label":"Next chapter"}}"#
    );
}

#[test]
fn other_request_shapes_are_stable() {
    let cases: Vec<(Command, &str)> = vec![
        (Command::Ping, r#"{"cmd":"ping"}"#),
        (
            Command::Key {
                key: "Enter".into(),
                modifiers: vec!["ctrl".into()],
            },
            r#"{"cmd":"key","key":"Enter","modifiers":["ctrl"]}"#,
        ),
        (
            Command::WaitFor {
                path: "chapter".into(),
                matcher: Matcher::Variant("ready".into()),
                timeout_ms: 3000,
            },
            r#"{"cmd":"wait_for","path":"chapter","matcher":{"variant":"ready"},"timeout_ms":3000}"#,
        ),
        (
            Command::Assert {
                path: "passage.chapter".into(),
                matcher: Matcher::Equals(json!(4)),
            },
            r#"{"cmd":"assert","path":"passage.chapter","matcher":{"equals":4}}"#,
        ),
        (Command::State { path: None }, r#"{"cmd":"state"}"#),
    ];
    for (cmd, expected) in cases {
        assert_eq!(serde_json::to_string(&cmd).unwrap(), expected);
    }
}

#[test]
fn response_shapes_are_stable() {
    let ok = Response {
        id: 1,
        ok: true,
        value: Some(json!("ready")),
        error: None,
        frame: 9,
        ms: 2,
    };
    assert_eq!(
        serde_json::to_string(&ok).unwrap(),
        r#"{"id":1,"ok":true,"value":"ready","frame":9,"ms":2}"#
    );
    let err = Response::err(3, "boom", 10, 0);
    assert_eq!(
        serde_json::to_string(&err).unwrap(),
        r#"{"id":3,"ok":false,"error":"boom","frame":10,"ms":0}"#
    );
    // Missing optional fields decode as None.
    let back: Response = serde_json::from_str(r#"{"id":4,"ok":true,"frame":1,"ms":0}"#).unwrap();
    assert_eq!(back.value, None);
    assert_eq!(back.error, None);
}

#[test]
fn encode_line_is_one_newline_terminated_json_line() {
    let req = Request {
        id: 5,
        cmd: Command::Tree,
    };
    let line = encode_line(&req);
    assert!(line.ends_with('\n'));
    assert_eq!(line.matches('\n').count(), 1);
    let back: Request = decode_line(&line).unwrap();
    assert_eq!(back, req);
}

#[test]
fn decode_line_accepts_missing_newline_and_rejects_garbage() {
    let back: Command = decode_line(r#"{"cmd":"quit"}"#).unwrap();
    assert_eq!(back, Command::Quit);
    assert!(decode_line::<Command>("not json\n").is_err());
    let v: Value = decode_line("{\"a\":1}\n").unwrap();
    assert_eq!(v, json!({"a": 1}));
}
