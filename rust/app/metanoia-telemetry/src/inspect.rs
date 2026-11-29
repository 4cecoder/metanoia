//! Read-only inspection commands served over the app-control socket.
//!
//! The desktop app forwards unknown control commands here. Each command returns
//! `None` when the name is not one of ours, so the app can answer "unknown".

use crate::event::{EventKind, Filter};
use crate::telemetry::Telemetry;
use serde::Serialize;
use serde_json::Value;

/// Default and maximum number of rows returned by `events` and `logs`.
pub const DEFAULT_LIMIT: u64 = 100;
pub const MAX_LIMIT: u64 = 1000;

/// Command names this module answers.
pub const COMMANDS: &[&str] = &["versions", "metrics", "events", "logs", "crashes", "crash"];

/// Runs one inspection command. `None` means the name is not handled here.
pub fn inspect(telemetry: &Telemetry, cmd: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match cmd {
        "versions" => to_value(telemetry.versions()),
        "metrics" => to_value(&telemetry.metrics()),
        "events" => parse_filter(args, false)
            .and_then(|(limit, filter)| to_value(&telemetry.recent(limit, &filter))),
        "logs" => parse_filter(args, true)
            .and_then(|(limit, filter)| to_value(&telemetry.recent(limit, &filter))),
        "crashes" => telemetry
            .pending_crashes()
            .map_err(|e| e.to_string())
            .and_then(|list| to_value(&list)),
        "crash" => match args.get("id").and_then(Value::as_str) {
            Some(id) => telemetry
                .load_crash(id)
                .map_err(|e| e.to_string())
                .and_then(|report| to_value(&report)),
            None => Err("crash needs an `id` (see `crashes`)".into()),
        },
        _ => return None,
    })
}

fn to_value<T: Serialize + ?Sized>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// Reads `limit`, `kind`, `name_prefix` and `ok`. `logs_only` forces the log kind.
fn parse_filter(args: &Value, logs_only: bool) -> Result<(usize, Filter), String> {
    let limit = match args.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| "limit must be a non-negative integer".to_string())?,
    };
    let limit = limit.clamp(1, MAX_LIMIT);
    let kind = if logs_only {
        Some(EventKind::Log)
    } else {
        match args.get("kind") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                serde_json::from_value::<EventKind>(v.clone())
                    .map_err(|_| format!("unknown event kind {v}"))?,
            ),
        }
    };
    let name_prefix = match args.get("name_prefix") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| "name_prefix must be a string".to_string())?
                .to_string(),
        ),
    };
    let ok = match args.get("ok") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_bool()
                .ok_or_else(|| "ok must be true or false".to_string())?,
        ),
    };
    Ok((
        usize::try_from(limit).unwrap_or(usize::MAX),
        Filter {
            kind,
            name_prefix,
            ok,
        },
    ))
}
