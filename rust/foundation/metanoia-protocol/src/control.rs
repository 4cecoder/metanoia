//! Wire types for the desktop app-control protocol.
//!
//! Transport is newline-delimited JSON (NDJSON) over a Unix domain socket.
//! The client writes one [`Request`] per line and reads one [`Response`] per
//! line, in order. Commands run on the app's UI thread between frames.
//!
//! # Wire shapes
//!
//! A request wraps a command. The command is internally tagged by `"cmd"`
//! (snake_case):
//!
//! ```text
//! {"id":1,"cmd":{"cmd":"click","label":"Next chapter"}}
//! {"id":2,"cmd":{"cmd":"ping"}}
//! {"id":3,"cmd":{"cmd":"wait_for","path":"chapter","matcher":{"variant":"ready"},"timeout_ms":3000}}
//! {"id":4,"cmd":{"cmd":"key","key":"Enter","modifiers":["ctrl"]}}
//! ```
//!
//! Every response carries `id`, `ok`, `frame` (the UI frame number the command
//! ran on) and `ms` (handler time). `value` is present on success when there
//! is data to return; `error` is present on failure:
//!
//! ```text
//! {"id":1,"ok":true,"value":"ready","frame":9,"ms":2}
//! {"id":3,"ok":false,"error":"no widget labelled `Next`","frame":10,"ms":0}
//! ```
//!
//! Matchers (used by `wait_for` and `assert`) are externally tagged:
//! `{"equals":4}`, `{"contains":"For God"}`, `{"variant":"ready"}`, or the
//! bare string `"exists"` (the path resolves to a non-null value).
//!
//! # Client
//!
//! [`Client`] is a blocking helper for CLI and harness use. It assigns
//! increasing request ids starting at 1 and verifies each response echoes
//! the id it was sent with.

use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::Path;
#[cfg(unix)]
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Expected value at a path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Matcher {
    /// Exact JSON equality.
    Equals(Value),
    /// String substring, or array element equality.
    Contains(Value),
    /// Enum tag: a bare string (`"idle"`) or the single key of an externally
    /// tagged object (`{"ready": ...}`).
    Variant(String),
    /// The path resolves to a value that is not JSON `null`.
    Exists,
}

/// One control command. Internally tagged by `"cmd"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Liveness check; answers `ok` with no value.
    Ping,
    /// Serialized app state, or the value at a dotted `path`.
    State {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// Sends a `metanoia_state::Action` (JSON) into the app.
    Dispatch { action: Value },
    /// Clicks the widget with accessibility label `label`.
    Click { label: String },
    /// Types `text` into the widget with accessibility label `label`.
    Type { label: String, text: String },
    /// Sends a key press with modifiers such as `"ctrl"`, `"shift"`, `"alt"`, `"cmd"`.
    Key {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Scrolls the widget labelled `label`, or the focused/default area when absent.
    Scroll {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        dy: f32,
    },
    /// Dumps the accessibility tree as [`TreeNode`]s.
    Tree,
    /// Finds widgets by label and/or role.
    Find {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Polls `path` in the app state until `matcher` holds or `timeout_ms` elapses.
    WaitFor {
        path: String,
        matcher: Matcher,
        timeout_ms: u64,
    },
    /// Checks `path` in the app state against `matcher` once; fails if it does not hold.
    Assert { path: String, matcher: Matcher },
    /// Captures a PNG named `name` under the scenario screenshot directory.
    Screenshot { name: String },
    /// Resizes the window to `w` x `h` logical pixels.
    Resize { w: u32, h: u32 },
    /// Closes the app.
    Quit,
}

/// A request line: a command plus the id echoed back in its response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub cmd: Command,
}

/// A response line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub frame: u64,
    pub ms: u32,
}

impl Response {
    /// Successful response, optionally carrying a value.
    pub fn ok(id: u64, value: Option<Value>, frame: u64, ms: u32) -> Self {
        Self {
            id,
            ok: true,
            value,
            error: None,
            frame,
            ms,
        }
    }

    /// Failed response with an error message.
    pub fn err(id: u64, error: impl Into<String>, frame: u64, ms: u32) -> Self {
        Self {
            id,
            ok: false,
            value: None,
            error: Some(error.into()),
            frame,
            ms,
        }
    }
}

/// One accessibility-tree node, as returned by [`Command::Tree`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeNode {
    pub id: u64,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `[x, y, width, height]` in logical pixels.
    pub bounds: [f32; 4],
    pub enabled: bool,
    pub focused: bool,
    #[serde(default)]
    pub children: Vec<TreeNode>,
}

/// Errors from framing and the blocking client.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("timed out waiting for the app")]
    Timeout,
    #[error("connection closed by the app")]
    Closed,
    #[error("response id {got} does not match request id {expected}")]
    IdMismatch { expected: u64, got: u64 },
}

pub type Result<T> = std::result::Result<T, ProtocolError>;

/// Serializes `value` as one NDJSON line, with the trailing `\n`.
pub fn encode_line<T: Serialize>(value: &T) -> String {
    match serde_json::to_string(value) {
        Ok(mut text) => {
            text.push('\n');
            text
        }
        // Protocol types cannot fail to serialize; keep the line well-formed anyway.
        Err(e) => {
            let fallback = Response::err(0, format!("encode failed: {e}"), 0, 0);
            let mut text = serde_json::to_string(&fallback).unwrap_or_default();
            text.push('\n');
            text
        }
    }
}

/// Parses one NDJSON line. Surrounding whitespace and the newline are ignored.
pub fn decode_line<T: DeserializeOwned>(line: &str) -> Result<T> {
    Ok(serde_json::from_str(line.trim())?)
}

/// Blocking NDJSON client over a Unix domain socket.
#[cfg(unix)]
#[derive(Debug)]
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
}

#[cfg(unix)]
impl Client {
    /// Connects to the app's control socket.
    pub fn connect(path: impl AsRef<Path>) -> Result<Self> {
        let stream = UnixStream::connect(path)?;
        let writer = stream.try_clone()?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
            next_id: 1,
        })
    }

    /// Sets the read and write timeout for every subsequent call. `None` blocks forever.
    pub fn set_timeout(&mut self, timeout: Option<Duration>) -> Result<()> {
        self.reader.get_ref().set_read_timeout(timeout)?;
        self.writer.set_write_timeout(timeout)?;
        Ok(())
    }

    /// Sends `cmd` and waits for its response.
    ///
    /// A timeout leaves the connection in an unknown framing state; reconnect
    /// before reusing the client.
    pub fn call(&mut self, cmd: Command) -> Result<Response> {
        let id = self.next_id;
        self.next_id += 1;
        let line = encode_line(&Request { id, cmd });
        self.exchange(id, &line)
    }

    /// Sends a command the typed [`Command`] enum does not model, as
    /// `{"cmd": NAME, ...args}`. `args` must be a JSON object or `null`; other
    /// values send no extra fields. The app answers unknown names with an
    /// `unknown command` error.
    pub fn call_extra(&mut self, name: &str, args: Value) -> Result<Response> {
        let id = self.next_id;
        self.next_id += 1;
        let mut body = match args {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        body.insert("cmd".to_string(), Value::String(name.to_string()));
        let line = encode_line(&serde_json::json!({ "id": id, "cmd": body }));
        self.exchange(id, &line)
    }

    fn exchange(&mut self, id: u64, line: &str) -> Result<Response> {
        self.writer
            .write_all(line.as_bytes())
            .and_then(|()| self.writer.flush())
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset => {
                    ProtocolError::Closed
                }
                _ => map_io(e),
            })?;

        let mut buf = String::new();
        let read = self.reader.read_line(&mut buf).map_err(map_io)?;
        if read == 0 {
            return Err(ProtocolError::Closed);
        }
        let resp: Response = decode_line(&buf)?;
        if resp.id != id {
            return Err(ProtocolError::IdMismatch {
                expected: id,
                got: resp.id,
            });
        }
        Ok(resp)
    }
}

#[cfg(unix)]
fn map_io(e: std::io::Error) -> ProtocolError {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => ProtocolError::Timeout,
        _ => ProtocolError::Io(e),
    }
}
