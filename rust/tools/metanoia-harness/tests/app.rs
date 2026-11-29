#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;

use clap::Parser;
use metanoia_harness::app::{control_command, format_tree, split_words, AppCli, AppCmd};
use metanoia_harness::scenario;
use metanoia_harness::ui::{self, Event};
use metanoia_protocol::control::{Command, Matcher, Response, TreeNode};
use serde_json::json;

fn parse(args: &[&str]) -> AppCmd {
    let mut full = vec!["mh-app"];
    full.extend_from_slice(args);
    AppCli::try_parse_from(full).expect("parse").args.cmd
}

fn wire(args: &[&str]) -> Command {
    control_command(&parse(args)).expect("map")
}

#[test]
fn simple_commands_map_to_protocol_commands() {
    assert_eq!(wire(&["ping"]), Command::Ping);
    assert_eq!(wire(&["tree"]), Command::Tree);
    assert_eq!(wire(&["quit"]), Command::Quit);
    assert_eq!(
        wire(&["click", "Next chapter"]),
        Command::Click {
            label: "Next chapter".into()
        }
    );
    assert_eq!(
        wire(&["type", "Search", "john 3"]),
        Command::Type {
            label: "Search".into(),
            text: "john 3".into()
        }
    );
    assert_eq!(
        wire(&["screenshot", "after-click"]),
        Command::Screenshot {
            name: "after-click".into()
        }
    );
    assert_eq!(
        wire(&["resize", "800", "600"]),
        Command::Resize { w: 800, h: 600 }
    );
}

#[test]
fn state_takes_an_optional_path() {
    assert_eq!(wire(&["state"]), Command::State { path: None });
    assert_eq!(
        wire(&["state", "chapter.ready"]),
        Command::State {
            path: Some("chapter.ready".into())
        }
    );
}

#[test]
fn dispatch_parses_json_and_rejects_garbage() {
    assert_eq!(
        wire(&["dispatch", r#"{"type":"Navigate"}"#]),
        Command::Dispatch {
            action: json!({"type": "Navigate"})
        }
    );
    assert!(control_command(&parse(&["dispatch", "{nope"])).is_err());
}

#[test]
fn key_collects_repeated_mod_flags() {
    assert_eq!(
        wire(&["key", "Enter", "--mod", "cmd", "--mod", "shift"]),
        Command::Key {
            key: "Enter".into(),
            modifiers: vec!["cmd".into(), "shift".into()]
        }
    );
}

#[test]
fn scroll_accepts_dy_alone_or_label_then_dy() {
    assert_eq!(
        wire(&["scroll", "-120"]),
        Command::Scroll {
            label: None,
            dy: -120.0
        }
    );
    assert_eq!(
        wire(&["scroll", "Reader", "40.5"]),
        Command::Scroll {
            label: Some("Reader".into()),
            dy: 40.5
        }
    );
    assert!(control_command(&parse(&["scroll", "Reader", "far"])).is_err());
}

#[test]
fn find_needs_a_filter() {
    assert_eq!(
        wire(&["find", "--label", "Next"]),
        Command::Find {
            label: Some("Next".into()),
            role: None
        }
    );
    assert_eq!(
        wire(&["find", "--role", "button"]),
        Command::Find {
            label: None,
            role: Some("button".into())
        }
    );
    assert!(control_command(&parse(&["find"])).is_err());
}

#[test]
fn wait_for_builds_each_matcher_and_defaults() {
    assert_eq!(
        wire(&["wait-for", "chapter", "--equals", "4"]),
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Equals(json!(4)),
            timeout_ms: 5000
        }
    );
    assert_eq!(
        wire(&["wait-for", "title", "--equals", "Genesis"]),
        Command::WaitFor {
            path: "title".into(),
            matcher: Matcher::Equals(json!("Genesis")),
            timeout_ms: 5000
        }
    );
    assert_eq!(
        wire(&[
            "wait-for",
            "passage.text",
            "--contains",
            "For God",
            "--timeout",
            "3000"
        ]),
        Command::WaitFor {
            path: "passage.text".into(),
            matcher: Matcher::Contains(json!("For God")),
            timeout_ms: 3000
        }
    );
    assert_eq!(
        wire(&["wait-for", "view", "--variant", "ready"]),
        Command::WaitFor {
            path: "view".into(),
            matcher: Matcher::Variant("ready".into()),
            timeout_ms: 5000
        }
    );
    assert_eq!(
        wire(&["wait-for", "chapter", "--exists"]),
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Exists,
            timeout_ms: 5000
        }
    );
    assert_eq!(
        wire(&["wait-for", "chapter"]),
        Command::WaitFor {
            path: "chapter".into(),
            matcher: Matcher::Exists,
            timeout_ms: 5000
        }
    );
}

#[test]
fn wait_for_rejects_two_matchers() {
    let cmd = parse(&["wait-for", "x", "--equals", "1", "--variant", "a"]);
    assert!(control_command(&cmd).is_err());
}

#[test]
fn launch_and_repl_are_not_control_commands() {
    assert!(control_command(&parse(&["repl"])).is_err());
    assert!(control_command(&parse(&["launch"])).is_err());
}

#[test]
fn global_flags_work_before_and_after_the_subcommand() {
    let before = AppCli::try_parse_from(["mh-app", "--raw", "ping"]).unwrap();
    assert!(before.args.raw);
    let after = AppCli::try_parse_from(["mh-app", "tree", "--socket", "/tmp/x.sock"]).unwrap();
    assert_eq!(after.args.socket.as_deref(), Some(Path::new("/tmp/x.sock")));
}

#[test]
fn split_words_handles_quotes_and_escapes() {
    assert_eq!(
        split_words(r#"click "Next chapter""#).unwrap(),
        vec!["click", "Next chapter"]
    );
    assert_eq!(
        split_words("type 'Search box' 'a b'").unwrap(),
        vec!["type", "Search box", "a b"]
    );
    assert_eq!(
        split_words(r#"dispatch "{\"type\":\"Go\"}""#).unwrap(),
        vec!["dispatch", r#"{"type":"Go"}"#]
    );
    assert_eq!(split_words("  ping   ").unwrap(), vec!["ping"]);
    assert_eq!(split_words(r#"type "" x"#).unwrap(), vec!["type", "", "x"]);
    assert!(split_words(r#"click "open"#).is_err());
}

fn node(
    role: &str,
    label: Option<&str>,
    value: Option<&str>,
    enabled: bool,
    children: Vec<TreeNode>,
) -> TreeNode {
    TreeNode {
        id: 0,
        role: role.into(),
        label: label.map(Into::into),
        value: value.map(Into::into),
        bounds: [0.0, 28.0, 1280.0, 772.0],
        enabled,
        focused: false,
        children,
    }
}

#[test]
fn tree_outline_is_indented_with_role_label_value_and_bounds() {
    let tree = vec![node(
        "window",
        None,
        None,
        true,
        vec![
            node("button", Some("Next chapter"), None, true, vec![]),
            node("textfield", Some("Search"), Some("john"), false, vec![]),
        ],
    )];
    let text = format_tree(&tree);
    assert_eq!(
        text,
        "window [0,28,1280,772]\n  button \"Next chapter\" [0,28,1280,772]\n  textfield \"Search\" = john [0,28,1280,772] (disabled)\n"
    );
}

#[test]
fn scenario_steps_are_driven_over_a_socket() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("fake.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    // Fake app: answers ok for the first request and an error for the second.
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer = stream.try_clone().unwrap();
        let reader = BufReader::new(stream);
        for (i, line) in reader.lines().enumerate() {
            let line = line.unwrap();
            let req: serde_json::Value = serde_json::from_str(&line).unwrap();
            let id = req["id"].as_u64().unwrap();
            let resp = if i == 0 {
                Response::ok(id, None, 7, 3)
            } else {
                Response::err(id, "no widget labelled `Ghost`", 8, 1)
            };
            let mut text = serde_json::to_string(&resp).unwrap();
            text.push('\n');
            writer.write_all(text.as_bytes()).unwrap();
        }
    });

    let scenario = scenario::parse(
        r#"{"name":"demo","steps":[
            {"click":{"label":"Next chapter"}},
            {"click":{"label":"Ghost"}},
            {"click":{"label":"Never"}}
        ]}"#,
    )
    .unwrap();
    let mut client = metanoia_protocol::control::Client::connect(&sock).unwrap();
    client
        .set_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut seen = 0;
    let summary = ui::drive_scenario(&mut client, &scenario, "demo", |_| seen += 1).unwrap();
    drop(client);
    server.join().unwrap();

    assert!(!summary.ok);
    assert_eq!(summary.done, Some((1, 1)));
    assert_eq!(seen, 2, "the third step must not run after a failure");
    assert_eq!(
        summary.events[1],
        Event::Step {
            step: 2,
            ok: false,
            ms: Some(1),
            error: Some("no widget labelled `Ghost`".into())
        }
    );
}
