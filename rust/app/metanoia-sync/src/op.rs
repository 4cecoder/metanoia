use crate::error::SyncError;
use crate::hlc::{DeviceId, Hlc};
use serde::{Deserialize, Serialize};

/// Payload of an operation: a JSON object of field name to value.
pub type Fields = serde_json::Map<String, serde_json::Value>;

/// Globally unique op identity: the originating device plus that device's
/// local sequence number (1, 2, 3, ... with no gaps for locally made ops).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OpId {
    pub device: DeviceId,
    pub seq: u64,
}

/// The record an op is about. Ids are chosen by the creating device (for
/// example the creating op's id rendered as text) and never reused.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Entity {
    Note {
        id: String,
    },
    Highlight {
        book: String,
        chapter: u32,
        verse: u32,
    },
    Bookmark {
        key: String,
    },
    Favorite {
        strongs: String,
    },
    Vocab {
        id: String,
    },
    ReadingEvent {
        id: String,
    },
    Setting {
        key: String,
    },
    InsightsGoal {
        key: String,
    },
}

impl Entity {
    /// Canonical text key, used for SQLite bookkeeping.
    pub(crate) fn key(&self) -> Result<String, SyncError> {
        Ok(serde_json::to_string(self)?)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpKind {
    /// Per-field last-writer-wins write.
    Upsert { fields: Fields },
    /// Tombstone for the whole entity (see `state` for the resurrection rule).
    Delete,
    /// Observed-remove set add. The op id is the tag. Add-wins against
    /// concurrent removes that did not observe this tag.
    SetAdd { fields: Fields },
    /// Removes exactly the tags the author had observed.
    SetRemove { observed: Vec<OpId> },
    /// Immutable event. Idempotent by op id.
    Append { fields: Fields },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    pub id: OpId,
    pub hlc: Hlc,
    pub device: DeviceId,
    pub entity: Entity,
    pub kind: OpKind,
}

impl Op {
    /// Structural checks applied to every op that crosses a trust boundary.
    pub fn validate(&self) -> Result<(), SyncError> {
        if self.id.seq == 0 {
            return Err(SyncError::Invalid("op seq must be >= 1".into()));
        }
        if self.id.device != self.device || self.hlc.device != self.device {
            return Err(SyncError::Invalid(format!(
                "op {}:{} device fields disagree",
                self.device.as_str(),
                self.id.seq
            )));
        }
        Ok(())
    }
}
