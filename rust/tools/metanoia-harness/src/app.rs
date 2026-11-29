//! `mh app`: drives the running desktop app over its control socket.
//!
//! Argument-to-command mapping, tree formatting and word splitting are pure
//! and unit-tested. Launch and socket helpers do IO.

use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use metanoia_protocol::control::{Client, Command as Wire, Matcher, TreeNode};
use serde_json::{json, Value};

use crate::ui::DEFAULT_APP;
use crate::{HarnessError, Result};

/// Release build of the desktop app, relative to the rust workspace root.
pub const RELEASE_APP: &str = "target/release/metanoia";
/// Socket used when neither `--socket` nor a launch record is available.
pub const DEFAULT_SOCKET: &str = "target/mh/app.sock";
/// Record of the last launch (pid, socket, app path).
pub const APP_STATE: &str = "target/mh/app.json";
/// Stdout and stderr of the launched app.
pub const APP_LOG: &str = "target/mh/app.log";
pub const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);
const CLIENT_TIMEOUT: Duration = Duration::from_secs(120);

/// Top-level parser for `mh app` arguments, also used by the repl.
#[derive(Debug, Parser)]
#[command(
    name = "mh app",
    about = "Drive the running desktop app over its control socket"
)]
pub struct AppCli {
    #[command(flatten)]
    pub args: AppArgs,
}

/// Global options plus one subcommand. Shared by `mh app` and `mh app repl` lines.
#[derive(Debug, Args, Clone, PartialEq)]
pub struct AppArgs {
    /// Control socket (default: the last launch, else target/mh/app.sock).
    #[arg(long, global = true)]
    pub socket: Option<PathBuf>,
    /// Print the full response line instead of the value.
    #[arg(long, global = true)]
    pub raw: bool,
    /// App to drive: desktop (default) or android (control server not built yet).
    #[arg(long, global = true, value_enum, default_value = "desktop")]
    pub target: Target,
    #[command(subcommand)]
    pub cmd: AppCmd,
}

/// Refuses targets whose control server does not exist yet.
pub fn check_target(args: &AppArgs) -> std::result::Result<(), String> {
    match args.target {
        Target::Desktop => Ok(()),
        Target::Android => Err(
            "the android target has no control server yet (tracked as W9.android-inspect)".into(),
        ),
    }
}

/// Inspection commands that the app serves as extra (non-typed) control commands.
/// Returns the wire name and the JSON arguments, or `None` for typed commands.
pub fn extra_command(cmd: &AppCmd) -> Option<(&'static str, Value)> {
    let mut args = serde_json::Map::new();
    let name = match cmd {
        AppCmd::Events {
            limit,
            kind,
            name,
            failed,
        } => {
            insert_opt(&mut args, "limit", limit.map(Value::from));
            insert_opt(&mut args, "kind", kind.clone().map(Value::from));
            insert_opt(&mut args, "name_prefix", name.clone().map(Value::from));
            if *failed {
                args.insert("ok".to_string(), Value::Bool(false));
            }
            "events"
        }
        AppCmd::Logs { limit } => {
            insert_opt(&mut args, "limit", limit.map(Value::from));
            "logs"
        }
        AppCmd::Crashes => "crashes",
        AppCmd::Crash { id } => {
            args.insert("id".to_string(), Value::from(id.clone()));
            "crash"
        }
        AppCmd::Metrics => "metrics",
        AppCmd::Versions => "versions",
        _ => return None,
    };
    Some((name, Value::Object(args)))
}

fn insert_opt(map: &mut serde_json::Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        map.insert(key.to_string(), value);
    }
}

#[derive(Debug, Subcommand, Clone, PartialEq)]
pub enum AppCmd {
    /// Start the desktop app headed with a control socket, wait for ping.
    Launch {
        /// Use the release build.
        #[arg(long)]
        release: bool,
        /// Desktop binary (default: the debug build).
        #[arg(long)]
        app: Option<PathBuf>,
        /// Initial window size as WxH.
        #[arg(long)]
        window: Option<String>,
        /// Directory for screenshots requested over the socket.
        #[arg(long)]
        screens: Option<PathBuf>,
    },
    /// Liveness check.
    Ping,
    /// Whole app state, or the value at a dotted PATH.
    State { path: Option<String> },
    /// Send a serialized Action (JSON).
    Dispatch { json: String },
    /// Click the widget with accessibility label LABEL.
    Click { label: String },
    /// Type TEXT into the widget with accessibility label LABEL.
    Type { label: String, text: String },
    /// Press a key, with --mod cmd, --mod shift, and so on.
    Key {
        key: String,
        #[arg(long = "mod")]
        modifiers: Vec<String>,
    },
    /// Scroll: `scroll DY` or `scroll LABEL DY`.
    Scroll {
        #[arg(num_args = 1..=2, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Accessibility tree as an indented outline (--raw for JSON).
    Tree,
    /// Widgets matching --label (substring, case-insensitive) and/or --role.
    Find {
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        role: Option<String>,
    },
    /// Poll PATH until the matcher holds or the timeout elapses.
    WaitFor {
        path: String,
        #[arg(long)]
        equals: Option<String>,
        #[arg(long)]
        contains: Option<String>,
        #[arg(long)]
        variant: Option<String>,
        #[arg(long)]
        exists: bool,
        #[arg(long, default_value_t = 5000)]
        timeout: u64,
    },
    /// Save a PNG named NAME in the screenshot directory.
    Screenshot { name: String },
    /// Resize the window to W x H logical pixels.
    Resize { w: u32, h: u32 },
    /// Close the app.
    Quit,
    /// Recent telemetry events, newest first (desktop).
    Events {
        /// Maximum rows (default 100, at most 1000).
        #[arg(long)]
        limit: Option<u64>,
        /// Event kind: action, effect, screen, metric, log, lifecycle.
        #[arg(long)]
        kind: Option<String>,
        /// Only event names starting with this prefix.
        #[arg(long = "name")]
        name: Option<String>,
        /// Only failed events.
        #[arg(long)]
        failed: bool,
    },
    /// Recent log events recorded by telemetry (desktop).
    Logs {
        /// Maximum rows (default 100, at most 1000).
        #[arg(long)]
        limit: Option<u64>,
    },
    /// Pending crash reports (ids for `crash`).
    Crashes,
    /// One crash report by ID, with its last events and redacted snapshot.
    Crash { id: String },
    /// Rolling metrics per event name.
    Metrics,
    /// Version strings the app reports.
    Versions,
    /// Interactive driver: one command per line, same syntax.
    Repl,
}

/// Which app `mh app` drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    Desktop,
    Android,
}

/// Maps a parsed command to the wire command the app executes.
/// `launch` and `repl` are handled by the CLI, so they have no wire form.
pub fn control_command(cmd: &AppCmd) -> std::result::Result<Wire, String> {
    Ok(match cmd {
        AppCmd::Ping => Wire::Ping,
        AppCmd::State { path } => Wire::State { path: path.clone() },
        AppCmd::Dispatch { json } => Wire::Dispatch {
            action: serde_json::from_str(json)
                .map_err(|e| format!("dispatch needs a JSON object: {e}"))?,
        },
        AppCmd::Click { label } => Wire::Click {
            label: label.clone(),
        },
        AppCmd::Type { label, text } => Wire::Type {
            label: label.clone(),
            text: text.clone(),
        },
        AppCmd::Key { key, modifiers } => Wire::Key {
            key: key.clone(),
            modifiers: modifiers.clone(),
        },
        AppCmd::Scroll { args } => {
            let (label, dy) = scroll_args(args)?;
            Wire::Scroll { label, dy }
        }
        AppCmd::Tree => Wire::Tree,
        AppCmd::Find { label, role } => {
            if label.is_none() && role.is_none() {
                return Err("find needs --label or --role".into());
            }
            Wire::Find {
                label: label.clone(),
                role: role.clone(),
            }
        }
        AppCmd::WaitFor {
            path,
            equals,
            contains,
            variant,
            exists,
            timeout,
        } => Wire::WaitFor {
            path: path.clone(),
            matcher: matcher_for(
                equals.as_deref(),
                contains.as_deref(),
                variant.as_deref(),
                *exists,
            )?,
            timeout_ms: *timeout,
        },
        AppCmd::Screenshot { name } => Wire::Screenshot { name: name.clone() },
        AppCmd::Resize { w, h } => Wire::Resize { w: *w, h: *h },
        AppCmd::Quit => Wire::Quit,
        AppCmd::Launch { .. } | AppCmd::Repl => {
            return Err("this command runs from the shell, not over the socket".into())
        }
        AppCmd::Events { .. }
        | AppCmd::Logs { .. }
        | AppCmd::Crashes
        | AppCmd::Crash { .. }
        | AppCmd::Metrics
        | AppCmd::Versions => {
            return Err("inspection commands use extra_command, not the typed wire".into())
        }
    })
}

/// `[DY]` or `[LABEL, DY]`.
pub fn scroll_args(args: &[String]) -> std::result::Result<(Option<String>, f32), String> {
    let parse_dy = |text: &str| {
        text.parse::<f32>()
            .map_err(|_| format!("scroll amount `{text}` is not a number"))
    };
    match args {
        [dy] => Ok((None, parse_dy(dy)?)),
        [label, dy] => Ok((Some(label.clone()), parse_dy(dy)?)),
        _ => Err("scroll takes `DY` or `LABEL DY`".into()),
    }
}

/// Builds the wait matcher from at most one of the four flags. No flag means
/// "the path exists".
pub fn matcher_for(
    equals: Option<&str>,
    contains: Option<&str>,
    variant: Option<&str>,
    exists: bool,
) -> std::result::Result<Matcher, String> {
    let given = [
        equals.is_some(),
        contains.is_some(),
        variant.is_some(),
        exists,
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if given > 1 {
        return Err("use only one of --equals, --contains, --variant, --exists".into());
    }
    if let Some(text) = equals {
        return Ok(Matcher::Equals(parse_value(text)));
    }
    if let Some(text) = contains {
        return Ok(Matcher::Contains(Value::String(text.to_string())));
    }
    if let Some(name) = variant {
        return Ok(Matcher::Variant(name.to_string()));
    }
    Ok(Matcher::Exists)
}

/// JSON if the text parses as JSON (`4`, `true`, `"x"`), else a plain string.
pub fn parse_value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

/// Splits one repl line into words. Supports single and double quotes, and
/// backslash escapes inside double quotes and outside quotes.
pub fn split_words(line: &str) -> std::result::Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            Some(_) => current.push(c),
            None => match c {
                '"' | '\'' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                    in_word = true;
                }
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                }
                _ => {
                    current.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("unterminated quote".into());
    }
    if in_word {
        words.push(current);
    }
    Ok(words)
}

/// Indented outline: `role "label" = value [x,y,w,h]`, with ` (disabled)` when disabled.
pub fn format_tree(nodes: &[TreeNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        write_node(&mut out, node, 0);
    }
    out
}

fn write_node(out: &mut String, node: &TreeNode, depth: usize) {
    let _ = write!(out, "{}{}", "  ".repeat(depth), node.role);
    if let Some(label) = &node.label {
        let _ = write!(out, " \"{label}\"");
    }
    if let Some(value) = &node.value {
        let _ = write!(out, " = {value}");
    }
    let [x, y, w, h] = node.bounds;
    let _ = write!(out, " [{x},{y},{w},{h}]");
    if !node.enabled {
        out.push_str(" (disabled)");
    }
    out.push('\n');
    for child in &node.children {
        write_node(out, child, depth + 1);
    }
}

/// Socket to use: explicit flag, else the last launch record, else the default.
pub fn resolve_socket(rust_root: &Path, explicit: Option<&Path>) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    let recorded = std::fs::read_to_string(rust_root.join(APP_STATE))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.get("socket").and_then(Value::as_str).map(PathBuf::from));
    recorded.unwrap_or_else(|| rust_root.join(DEFAULT_SOCKET))
}

/// Connects to a running app with a generous per-call timeout.
pub fn connect(socket: &Path) -> Result<Client> {
    let mut client = Client::connect(socket).map_err(|e| {
        HarnessError::Other(format!(
            "could not connect to {}: {e} (is the app running? try `mh app launch`)",
            socket.display()
        ))
    })?;
    client.set_timeout(Some(CLIENT_TIMEOUT))?;
    Ok(client)
}

/// True when the socket answers `ping` with ok.
pub fn ping_ok(socket: &Path) -> bool {
    let Ok(mut client) = Client::connect(socket) else {
        return false;
    };
    if client.set_timeout(Some(Duration::from_secs(2))).is_err() {
        return false;
    }
    client.call(Wire::Ping).is_ok_and(|resp| resp.ok)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaunchOpts {
    pub release: bool,
    pub app: Option<PathBuf>,
    pub window: Option<String>,
    pub screens: Option<PathBuf>,
    pub socket: Option<PathBuf>,
    /// `--data-dir` for the app (user.db, settings). Default: the app's own data dir.
    pub data_dir: Option<PathBuf>,
    /// `--content-dir` for the app (shard databases). Default: the app's own search.
    pub content_dir: Option<PathBuf>,
    /// Where the app's stdout and stderr go. Default: `target/mh/app.log`.
    pub log: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaunchInfo {
    pub pid: u32,
    pub socket: PathBuf,
    pub app: PathBuf,
}

/// Starts the desktop app headed with `--control <socket>` and waits for it to
/// answer ping. Records pid and socket in `target/mh/app.json`.
pub fn launch(rust_root: &Path, opts: &LaunchOpts) -> Result<LaunchInfo> {
    let app = opts.app.clone().unwrap_or_else(|| {
        rust_root.join(if opts.release {
            RELEASE_APP
        } else {
            DEFAULT_APP
        })
    });
    if !app.is_file() {
        return Err(HarnessError::Other(format!(
            "desktop app not found at {} (build it or pass --app)",
            app.display()
        )));
    }
    let socket = opts
        .socket
        .clone()
        .unwrap_or_else(|| rust_root.join(DEFAULT_SOCKET));
    let log_path = opts.log.clone().unwrap_or_else(|| rust_root.join(APP_LOG));
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source| HarnessError::Io { path, source }
    };
    if let Some(dir) = log_path.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let log = File::create(&log_path).map_err(io_err(&log_path))?;
    let log_err = log.try_clone().map_err(io_err(&log_path))?;

    let mut cmd = Process::new(&app);
    cmd.arg("--control").arg(&socket);
    if let Some(window) = &opts.window {
        cmd.arg("--window").arg(window);
    }
    if let Some(screens) = &opts.screens {
        cmd.arg("--screens").arg(screens);
    }
    if let Some(data) = &opts.data_dir {
        cmd.arg("--data-dir").arg(data);
    }
    if let Some(content) = &opts.content_dir {
        cmd.arg("--content-dir").arg(content);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    let mut child = cmd.spawn().map_err(io_err(&app))?;

    let deadline = Instant::now() + LAUNCH_TIMEOUT;
    loop {
        if ping_ok(&socket) {
            break;
        }
        if let Some(status) = child.try_wait().map_err(io_err(&app))? {
            return Err(HarnessError::Other(format!(
                "app exited before answering ping ({status}); see {}",
                log_path.display()
            )));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Err(HarnessError::Other(format!(
                "app did not answer ping within {}s; see {}",
                LAUNCH_TIMEOUT.as_secs(),
                log_path.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    let info = LaunchInfo {
        pid: child.id(),
        socket: socket.clone(),
        app: app.clone(),
    };
    let record = json!({
        "pid": info.pid,
        "socket": socket.display().to_string(),
        "app": app.display().to_string(),
        "window": opts.window,
        "screens": opts.screens.as_ref().map(|p| p.display().to_string()),
    });
    let state_path = rust_root.join(APP_STATE);
    if let Some(dir) = state_path.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    std::fs::write(&state_path, serde_json::to_string_pretty(&record)?)
        .map_err(io_err(&state_path))?;
    Ok(info)
}

/// Asks the app to quit and waits until its socket stops answering. Returns
/// `true` if it stopped within `timeout`.
pub fn stop(socket: &Path, timeout: Duration) -> bool {
    if let Ok(mut client) = connect(socket) {
        let _ = client.call(Wire::Quit);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if Client::connect(socket).is_err() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn parse(args: &[&str]) -> AppArgs {
        let mut full = vec!["mh"];
        full.extend_from_slice(args);
        AppCli::try_parse_from(full).unwrap().args
    }

    #[test]
    fn inspect_commands_map_to_extra_names_and_args() {
        let events = parse(&[
            "events", "--limit", "5", "--kind", "action", "--name", "tap.", "--failed",
        ]);
        let (name, args) = extra_command(&events.cmd).expect("events is an extra command");
        assert_eq!(name, "events");
        assert_eq!(
            args,
            json!({ "limit": 5, "kind": "action", "name_prefix": "tap.", "ok": false })
        );

        let (name, args) = extra_command(&parse(&["logs"]).cmd).unwrap();
        assert_eq!((name, args), ("logs", json!({})));

        let (name, args) = extra_command(&parse(&["crash", "crash-1"]).cmd).unwrap();
        assert_eq!((name, args), ("crash", json!({ "id": "crash-1" })));

        for (word, name) in [
            ("crashes", "crashes"),
            ("metrics", "metrics"),
            ("versions", "versions"),
        ] {
            let (got, args) = extra_command(&parse(&[word]).cmd).unwrap();
            assert_eq!((got, args), (name, json!({})));
        }
    }

    #[test]
    fn typed_commands_are_not_extra() {
        assert!(extra_command(&parse(&["ping"]).cmd).is_none());
        assert!(extra_command(&parse(&["tree"]).cmd).is_none());
    }

    #[test]
    fn target_defaults_to_desktop_and_android_is_refused() {
        let desktop = parse(&["ping"]);
        assert_eq!(desktop.target, Target::Desktop);
        assert!(check_target(&desktop).is_ok());

        let android = parse(&["--target", "android", "events"]);
        assert_eq!(android.target, Target::Android);
        let err = check_target(&android).unwrap_err();
        assert!(err.contains("W9.android-inspect"), "{err}");
    }

    #[test]
    fn events_rejects_a_non_numeric_limit_at_parse_time() {
        assert!(AppCli::try_parse_from(["mh", "events", "--limit", "many"]).is_err());
    }
}
