use crate::error::SyncError;
use crate::hlc::{DeviceId, Hlc, HybridClock};
use crate::op::{Entity, Op, OpId, OpKind};
use crate::state::{materialize, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Per-device summary used for anti-entropy: for each device, the highest
/// sequence number `s` such that ops `1..=s` from that device are all held.
///
/// This is a contiguous prefix rather than a "max HLC per device". Under
/// out-of-order delivery, a max-HLC vector can claim ops that were never
/// received and silently drop them from the diff. The prefix cannot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VersionVector {
    entries: BTreeMap<DeviceId, u64>,
}

impl VersionVector {
    pub fn get(&self, device: &DeviceId) -> u64 {
        self.entries.get(device).copied().unwrap_or(0)
    }

    /// True when the holder of this vector already has the contiguous prefix
    /// that contains `id`.
    pub fn covers(&self, id: &OpId) -> bool {
        id.seq <= self.get(&id.device)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&DeviceId, &u64)> {
        self.entries.iter()
    }
}

/// In-memory op log for one device. All ops ever seen (local and remote) are
/// kept, keyed by op id, so the log is a grow-only set.
#[derive(Debug)]
pub struct OpLog {
    device: DeviceId,
    clock: HybridClock,
    local_seq: u64,
    ops: BTreeMap<OpId, Op>,
}

impl OpLog {
    pub fn new(device: DeviceId) -> Self {
        Self {
            clock: HybridClock::new(device.clone()),
            device,
            local_seq: 0,
            ops: BTreeMap::new(),
        }
    }

    /// Rebuilds a log from persisted ops. Validates each op and restores the
    /// clock and local sequence so new ops never collide with old ones.
    pub fn from_ops(
        device: DeviceId,
        ops: impl IntoIterator<Item = Op>,
    ) -> Result<Self, SyncError> {
        let mut log = Self::new(device);
        let mut newest: Option<Hlc> = None;
        for op in ops {
            op.validate()?;
            if op.id.device == log.device {
                log.local_seq = log.local_seq.max(op.id.seq);
            }
            if newest.as_ref().is_none_or(|n| *n < op.hlc) {
                newest = Some(op.hlc.clone());
            }
            if let Some(prev) = log.ops.get(&op.id) {
                if *prev != op {
                    return Err(SyncError::Conflict(op.id));
                }
                continue;
            }
            log.ops.insert(op.id.clone(), op);
        }
        log.clock = HybridClock::resume(log.device.clone(), newest.as_ref());
        Ok(log)
    }

    pub fn device(&self) -> &DeviceId {
        &self.device
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn contains(&self, id: &OpId) -> bool {
        self.ops.contains_key(id)
    }

    pub fn ops(&self) -> impl Iterator<Item = &Op> {
        self.ops.values()
    }

    /// Records a local change made at wall-clock `wall_ms`.
    pub fn append_local(&mut self, wall_ms: u64, entity: Entity, kind: OpKind) -> Op {
        let hlc = self.clock.tick(wall_ms);
        self.local_seq += 1;
        let op = Op {
            id: OpId {
                device: self.device.clone(),
                seq: self.local_seq,
            },
            hlc,
            device: self.device.clone(),
            entity,
            kind,
        };
        self.ops.insert(op.id.clone(), op.clone());
        op
    }

    /// Contiguous per-device prefixes held by this log.
    pub fn version_vector(&self) -> VersionVector {
        let mut entries: BTreeMap<DeviceId, u64> = BTreeMap::new();
        // Ops iterate in (device, seq) order, so each device's seqs ascend.
        // The first gap stops that device's prefix; later seqs never match.
        for id in self.ops.keys() {
            let cur = entries.get(&id.device).copied().unwrap_or(0);
            if id.seq == cur + 1 {
                entries.insert(id.device.clone(), id.seq);
            }
        }
        VersionVector { entries }
    }

    /// Ops the holder of `vv` may lack, ordered by HLC. Ops that are already
    /// covered by `vv` are never returned. Ops beyond a gap may be re-sent,
    /// which is harmless because `apply_remote` is idempotent.
    pub fn ops_since(&self, vv: &VersionVector) -> Vec<Op> {
        let mut out: Vec<Op> = self
            .ops
            .values()
            .filter(|op| !vv.covers(&op.id))
            .cloned()
            .collect();
        out.sort_by(|a, b| a.hlc.cmp(&b.hlc).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// Merges remote ops. Validates and checks for conflicts before mutating,
    /// so an error leaves the log unchanged. Returns the ops that were new.
    /// Re-applying a batch returns an empty vector.
    pub fn apply_remote(&mut self, wall_ms: u64, ops: Vec<Op>) -> Result<Vec<Op>, SyncError> {
        {
            let mut pending: BTreeMap<&OpId, &Op> = BTreeMap::new();
            for op in &ops {
                op.validate()?;
                let known = self
                    .ops
                    .get(&op.id)
                    .or_else(|| pending.get(&op.id).copied());
                match known {
                    Some(prev) if prev != op => return Err(SyncError::Conflict(op.id.clone())),
                    Some(_) => {}
                    None => {
                        pending.insert(&op.id, op);
                    }
                }
            }
        }
        let mut fresh = Vec::new();
        for op in ops {
            if self.ops.contains_key(&op.id) {
                continue;
            }
            self.clock.recv(&op.hlc, wall_ms);
            if op.id.device == self.device {
                // Our own ops came back (e.g. after a restore). Never reuse their seqs.
                self.local_seq = self.local_seq.max(op.id.seq);
            }
            self.ops.insert(op.id.clone(), op.clone());
            fresh.push(op);
        }
        Ok(fresh)
    }

    /// Add tags for `entity` that a `SetRemove` issued now should name:
    /// every add (SetAdd or Append) in this log not already removed.
    pub fn observed_adds(&self, entity: &Entity) -> Vec<OpId> {
        let mut adds = Vec::new();
        let mut removed = BTreeSet::new();
        for op in self.ops.values().filter(|op| &op.entity == entity) {
            match &op.kind {
                OpKind::SetAdd { .. } | OpKind::Append { .. } => adds.push(op.id.clone()),
                OpKind::SetRemove { observed } => removed.extend(observed.iter().cloned()),
                OpKind::Upsert { .. } | OpKind::Delete => {}
            }
        }
        adds.retain(|id| !removed.contains(id));
        adds
    }

    /// Current state of every entity.
    pub fn materialize(&self) -> State {
        materialize(self.ops.values())
    }
}
