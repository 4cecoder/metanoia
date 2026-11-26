use crate::error::SyncError;
use serde::{Deserialize, Serialize};

/// Stable identifier of one installation (one device in the sync group).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(id: impl Into<String>) -> Result<Self, SyncError> {
        let id = id.into();
        if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err(SyncError::Invalid(format!("device id {id:?}")));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Hybrid logical clock timestamp. Field order defines the total order:
/// physical milliseconds, then logical counter, then device id as tiebreak.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
    pub device: DeviceId,
}

/// Per-device hybrid logical clock.
///
/// * `tick` stamps a local event. Output is strictly greater than every
///   timestamp this clock produced or received before.
/// * `recv` merges a remote timestamp. Output is strictly greater than both
///   the remote timestamp and every earlier local output, so causally later
///   events always order later, even when the remote clock runs ahead.
///
/// There is no drift bound: a device whose wall clock is far in the future
/// will win LWW races until its clock is corrected. The clock never goes
/// backwards when the wall clock does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridClock {
    device: DeviceId,
    ms: u64,
    counter: u32,
}

impl HybridClock {
    pub fn new(device: DeviceId) -> Self {
        Self {
            device,
            ms: 0,
            counter: 0,
        }
    }

    /// Restarts a clock at or after `seen` (e.g. the largest timestamp in a
    /// reloaded log), so new stamps never fall behind persisted ones.
    pub fn resume(device: DeviceId, seen: Option<&Hlc>) -> Self {
        let mut clock = Self::new(device);
        if let Some(h) = seen {
            clock.ms = h.ms;
            clock.counter = h.counter;
        }
        clock
    }

    /// Current value without advancing the clock.
    pub fn current(&self) -> Hlc {
        Hlc {
            ms: self.ms,
            counter: self.counter,
            device: self.device.clone(),
        }
    }

    /// Stamps a local event observed at wall-clock `wall_ms`.
    pub fn tick(&mut self, wall_ms: u64) -> Hlc {
        if wall_ms > self.ms {
            self.ms = wall_ms;
            self.counter = 0;
        } else {
            self.bump();
        }
        self.current()
    }

    /// Merges a timestamp received from a peer, observed at `wall_ms`.
    pub fn recv(&mut self, remote: &Hlc, wall_ms: u64) -> Hlc {
        let max_ms = self.ms.max(remote.ms).max(wall_ms);
        let counter = if max_ms == self.ms && max_ms == remote.ms {
            self.counter.max(remote.counter).saturating_add(1)
        } else if max_ms == self.ms {
            self.counter.saturating_add(1)
        } else if max_ms == remote.ms {
            remote.counter.saturating_add(1)
        } else {
            0
        };
        self.ms = max_ms;
        self.counter = counter;
        self.current()
    }

    fn bump(&mut self) {
        if self.counter == u32::MAX {
            self.ms = self.ms.saturating_add(1);
            self.counter = 0;
        } else {
            self.counter += 1;
        }
    }
}
