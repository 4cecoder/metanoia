//! Local-first telemetry for the Rust engine (desktop and Android).
//!
//! Events go to a size-capped NDJSON journal and a bounded in-memory ring, and
//! feed rolling metrics. A `tracing` layer turns logs and spans into events. A
//! panic hook writes `crash-<ts>.json` reports with redacted state snapshots.
//! Nothing leaves the device. This crate depends on no other metanoia crate.

mod clock;
mod crash;
mod event;
mod inspect;
mod journal;
mod layer;
mod metrics;
mod redact;
mod ring;
mod telemetry;

pub use clock::{Clock, ManualClock, SystemClock};
pub use crash::{install_panic_hook, CrashReport, CrashSummary};
pub use event::{Event, EventKind, Filter};
pub use inspect::{inspect, COMMANDS as INSPECT_COMMANDS, DEFAULT_LIMIT, MAX_LIMIT};
pub use journal::Journal;
pub use layer::TelemetryLayer;
pub use metrics::{MetricsSnapshot, NameMetrics};
pub use redact::{redact, RedactRules};
pub use telemetry::{Config, Telemetry, TelemetryError, Versions};
