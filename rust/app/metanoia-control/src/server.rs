//! Unix-socket NDJSON server. Connection threads parse lines and forward them
//! over a channel; `pump` (UI thread) executes them and sends replies back.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender, TryRecvError};
use metanoia_protocol::control::{encode_line, Command, Matcher, Request, Response};
use metanoia_protocol::scenario::{check, eval_path};
use serde_json::{json, Value};

use crate::{find_nodes, ControlTarget};

/// Errors from binding the control socket.
#[derive(Debug, thiserror::Error)]
pub enum ControlError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("another app is already listening on {0}")]
    AlreadyRunning(PathBuf),
}

pub type ControlResult<T> = Result<T, ControlError>;

/// Command names the protocol defines. Anything else goes to [`ControlTarget::extra`].
const KNOWN_COMMANDS: [&str; 14] = [
    "ping",
    "state",
    "dispatch",
    "click",
    "type",
    "key",
    "scroll",
    "tree",
    "find",
    "wait_for",
    "assert",
    "screenshot",
    "resize",
    "quit",
];

/// A request as received from a connection thread.
enum Incoming {
    Request {
        request: Request,
        reply: Sender<Response>,
    },
    Extra {
        id: u64,
        cmd: String,
        args: Value,
        reply: Sender<Response>,
    },
    Invalid {
        id: u64,
        error: String,
        reply: Sender<Response>,
    },
}

/// A `wait_for` that has not matched yet.
struct PendingWait {
    id: u64,
    path: String,
    matcher: Matcher,
    timeout: Duration,
    started: Instant,
    reply: Sender<Response>,
}

/// The control server. Bind once; call [`ControlServer::pump`] every frame.
pub struct ControlServer {
    listener: UnixListener,
    path: PathBuf,
    pointer: Option<PathBuf>,
    screenshot_dir: PathBuf,
    tx: Sender<Incoming>,
    rx: Receiver<Incoming>,
    pending: Vec<PendingWait>,
    quit: bool,
}

impl std::fmt::Debug for ControlServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlServer")
            .field("path", &self.path)
            .field("pending", &self.pending.len())
            .field("quit", &self.quit)
            .finish_non_exhaustive()
    }
}

fn io_err(path: &Path, source: std::io::Error) -> ControlError {
    ControlError::Io {
        path: path.to_path_buf(),
        source,
    }
}

impl ControlServer {
    /// Binds a Unix socket at `path`. A stale socket or file is replaced; a
    /// socket another process is listening on is an error.
    pub fn bind(path: &Path) -> ControlResult<Self> {
        Self::bind_inner(path, None)
    }

    /// Like [`ControlServer::bind`], and also writes the socket path into
    /// `pointer` so tools can find a server without knowing its path.
    pub fn bind_with_pointer(path: &Path, pointer: &Path) -> ControlResult<Self> {
        Self::bind_inner(path, Some(pointer))
    }

    fn bind_inner(path: &Path, pointer: Option<&Path>) -> ControlResult<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
        }
        if path.exists() {
            if UnixStream::connect(path).is_ok() {
                return Err(ControlError::AlreadyRunning(path.to_path_buf()));
            }
            std::fs::remove_file(path).map_err(|e| io_err(path, e))?;
        }
        let listener = UnixListener::bind(path).map_err(|e| io_err(path, e))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| io_err(path, e))?;
        if let Some(pointer) = pointer {
            if let Some(parent) = pointer.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
            }
            std::fs::write(pointer, format!("{}\n", path.display()))
                .map_err(|e| io_err(pointer, e))?;
        }
        let (tx, rx) = unbounded();
        Ok(Self {
            listener,
            path: path.to_path_buf(),
            pointer: pointer.map(Path::to_path_buf),
            screenshot_dir: std::env::temp_dir(),
            tx,
            rx,
            pending: Vec::new(),
            quit: false,
        })
    }

    /// Socket path this server listens on.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Directory where `screenshot` commands write `<name>.png`.
    pub fn set_screenshot_dir(&mut self, dir: PathBuf) {
        self.screenshot_dir = dir;
    }

    /// True after a `quit` command. The app should close its window.
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// Accepts new connections, re-checks pending waits, and executes queued
    /// requests until `budget` elapses. Call once per UI frame.
    pub fn pump(&mut self, target: &mut dyn ControlTarget, budget: Duration) {
        let start = Instant::now();
        self.accept_all();
        self.check_pending(target);
        while start.elapsed() < budget {
            match self.rx.try_recv() {
                Ok(incoming) => self.handle(incoming, target),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        self.check_pending(target);
    }

    fn accept_all(&mut self) {
        while let Ok((stream, _)) = self.listener.accept() {
            // Accepted sockets may inherit non-blocking mode from the listener.
            if stream.set_nonblocking(false).is_err() {
                continue;
            }
            let tx = self.tx.clone();
            std::thread::spawn(move || serve_connection(stream, &tx));
        }
    }

    fn handle(&mut self, incoming: Incoming, target: &mut dyn ControlTarget) {
        match incoming {
            Incoming::Invalid { id, error, reply } => {
                let _ = reply.send(Response::err(id, error, target.frame(), 0));
            }
            Incoming::Extra {
                id,
                cmd,
                args,
                reply,
            } => {
                let started = Instant::now();
                let result = target
                    .extra(&cmd, &args)
                    .unwrap_or_else(|| Err(format!("unknown command `{cmd}`")));
                finish(&reply, id, result.map(Some), target.frame(), started);
            }
            Incoming::Request { request, reply } => {
                let Request { id, cmd } = request;
                match cmd {
                    Command::WaitFor {
                        path,
                        matcher,
                        timeout_ms,
                    } => {
                        self.pending.push(PendingWait {
                            id,
                            path,
                            matcher,
                            timeout: Duration::from_millis(timeout_ms),
                            started: Instant::now(),
                            reply,
                        });
                        self.check_pending(target);
                    }
                    Command::Quit => {
                        self.quit = true;
                        finish(&reply, id, Ok(None), target.frame(), Instant::now());
                    }
                    other => {
                        let started = Instant::now();
                        let result = self.execute(other, target);
                        finish(&reply, id, result, target.frame(), started);
                    }
                }
            }
        }
    }

    /// Runs one non-waiting command against the target.
    fn execute(
        &self,
        cmd: Command,
        target: &mut dyn ControlTarget,
    ) -> Result<Option<Value>, String> {
        match cmd {
            Command::Ping | Command::Quit => Ok(None),
            Command::State { path } => {
                let state = target.state_json();
                match path {
                    None => Ok(Some(state)),
                    Some(p) => eval_path(&state, &p)
                        .cloned()
                        .map(Some)
                        .ok_or_else(|| format!("path `{p}` not found")),
                }
            }
            Command::Dispatch { action } => target.dispatch_json(action).map(|()| None),
            Command::Click { label } => target.click(&label).map(|()| None),
            Command::Type { label, text } => target.type_text(&label, &text).map(|()| None),
            Command::Key { key, modifiers } => target.key(&key, &modifiers).map(|()| None),
            Command::Scroll { label, dy } => target.scroll(label.as_deref(), dy).map(|()| None),
            Command::Tree => serde_json::to_value(target.tree())
                .map(Some)
                .map_err(|e| e.to_string()),
            Command::Find { label, role } => {
                if label.is_none() && role.is_none() {
                    return Err("find needs a label or a role".into());
                }
                let found = find_nodes(&target.tree(), label.as_deref(), role.as_deref());
                serde_json::to_value(found)
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
            Command::WaitFor { .. } => Err("wait_for is handled by the server".into()),
            Command::Assert { path, matcher } => {
                check(&target.state_json(), &path, &matcher).map(|()| None)
            }
            Command::Screenshot { name } => {
                if name.trim().is_empty() || name.contains(['/', '\\']) || name.contains("..") {
                    return Err(format!("invalid screenshot name `{name}`"));
                }
                let path = self.screenshot_dir.join(format!("{name}.png"));
                target.screenshot(&path)?;
                Ok(Some(json!({ "path": path.display().to_string() })))
            }
            Command::Resize { w, h } => target.resize(w, h).map(|()| None),
        }
    }

    /// Completes every pending wait that now holds, or that has timed out.
    fn check_pending(&mut self, target: &dyn ControlTarget) {
        if self.pending.is_empty() {
            return;
        }
        let frame = target.frame();
        let state = target.state_json();
        for wait in std::mem::take(&mut self.pending) {
            match check(&state, &wait.path, &wait.matcher) {
                Ok(()) => {
                    let value = eval_path(&state, &wait.path).cloned();
                    finish(&wait.reply, wait.id, Ok(value), frame, wait.started);
                }
                Err(why) if wait.started.elapsed() >= wait.timeout => {
                    let msg = format!(
                        "wait_for `{}` timed out after {}ms: {why}",
                        wait.path,
                        wait.timeout.as_millis()
                    );
                    finish(&wait.reply, wait.id, Err(msg), frame, wait.started);
                }
                Err(_) => self.pending.push(wait),
            }
        }
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(pointer) = &self.pointer {
            let _ = std::fs::remove_file(pointer);
        }
    }
}

fn finish(
    reply: &Sender<Response>,
    id: u64,
    result: Result<Option<Value>, String>,
    frame: u64,
    started: Instant,
) {
    let ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let response = match result {
        Ok(value) => Response::ok(id, value, frame, ms),
        Err(error) => Response::err(id, error, frame, ms),
    };
    // The connection may have closed while the request ran; nothing to do then.
    let _ = reply.send(response);
}

/// Reads NDJSON requests from one client and writes each response in order.
fn serve_connection(stream: UnixStream, tx: &Sender<Incoming>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let (reply_tx, reply_rx) = unbounded();
        if tx.send(parse_incoming(&line, reply_tx)).is_err() {
            break;
        }
        let Ok(response) = reply_rx.recv() else {
            break;
        };
        let text = encode_line(&response);
        if writer
            .write_all(text.as_bytes())
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
}

fn parse_incoming(line: &str, reply: Sender<Response>) -> Incoming {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Incoming::Invalid {
                id: 0,
                error: format!("invalid JSON: {e}"),
                reply,
            }
        }
    };
    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    match serde_json::from_value::<Request>(value.clone()) {
        Ok(request) => Incoming::Request { request, reply },
        Err(err) => {
            let name = value
                .get("cmd")
                .and_then(|c| c.get("cmd"))
                .and_then(Value::as_str);
            match name {
                Some(name) if !KNOWN_COMMANDS.contains(&name) => Incoming::Extra {
                    id,
                    cmd: name.to_string(),
                    args: value.get("cmd").cloned().unwrap_or(Value::Null),
                    reply,
                },
                _ => Incoming::Invalid {
                    id,
                    error: format!("invalid request: {err}"),
                    reply,
                },
            }
        }
    }
}
