use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// A dispatched `Action`.
    Action,
    /// An executed `Effect`.
    Effect,
    /// A screen view.
    Screen,
    /// A timing or counter (engine timings, DB query ms, closed spans).
    Metric,
    /// A tracing event.
    Log,
    /// App start, stop, resume, crash marker.
    Lifecycle,
}

/// One telemetry record. Serialized as one NDJSON line in the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub ts_ms: u64,
    pub kind: EventKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dur_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

impl Event {
    pub fn new(ts_ms: u64, kind: EventKind, name: impl Into<String>) -> Self {
        Self {
            ts_ms,
            kind,
            name: name.into(),
            dur_ms: None,
            ok: None,
            fields: Map::new(),
        }
    }

    pub fn with_dur(mut self, dur_ms: f64) -> Self {
        self.dur_ms = Some(dur_ms);
        self
    }

    pub fn with_ok(mut self, ok: bool) -> Self {
        self.ok = Some(ok);
        self
    }

    pub fn with_field(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.fields.insert(key.into(), value.into());
        self
    }
}

/// Selects events by kind, name prefix and result. Unset fields match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    pub kind: Option<EventKind>,
    pub name_prefix: Option<String>,
    /// Matches only events whose `ok` is exactly this value.
    pub ok: Option<bool>,
}

impl Filter {
    pub fn matches(&self, event: &Event) -> bool {
        self.kind.is_none_or(|k| k == event.kind)
            && self
                .name_prefix
                .as_deref()
                .is_none_or(|p| event.name.starts_with(p))
            && self.ok.is_none_or(|o| event.ok == Some(o))
    }
}
