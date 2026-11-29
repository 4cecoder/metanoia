//! Pure fold from an op set to the current state of every entity.
//!
//! Every rule below is a max, a set union or a set difference, so the result
//! depends only on the *set* of ops: delivery order, duplication and
//! interleaving cannot change it.
//!
//! Rules per entity:
//! * Field LWW: each field keeps the write with the greatest `(Hlc, OpId)`.
//! * Tombstone: `Delete` sets a floor `D` = greatest delete HLC. Anything
//!   with HLC <= `D` is discarded (fields, tags and upserts alike).
//! * Resurrection: after a delete, the entity is live again only if some
//!   `Upsert` with HLC > `D` exists. The fields shown are only those written
//!   after `D`, so content from before the delete never comes back.
//! * OR-set: `SetAdd` creates a tag (its op id). A tag is live when no
//!   `SetRemove` names it and its HLC > `D`. The displayed payload is the
//!   live tag with the greatest stamp, overlaid on the LWW fields.
//! * Append: a tag like `SetAdd`, never removed in practice. Idempotent by
//!   op id.

use crate::hlc::Hlc;
use crate::op::{Entity, Fields, Op, OpId, OpKind};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Current value of every live entity.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    entities: BTreeMap<Entity, Fields>,
}

impl State {
    pub fn get(&self, entity: &Entity) -> Option<&Fields> {
        self.entities.get(entity)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Entity, &Fields)> {
        self.entities.iter()
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

/// Folds `ops` into the current state. Order-independent and idempotent.
pub fn materialize<'a>(ops: impl IntoIterator<Item = &'a Op>) -> State {
    let mut cells: BTreeMap<Entity, Cell> = BTreeMap::new();
    for op in ops {
        cells.entry(op.entity.clone()).or_default().apply(op);
    }
    let entities = cells
        .into_iter()
        .filter_map(|(entity, cell)| cell.view().map(|fields| (entity, fields)))
        .collect();
    State { entities }
}

type Stamp = (Hlc, OpId);

#[derive(Debug, Clone, PartialEq)]
struct Reg {
    stamp: Stamp,
    value: Value,
}

#[derive(Debug, Default)]
struct Cell {
    upsert_latest: Option<Hlc>,
    fields: BTreeMap<String, Reg>,
    tags: BTreeMap<OpId, Reg>,
    removed: BTreeSet<OpId>,
    deleted: Option<Hlc>,
}

impl Cell {
    fn apply(&mut self, op: &Op) {
        let stamp = (op.hlc.clone(), op.id.clone());
        match &op.kind {
            OpKind::Upsert { fields } => {
                if self.upsert_latest.as_ref().is_none_or(|h| *h < op.hlc) {
                    self.upsert_latest = Some(op.hlc.clone());
                }
                for (name, value) in fields {
                    let newer = self.fields.get(name).is_none_or(|cur| cur.stamp < stamp);
                    if newer {
                        self.fields.insert(
                            name.clone(),
                            Reg {
                                stamp: stamp.clone(),
                                value: value.clone(),
                            },
                        );
                    }
                }
            }
            OpKind::Delete => {
                if self.deleted.as_ref().is_none_or(|d| *d < op.hlc) {
                    self.deleted = Some(op.hlc.clone());
                }
            }
            OpKind::SetAdd { fields } | OpKind::Append { fields } => {
                self.tags.entry(op.id.clone()).or_insert(Reg {
                    stamp,
                    value: Value::Object(fields.clone()),
                });
            }
            OpKind::SetRemove { observed } => {
                self.removed.extend(observed.iter().cloned());
            }
        }
    }

    fn after_floor(&self, hlc: &Hlc) -> bool {
        self.deleted.as_ref().is_none_or(|d| hlc > d)
    }

    fn view(&self) -> Option<Fields> {
        let upsert_alive = self
            .upsert_latest
            .as_ref()
            .is_some_and(|h| self.after_floor(h));
        let live_tags: Vec<(&OpId, &Reg)> = self
            .tags
            .iter()
            .filter(|(id, reg)| !self.removed.contains(id) && self.after_floor(&reg.stamp.0))
            .collect();
        if !upsert_alive && live_tags.is_empty() {
            return None;
        }
        let mut out = Fields::new();
        for (name, reg) in &self.fields {
            if self.after_floor(&reg.stamp.0) {
                out.insert(name.clone(), reg.value.clone());
            }
        }
        let newest_tag = live_tags.iter().max_by(|a, b| a.1.stamp.cmp(&b.1.stamp));
        if let Some((_, reg)) = newest_tag {
            if let Value::Object(payload) = &reg.value {
                for (name, value) in payload {
                    out.insert(name.clone(), value.clone());
                }
            }
        }
        Some(out)
    }
}
