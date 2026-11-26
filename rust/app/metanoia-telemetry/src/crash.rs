use crate::event::{Event, Filter};
use crate::redact::{redact, RedactRules};
use crate::telemetry::{Telemetry, TelemetryError, Versions};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CRASH_PREFIX: &str = "crash-";
const ACK_DIR: &str = "acknowledged";
const MAX_ID_LEN: usize = 80;
const MAX_COLLISION_TRIES: u32 = 1000;

/// Full crash report, as written to `crash-<ts>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrashReport {
    pub id: String,
    pub ts_ms: u64,
    pub message: String,
    /// `file:line:column` of the panic.
    pub location: Option<String>,
    pub thread: Option<String>,
    pub backtrace: String,
    pub versions: Versions,
    pub last_events: Vec<Event>,
    /// Redacted output of the app's snapshot closure.
    pub snapshot: Value,
}

/// Compact listing entry for the crash banner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrashSummary {
    pub id: String,
    pub ts_ms: u64,
    pub message: String,
}

/// Chains a panic hook that writes a crash report before the previous hook runs.
///
/// The hook never panics. Failures to write are dropped, because a crash
/// reporter must not turn one panic into an abort.
pub fn install_panic_hook(handle: Telemetry, snapshot: Arc<dyn Fn() -> Value + Send + Sync>) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
        let _ = capture(&handle, &snapshot, info);
        previous(info);
    }));
}

fn capture(
    handle: &Telemetry,
    snapshot: &Arc<dyn Fn() -> Value + Send + Sync>,
    info: &PanicHookInfo<'_>,
) -> Result<PathBuf, TelemetryError> {
    let rules = RedactRules::default();
    // try_lock: the panic may have happened while the ring lock was held on this thread.
    let last_events: Vec<Event> = handle
        .inner
        .ring
        .try_lock()
        .map(|ring| ring.query(usize::MAX, &Filter::default()))
        .unwrap_or_default()
        .into_iter()
        .map(|e| redact_event(e, &rules))
        .collect();
    // The app's closure may itself panic. Catch it so the report still gets written.
    let raw = std::panic::catch_unwind(AssertUnwindSafe(|| snapshot())).unwrap_or(Value::Null);

    let report = CrashReport {
        id: String::new(),
        ts_ms: handle.now_ms(),
        message: panic_message(info),
        location: info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())),
        thread: std::thread::current().name().map(str::to_string),
        backtrace: Backtrace::force_capture().to_string(),
        versions: handle.inner.versions.clone(),
        last_events,
        snapshot: redact(&raw, &rules),
    };
    write_report(&handle.inner.dir, report)
}

fn redact_event(mut event: Event, rules: &RedactRules) -> Event {
    let redacted = redact(&Value::Object(std::mem::take(&mut event.fields)), rules);
    if let Value::Object(map) = redacted {
        event.fields = map;
    }
    event
}

fn panic_message(info: &PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// Writes `crash-<ts>.json` atomically (temp file, then rename). Adds `-N` on a
/// name collision.
fn write_report(dir: &Path, mut report: CrashReport) -> Result<PathBuf, TelemetryError> {
    let ack_dir = dir.join(ACK_DIR);
    for attempt in 0..MAX_COLLISION_TRIES {
        let id = if attempt == 0 {
            format!("{CRASH_PREFIX}{}", report.ts_ms)
        } else {
            format!("{CRASH_PREFIX}{}-{attempt}", report.ts_ms)
        };
        let path = dir.join(format!("{id}.json"));
        if path.exists() || ack_dir.join(format!("{id}.json")).exists() {
            continue;
        }
        report.id = id;
        let tmp = dir.join(format!("{}.json.tmp", report.id));
        fs::write(&tmp, serde_json::to_vec_pretty(&report)?)?;
        fs::rename(&tmp, &path)?;
        return Ok(path);
    }
    Err(io::Error::other("too many crash reports with the same timestamp").into())
}

/// Accepts only `crash-` followed by ASCII alphanumerics or `-`, so an id can
/// never name a path outside the crash directory.
fn validate_id(id: &str) -> Result<(), TelemetryError> {
    let ok = id.starts_with(CRASH_PREFIX)
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(TelemetryError::InvalidCrashId(id.to_string()))
    }
}

impl Telemetry {
    /// Unacknowledged crash reports, oldest first.
    pub fn pending_crashes(&self) -> Result<Vec<CrashSummary>, TelemetryError> {
        let dir = self.dir();
        let mut out = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if validate_id(id).is_err() {
                continue;
            }
            let Ok(bytes) = fs::read(entry.path()) else {
                continue;
            };
            let Ok(report) = serde_json::from_slice::<CrashReport>(&bytes) else {
                continue;
            };
            out.push(CrashSummary {
                id: id.to_string(),
                ts_ms: report.ts_ms,
                message: report.message,
            });
        }
        out.sort_by_key(|c| c.ts_ms);
        Ok(out)
    }

    /// Full report for a pending or acknowledged crash.
    pub fn load_crash(&self, id: &str) -> Result<CrashReport, TelemetryError> {
        validate_id(id)?;
        let file = format!("{id}.json");
        for path in [self.dir().join(&file), self.dir().join(ACK_DIR).join(&file)] {
            if let Ok(bytes) = fs::read(&path) {
                return Ok(serde_json::from_slice(&bytes)?);
            }
        }
        Err(TelemetryError::CrashNotFound(id.to_string()))
    }

    /// Moves a pending crash into `acknowledged/`. It stays loadable.
    pub fn acknowledge(&self, id: &str) -> Result<(), TelemetryError> {
        validate_id(id)?;
        let file = format!("{id}.json");
        let src = self.dir().join(&file);
        if !src.is_file() {
            return Err(TelemetryError::CrashNotFound(id.to_string()));
        }
        let ack_dir = self.dir().join(ACK_DIR);
        fs::create_dir_all(&ack_dir)?;
        fs::rename(&src, ack_dir.join(&file))?;
        Ok(())
    }
}
