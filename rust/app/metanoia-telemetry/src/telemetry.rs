use crate::clock::{Clock, SystemClock};
use crate::event::{Event, EventKind, Filter};
use crate::journal::Journal;
use crate::layer::TelemetryLayer;
use crate::metrics::{Metrics, MetricsSnapshot};
use crate::ring::Ring;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Version strings attached to every crash report and `versions` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    pub app: String,
    pub core: String,
    pub engine: String,
    pub content: String,
    pub models: String,
    pub platform: String,
}

#[derive(Debug)]
pub struct Config {
    pub dir: PathBuf,
    /// Journal size cap before rotation to `journal.ndjson.1`. Default 5 MB.
    pub journal_max_bytes: u64,
    /// Events kept in memory. Default 500.
    pub ring_capacity: usize,
    /// Rolling window for `metrics()`. Default 5 minutes.
    pub metrics_window_ms: u64,
    pub app_versions: Versions,
    pub clock: Box<dyn Clock>,
}

impl Config {
    pub fn new(dir: impl Into<PathBuf>, app_versions: Versions) -> Self {
        Self {
            dir: dir.into(),
            journal_max_bytes: 5 * 1024 * 1024,
            ring_capacity: 500,
            metrics_window_ms: 5 * 60 * 1000,
            app_versions,
            clock: Box::new(SystemClock),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    #[error("telemetry io: {0}")]
    Io(#[from] std::io::Error),
    #[error("telemetry json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid crash id: {0}")]
    InvalidCrashId(String),
    #[error("crash not found: {0}")]
    CrashNotFound(String),
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(crate) dir: PathBuf,
    pub(crate) versions: Versions,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) metrics_window_ms: u64,
    pub(crate) ring: Mutex<Ring>,
    pub(crate) journal: Mutex<Journal>,
    pub(crate) metrics: Mutex<Metrics>,
}

/// Cheap, cloneable, thread-safe handle to the telemetry store.
#[derive(Debug, Clone)]
pub struct Telemetry {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Telemetry {
    pub fn init(config: Config) -> Result<Self, TelemetryError> {
        let journal = Journal::open(&config.dir, config.journal_max_bytes)?;
        let inner = Inner {
            dir: config.dir,
            versions: config.app_versions,
            clock: Arc::from(config.clock),
            metrics_window_ms: config.metrics_window_ms,
            ring: Mutex::new(Ring::new(config.ring_capacity)),
            journal: Mutex::new(journal),
            metrics: Mutex::new(Metrics::default()),
        };
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn versions(&self) -> &Versions {
        &self.inner.versions
    }

    pub fn now_ms(&self) -> u64 {
        self.inner.clock.now_ms()
    }

    /// New event stamped with the current time.
    pub fn event(&self, kind: EventKind, name: impl Into<String>) -> Event {
        Event::new(self.now_ms(), kind, name)
    }

    /// Stores the event in the ring, the journal and the metrics. Never panics or fails
    /// the caller. A journal write error is counted in `metrics().journal_errors`.
    pub fn record(&self, event: Event) {
        lock(&self.inner.metrics).observe(&event);
        if lock(&self.inner.journal).append(&event).is_err() {
            lock(&self.inner.metrics).journal_error();
        }
        lock(&self.inner.ring).push(event);
    }

    /// Up to `limit` newest matching events from the ring, oldest first.
    pub fn recent(&self, limit: usize, filter: &Filter) -> Vec<Event> {
        lock(&self.inner.ring).query(limit, filter)
    }

    pub fn metrics(&self) -> MetricsSnapshot {
        lock(&self.inner.metrics).snapshot(self.now_ms(), self.inner.metrics_window_ms)
    }

    /// Journal events with `ts_ms >= since_ms`, including the rotated file.
    pub fn journal_since(&self, since_ms: u64) -> Result<Vec<Event>, TelemetryError> {
        Ok(lock(&self.inner.journal).read_since(since_ms)?)
    }

    /// A `tracing_subscriber` layer that records into this handle.
    pub fn layer(&self) -> TelemetryLayer {
        TelemetryLayer::new(self.clone())
    }
}
