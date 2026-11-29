//! UI scenario contract: parsing, validation, dotted-path evaluation and
//! matchers. A scenario is a list of steps; each step maps to one
//! [`Command`] the app's control handler can execute (see [`Step::to_command`]).
//!
//! JSON format (`rust/scenarios/<name>.json`):
//!
//! ```json
//! { "name": "reader_navigate", "window": [1280, 800], "step_delay_ms": 400,
//!   "steps": [
//!     { "dispatch": { "type": "Navigate", "passage": { "book": "John", "chapter": 3 } } },
//!     { "wait_for": { "path": "chapter", "variant": "ready" }, "timeout_ms": 3000 },
//!     { "assert": { "path": "chapter.ready.15.text", "contains": "For God so loved" } },
//!     { "click": { "label": "Next chapter" } },
//!     { "type": { "label": "Search", "text": "john" } },
//!     { "assert": { "path": "passage.chapter", "equals": 4 } },
//!     { "screenshot": "john4" }
//!   ] }
//! ```
//!
//! Each step object has exactly one action key (`dispatch`, `wait_for`,
//! `assert`, `click`, `type`, `screenshot`, `scroll`, `resize`, `key`, `pause`) and may
//! set `timeout_ms`. `resize` is `{"w":..,"h":..}`, `key` is `{"key":"k","modifiers":[..]}`
//! and `pause` is `{"ms":..}` (a driver-side wait).
//! `wait_for` without a matcher waits for the path to exist. Matchers are
//! `equals`, `contains` or `variant`; use at most one per step.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::control::{Command, Matcher};

/// Timeout used by `wait_for` steps that do not set `timeout_ms`.
pub const DEFAULT_WAIT_TIMEOUT_MS: u64 = 5000;

#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    Dispatch(Value),
    WaitFor {
        path: String,
        matcher: Option<Matcher>,
    },
    Assert {
        path: String,
        matcher: Matcher,
    },
    Click {
        label: String,
    },
    Type {
        label: String,
        text: String,
    },
    Screenshot {
        name: String,
    },
    /// Wheel-scroll by `dy` points, optionally over the widget with `label`.
    Scroll {
        label: Option<String>,
        dy: f32,
    },
    /// Resizes the window to `w` x `h` logical pixels.
    Resize {
        w: u32,
        h: u32,
    },
    /// Presses a key with modifiers (`"cmd"`, `"ctrl"`, `"shift"`, `"alt"`).
    Key {
        key: String,
        modifiers: Vec<String>,
    },
    /// Waits `ms` milliseconds on the driver side. The app only sees a liveness ping.
    Pause {
        ms: u64,
    },
}

impl StepKind {
    /// The JSON action key for this step.
    pub fn name(&self) -> &'static str {
        match self {
            StepKind::Dispatch(_) => "dispatch",
            StepKind::WaitFor { .. } => "wait_for",
            StepKind::Assert { .. } => "assert",
            StepKind::Click { .. } => "click",
            StepKind::Type { .. } => "type",
            StepKind::Screenshot { .. } => "screenshot",
            StepKind::Scroll { .. } => "scroll",
            StepKind::Resize { .. } => "resize",
            StepKind::Key { .. } => "key",
            StepKind::Pause { .. } => "pause",
        }
    }
}

/// One step, numbered from 1 as the app reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub index: usize,
    pub kind: StepKind,
    pub timeout_ms: Option<u64>,
}

impl Step {
    /// The control command that executes this step in the app.
    pub fn to_command(&self) -> Command {
        match &self.kind {
            StepKind::Dispatch(action) => Command::Dispatch {
                action: action.clone(),
            },
            StepKind::WaitFor { path, matcher } => Command::WaitFor {
                path: path.clone(),
                matcher: matcher.clone().unwrap_or(Matcher::Exists),
                timeout_ms: self.timeout_ms.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS),
            },
            StepKind::Assert { path, matcher } => Command::Assert {
                path: path.clone(),
                matcher: matcher.clone(),
            },
            StepKind::Click { label } => Command::Click {
                label: label.clone(),
            },
            StepKind::Type { label, text } => Command::Type {
                label: label.clone(),
                text: text.clone(),
            },
            StepKind::Screenshot { name } => Command::Screenshot { name: name.clone() },
            StepKind::Scroll { label, dy } => Command::Scroll {
                label: label.clone(),
                dy: *dy,
            },
            StepKind::Resize { w, h } => Command::Resize { w: *w, h: *h },
            StepKind::Key { key, modifiers } => Command::Key {
                key: key.clone(),
                modifiers: modifiers.clone(),
            },
            StepKind::Pause { .. } => Command::Ping,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub name: String,
    pub window: Option<(u32, u32)>,
    pub step_delay_ms: Option<u64>,
    pub steps: Vec<Step>,
}

/// Errors from [`load`].
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("io error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid scenario {path}: {msg}")]
    Invalid { path: PathBuf, msg: String },
}

const ACTIONS: [&str; 10] = [
    "dispatch",
    "wait_for",
    "assert",
    "click",
    "type",
    "screenshot",
    "scroll",
    "resize",
    "key",
    "pause",
];

/// Parses and validates scenario JSON text.
pub fn parse(text: &str) -> Result<Scenario, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = root.as_object().ok_or("scenario must be a JSON object")?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or("`name` must be a non-empty string")?
        .to_string();
    let window = match obj.get("window") {
        None => None,
        Some(Value::Array(a)) if a.len() == 2 => {
            let w = a[0].as_u64().and_then(|w| u32::try_from(w).ok());
            let h = a[1].as_u64().and_then(|h| u32::try_from(h).ok());
            match (w, h) {
                (Some(w), Some(h)) => Some((w, h)),
                _ => return Err("`window` must be [width, height] integers".into()),
            }
        }
        Some(_) => return Err("`window` must be [width, height]".into()),
    };
    let step_delay_ms = match obj.get("step_delay_ms") {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .ok_or("`step_delay_ms` must be a non-negative integer")?,
        ),
    };
    let raw_steps = obj
        .get("steps")
        .and_then(Value::as_array)
        .ok_or("`steps` must be an array")?;
    if raw_steps.is_empty() {
        return Err("`steps` must not be empty".into());
    }
    let steps = raw_steps
        .iter()
        .enumerate()
        .map(|(i, v)| parse_step(i + 1, v))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Scenario {
        name,
        window,
        step_delay_ms,
        steps,
    })
}

/// Reads and validates a scenario file.
pub fn load(path: &Path) -> Result<Scenario, LoadError> {
    let text = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse(&text).map_err(|msg| LoadError::Invalid {
        path: path.to_path_buf(),
        msg,
    })
}

fn parse_step(index: usize, value: &Value) -> Result<Step, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("step {index}: must be an object"))?;
    let mut timeout_ms = None;
    let mut actions: Vec<(&str, &Value)> = Vec::new();
    for (key, val) in obj {
        match key.as_str() {
            "timeout_ms" => {
                timeout_ms = Some(val.as_u64().ok_or_else(|| {
                    format!("step {index}: `timeout_ms` must be a non-negative integer")
                })?);
            }
            k if ACTIONS.contains(&k) => actions.push((k, val)),
            other => return Err(format!("step {index}: unknown key `{other}`")),
        }
    }
    if actions.len() != 1 {
        return Err(format!(
            "step {index}: expected exactly one action, found {}",
            actions.len()
        ));
    }
    let (action, payload) = actions[0];
    let kind = parse_kind(index, action, payload)?;
    Ok(Step {
        index,
        kind,
        timeout_ms,
    })
}

fn parse_kind(index: usize, action: &str, payload: &Value) -> Result<StepKind, String> {
    let ctx = |what: &str| format!("step {index} ({action}): {what}");
    match action {
        "dispatch" => {
            if !payload.is_object() {
                return Err(ctx("payload must be an action object"));
            }
            Ok(StepKind::Dispatch(payload.clone()))
        }
        "wait_for" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let path = string_field(obj, "path").ok_or_else(|| ctx("`path` must be a string"))?;
            let matcher = parse_matcher(obj).map_err(|m| ctx(&m))?;
            Ok(StepKind::WaitFor { path, matcher })
        }
        "assert" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let path = string_field(obj, "path").ok_or_else(|| ctx("`path` must be a string"))?;
            let matcher = parse_matcher(obj)
                .map_err(|m| ctx(&m))?
                .ok_or_else(|| ctx("needs one of `equals`, `contains`, `variant`"))?;
            Ok(StepKind::Assert { path, matcher })
        }
        "click" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let label =
                string_field(obj, "label").ok_or_else(|| ctx("`label` must be a string"))?;
            Ok(StepKind::Click { label })
        }
        "type" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let label =
                string_field(obj, "label").ok_or_else(|| ctx("`label` must be a string"))?;
            let text = string_field(obj, "text").ok_or_else(|| ctx("`text` must be a string"))?;
            Ok(StepKind::Type { label, text })
        }
        "screenshot" => {
            let name = payload
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| ctx("payload must be a non-empty name string"))?;
            Ok(StepKind::Screenshot {
                name: name.to_string(),
            })
        }
        "scroll" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let dy = obj
                .get("dy")
                .and_then(Value::as_f64)
                .ok_or_else(|| ctx("`dy` must be a number"))?;
            #[allow(clippy::cast_possible_truncation, reason = "scroll deltas are small")]
            let dy = dy as f32;
            Ok(StepKind::Scroll {
                label: string_field(obj, "label"),
                dy,
            })
        }
        "resize" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let dim = |key: &str| {
                obj.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| ctx(&format!("`{key}` must be a non-negative integer")))
            };
            Ok(StepKind::Resize {
                w: dim("w")?,
                h: dim("h")?,
            })
        }
        "key" => {
            let obj = payload
                .as_object()
                .ok_or_else(|| ctx("payload must be an object"))?;
            let key = string_field(obj, "key").ok_or_else(|| ctx("`key` must be a string"))?;
            let modifiers = match obj.get("modifiers") {
                None => Vec::new(),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|v| v.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| ctx("`modifiers` must be an array of strings"))?,
                Some(_) => return Err(ctx("`modifiers` must be an array of strings")),
            };
            Ok(StepKind::Key { key, modifiers })
        }
        "pause" => {
            let ms = payload
                .as_object()
                .and_then(|o| o.get("ms"))
                .and_then(Value::as_u64)
                .ok_or_else(|| ctx("`ms` must be a non-negative integer"))?;
            Ok(StepKind::Pause { ms })
        }
        _ => Err(ctx("unknown action")),
    }
}

fn string_field(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Reads at most one matcher from a payload object.
fn parse_matcher(obj: &Map<String, Value>) -> Result<Option<Matcher>, String> {
    let equals = obj.get("equals").cloned();
    let contains = obj.get("contains").cloned();
    let variant = obj.get("variant");
    let count = [equals.is_some(), contains.is_some(), variant.is_some()]
        .iter()
        .filter(|b| **b)
        .count();
    if count > 1 {
        return Err("use only one of `equals`, `contains`, `variant`".into());
    }
    if let Some(v) = equals {
        return Ok(Some(Matcher::Equals(v)));
    }
    if let Some(v) = contains {
        return Ok(Some(Matcher::Contains(v)));
    }
    if let Some(v) = variant {
        let name = v.as_str().ok_or("`variant` must be a string")?;
        return Ok(Some(Matcher::Variant(name.to_string())));
    }
    Ok(None)
}

/// Evaluates a dotted path (`"a.b.3.c"`) into `json`. Numeric segments index
/// arrays; an empty path is the root.
pub fn eval_path<'a>(json: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(json);
    }
    let mut current = json;
    for segment in path.split('.') {
        current = match current {
            Value::Object(map) => map.get(segment)?,
            Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn variant_of(value: &Value) -> Option<&str> {
    match value {
        Value::String(s) => Some(s.as_str()),
        Value::Object(map) if map.len() == 1 => map.keys().next().map(String::as_str),
        _ => None,
    }
}

/// Checks one matcher against a value that may be absent.
pub fn matches(value: Option<&Value>, matcher: &Matcher) -> Result<(), String> {
    let Some(actual) = value else {
        return Err("path not found".into());
    };
    let ok = match matcher {
        Matcher::Exists => !actual.is_null(),
        Matcher::Equals(expected) => actual == expected,
        Matcher::Contains(expected) => match (actual, expected) {
            (Value::String(hay), Value::String(needle)) => hay.contains(needle.as_str()),
            (Value::Array(items), needle) => items.contains(needle),
            _ => return Err(format!("`contains` needs a string or array, got {actual}")),
        },
        Matcher::Variant(name) => variant_of(actual) == Some(name.as_str()),
    };
    if ok {
        Ok(())
    } else {
        Err(match matcher {
            Matcher::Exists => "expected a non-null value, got null".into(),
            Matcher::Equals(expected) => format!("expected {expected}, got {actual}"),
            Matcher::Contains(expected) => format!("expected to contain {expected}, got {actual}"),
            Matcher::Variant(name) => format!("expected variant `{name}`, got {actual}"),
        })
    }
}

/// Evaluates `path` in `json` against `matcher`.
pub fn check(json: &Value, path: &str, matcher: &Matcher) -> Result<(), String> {
    matches(eval_path(json, path), matcher)
}
