#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use metanoia_control::{ControlError, ControlServer, ControlTarget};
use metanoia_protocol::control::{Client, Command, Matcher, Response, TreeNode};
use serde_json::{json, Value};

struct Fake {
    state: Value,
    tree: Vec<TreeNode>,
    frame: u64,
    screenshots: Vec<PathBuf>,
    resized: Option<(u32, u32)>,
    keys: Vec<String>,
}

fn node(id: u64, role: &str, label: Option<&str>, children: Vec<TreeNode>) -> TreeNode {
    TreeNode {
        id,
        role: role.to_string(),
        label: label.map(str::to_string),
        value: None,
        bounds: [0.0, 0.0, 10.0, 10.0],
        enabled: true,
        focused: false,
        children,
    }
}

fn has_label(nodes: &[TreeNode], label: &str) -> bool {
    nodes
        .iter()
        .any(|n| n.label.as_deref() == Some(label) || has_label(&n.children, label))
}

impl Fake {
    fn new() -> Self {
        Self {
            state: json!({
                "title": "Genesis",
                "chapter": {"ready": 15},
                "ready": false,
                "count": 0
            }),
            tree: vec![node(
                1,
                "window",
                None,
                vec![
                    node(2, "button", Some("Next chapter"), vec![]),
                    node(3, "textfield", Some("Search"), vec![]),
                ],
            )],
            frame: 1,
            screenshots: Vec::new(),
            resized: None,
            keys: Vec::new(),
        }
    }
}

impl ControlTarget for Fake {
    fn state_json(&self) -> Value {
        self.state.clone()
    }
    fn dispatch_json(&mut self, action: Value) -> Result<(), String> {
        if action.get("type") == Some(&json!("Fail")) {
            return Err("rejected".into());
        }
        let count = self.state["count"].as_u64().unwrap_or(0) + 1;
        self.state["count"] = json!(count);
        self.state["last_action"] = action;
        Ok(())
    }
    fn tree(&self) -> Vec<TreeNode> {
        self.tree.clone()
    }
    fn click(&mut self, label: &str) -> Result<(), String> {
        if has_label(&self.tree, label) {
            Ok(())
        } else {
            Err(format!("no widget labelled `{label}`"))
        }
    }
    fn type_text(&mut self, label: &str, _text: &str) -> Result<(), String> {
        if has_label(&self.tree, label) {
            Ok(())
        } else {
            Err(format!("no widget labelled `{label}`"))
        }
    }
    fn key(&mut self, key: &str, modifiers: &[String]) -> Result<(), String> {
        self.keys.push(format!("{}+{}", modifiers.join("+"), key));
        Ok(())
    }
    fn scroll(&mut self, _label: Option<&str>, _dy: f32) -> Result<(), String> {
        Ok(())
    }
    fn screenshot(&mut self, path: &Path) -> Result<(), String> {
        self.screenshots.push(path.to_path_buf());
        Ok(())
    }
    fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        self.resized = Some((w, h));
        Ok(())
    }
    fn frame(&self) -> u64 {
        self.frame
    }
    fn extra(&mut self, cmd: &str, _args: &Value) -> Option<Result<Value, String>> {
        match cmd {
            "metrics" => Some(Ok(json!({"frames": self.frame}))),
            "fail" => Some(Err("boom".into())),
            _ => None,
        }
    }
}

fn client(path: &Path) -> Client {
    let mut c = Client::connect(path).expect("connect");
    c.set_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    c
}

/// Sends one raw NDJSON line (bypassing the typed client) and returns the response.
fn raw_call(path: &Path, line: &str) -> Response {
    let mut stream = UnixStream::connect(path).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    stream
        .write_all(format!("{line}\n").as_bytes())
        .expect("write");
    let mut reader = BufReader::new(stream);
    let mut buf = String::new();
    reader.read_line(&mut buf).expect("read");
    serde_json::from_str(&buf).expect("response json")
}

/// Runs `f` on a client thread while the test thread pumps the server on a
/// fake frame clock.
fn drive<T: Send + 'static>(
    server: &mut ControlServer,
    fake: &mut Fake,
    f: impl FnOnce() -> T + Send + 'static,
) -> T {
    let handle = std::thread::spawn(f);
    while !handle.is_finished() {
        fake.frame += 1;
        server.pump(fake, Duration::from_millis(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    handle.join().expect("client thread panicked")
}

fn bind(dir: &tempfile::TempDir) -> (ControlServer, PathBuf) {
    let sock = dir.path().join("app.sock");
    let server = ControlServer::bind(&sock).expect("bind");
    (server, sock)
}

#[test]
fn ping_answers_ok_with_frame_and_id() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let resp = drive(&mut server, &mut fake, move || {
        client(&sock).call(Command::Ping).unwrap()
    });
    assert!(resp.ok);
    assert_eq!(resp.id, 1);
    assert!(resp.frame >= 1);
    assert!(resp.value.is_none());
}

#[test]
fn state_returns_whole_state_or_dotted_path() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let (whole, path, missing) = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        let whole = c.call(Command::State { path: None }).unwrap();
        let path = c
            .call(Command::State {
                path: Some("chapter.ready".into()),
            })
            .unwrap();
        let missing = c
            .call(Command::State {
                path: Some("nope.at.all".into()),
            })
            .unwrap();
        (whole, path, missing)
    });
    assert_eq!(whole.value.unwrap()["title"], json!("Genesis"));
    assert!(path.ok);
    assert_eq!(path.value, Some(json!(15)));
    assert!(!missing.ok);
    assert!(missing.error.unwrap().contains("not found"));
}

#[test]
fn dispatch_mutates_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let (first, failed) = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        let first = c
            .call(Command::Dispatch {
                action: json!({"type": "Bump"}),
            })
            .unwrap();
        c.call(Command::Dispatch {
            action: json!({"type": "Bump"}),
        })
        .unwrap();
        let failed = c
            .call(Command::Dispatch {
                action: json!({"type": "Fail"}),
            })
            .unwrap();
        (first, failed)
    });
    assert!(first.ok);
    assert_eq!(fake.state["count"], json!(2));
    assert_eq!(fake.state["last_action"], json!({"type": "Bump"}));
    assert!(!failed.ok);
    assert_eq!(failed.error.as_deref(), Some("rejected"));
}

#[test]
fn click_by_label_reports_missing_label() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let (ok, missing) = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        let ok = c
            .call(Command::Click {
                label: "Next chapter".into(),
            })
            .unwrap();
        let missing = c
            .call(Command::Click {
                label: "Ghost".into(),
            })
            .unwrap();
        (ok, missing)
    });
    assert!(ok.ok);
    assert!(!missing.ok);
    assert_eq!(missing.error.as_deref(), Some("no widget labelled `Ghost`"));
}

#[test]
fn wait_for_succeeds_after_several_pumps() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let handle = std::thread::spawn(move || {
        client(&sock)
            .call(Command::WaitFor {
                path: "ready".into(),
                matcher: Matcher::Equals(json!(true)),
                timeout_ms: 5000,
            })
            .unwrap()
    });
    let mut pumps = 0u32;
    while !handle.is_finished() {
        pumps += 1;
        if pumps == 3 {
            fake.state["ready"] = json!(true);
        }
        fake.frame += 1;
        server.pump(&mut fake, Duration::from_millis(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let resp = handle.join().unwrap();
    assert!(resp.ok, "{:?}", resp.error);
    assert!(pumps >= 3);
}

#[test]
fn wait_for_times_out_with_error() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let resp = drive(&mut server, &mut fake, move || {
        client(&sock)
            .call(Command::WaitFor {
                path: "missing".into(),
                matcher: Matcher::Exists,
                timeout_ms: 50,
            })
            .unwrap()
    });
    assert!(!resp.ok);
    assert!(resp.error.unwrap().contains("timed out"));
}

#[test]
fn concurrent_clients_all_get_answers() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let resps = drive(&mut server, &mut fake, move || {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let s = sock.clone();
                std::thread::spawn(move || {
                    let mut c = client(&s);
                    (0..10)
                        .map(|_| c.call(Command::Ping).unwrap())
                        .collect::<Vec<Response>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect::<Vec<Response>>()
    });
    assert_eq!(resps.len(), 40);
    assert!(resps.iter().all(|r| r.ok));
}

#[test]
fn stale_socket_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("regular.sock");
    std::fs::write(&sock, "stale").unwrap();
    assert!(ControlServer::bind(&sock).is_ok());

    let dead = dir.path().join("dead.sock");
    drop(UnixListener::bind(&dead).unwrap());
    assert!(dead.exists());
    assert!(ControlServer::bind(&dead).is_ok());
}

#[test]
fn bind_refuses_when_another_server_is_live() {
    let dir = tempfile::tempdir().unwrap();
    let (_server, sock) = bind(&dir);
    let err = ControlServer::bind(&sock).unwrap_err();
    assert!(matches!(err, ControlError::AlreadyRunning(_)));
}

#[test]
fn responses_carry_frame_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let frames = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        (0..3)
            .map(|_| c.call(Command::Ping).unwrap().frame)
            .collect::<Vec<u64>>()
    });
    assert!(frames[0] >= 1);
    assert!(frames.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn quit_sets_flag() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    assert!(!server.should_quit());
    let resp = drive(&mut server, &mut fake, move || {
        client(&sock).call(Command::Quit).unwrap()
    });
    assert!(resp.ok);
    assert!(server.should_quit());
}

#[test]
fn key_resize_and_scroll_reach_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let resps = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        vec![
            c.call(Command::Key {
                key: "Enter".into(),
                modifiers: vec!["cmd".into()],
            })
            .unwrap(),
            c.call(Command::Resize { w: 800, h: 600 }).unwrap(),
            c.call(Command::Scroll {
                label: None,
                dy: -120.0,
            })
            .unwrap(),
            c.call(Command::Type {
                label: "Search".into(),
                text: "john".into(),
            })
            .unwrap(),
        ]
    });
    assert!(resps.iter().all(|r| r.ok));
    assert_eq!(fake.keys, vec!["cmd+Enter".to_string()]);
    assert_eq!(fake.resized, Some((800, 600)));
}

#[test]
fn screenshot_writes_named_png_and_rejects_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    server.set_screenshot_dir(dir.path().join("shots"));
    let mut fake = Fake::new();
    let (ok, bad) = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        let ok = c
            .call(Command::Screenshot {
                name: "after-click".into(),
            })
            .unwrap();
        let bad = c
            .call(Command::Screenshot {
                name: "../escape".into(),
            })
            .unwrap();
        (ok, bad)
    });
    assert!(ok.ok);
    assert_eq!(
        fake.screenshots,
        vec![dir.path().join("shots").join("after-click.png")]
    );
    assert!(!bad.ok);
}

#[test]
fn find_filters_tree_by_label_and_role() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let (by_label, by_role, none) = drive(&mut server, &mut fake, move || {
        let mut c = client(&sock);
        let by_label = c
            .call(Command::Find {
                label: Some("next".into()),
                role: None,
            })
            .unwrap();
        let by_role = c
            .call(Command::Find {
                label: None,
                role: Some("textfield".into()),
            })
            .unwrap();
        let none = c
            .call(Command::Find {
                label: None,
                role: None,
            })
            .unwrap();
        (by_label, by_role, none)
    });
    let labels = by_label.value.unwrap();
    assert_eq!(labels.as_array().unwrap().len(), 1);
    assert_eq!(labels[0]["label"], json!("Next chapter"));
    assert_eq!(by_role.value.unwrap()[0]["label"], json!("Search"));
    assert!(!none.ok);
}

#[test]
fn tree_command_returns_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let resp = drive(&mut server, &mut fake, move || {
        client(&sock).call(Command::Tree).unwrap()
    });
    let nodes: Vec<TreeNode> = serde_json::from_value(resp.value.unwrap()).unwrap();
    assert_eq!(nodes[0].children.len(), 2);
}

#[test]
fn extra_hook_and_unknown_commands() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let (metrics, fail, unknown, bad_known) = drive(&mut server, &mut fake, move || {
        (
            raw_call(&sock, r#"{"id":9,"cmd":{"cmd":"metrics"}}"#),
            raw_call(&sock, r#"{"id":10,"cmd":{"cmd":"fail"}}"#),
            raw_call(&sock, r#"{"id":11,"cmd":{"cmd":"events","since":0}}"#),
            raw_call(&sock, r#"{"id":12,"cmd":{"cmd":"click"}}"#),
        )
    });
    assert!(metrics.ok);
    assert_eq!(metrics.id, 9);
    assert!(metrics.value.unwrap()["frames"].as_u64().unwrap() >= 1);
    assert_eq!(fail.error.as_deref(), Some("boom"));
    assert!(!unknown.ok);
    assert!(unknown.error.unwrap().contains("unknown command"));
    assert!(!bad_known.ok);
    assert_eq!(bad_known.id, 12);
}

#[test]
fn client_call_extra_reaches_the_extra_hook() {
    let dir = tempfile::tempdir().unwrap();
    let (mut server, sock) = bind(&dir);
    let mut fake = Fake::new();
    let sock_known = sock.clone();
    let resp = drive(&mut server, &mut fake, move || {
        client(&sock_known)
            .call_extra("metrics", json!({}))
            .unwrap()
    });
    assert!(resp.ok);
    assert!(resp.value.unwrap()["frames"].as_u64().is_some());

    let unknown = drive(&mut server, &mut fake, move || {
        client(&sock)
            .call_extra("nope", json!({ "limit": 3 }))
            .unwrap()
    });
    assert!(!unknown.ok);
    assert!(unknown.error.unwrap().contains("unknown command"));
}

#[test]
fn pointer_file_records_socket_and_socket_removed_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("app.sock");
    let pointer = dir.path().join("app.pointer");
    let server = ControlServer::bind_with_pointer(&sock, &pointer).unwrap();
    let text = std::fs::read_to_string(&pointer).unwrap();
    assert_eq!(text.trim(), sock.display().to_string());
    assert_eq!(server.path(), sock.as_path());
    drop(server);
    assert!(!sock.exists());
}
