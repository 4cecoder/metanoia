#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{dev, fields};
use metanoia_sync::{materialize, DeviceId, Entity, Op, OpId, OpKind, OpLog};
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
enum Step {
    /// A local edit on one replica. `entity` selects a record from a small
    /// pool so that replicas collide often.
    Local {
        replica: u8,
        entity: u8,
        choice: u8,
        value: u8,
    },
    /// Anti-entropy from `from` to `to`. `twice` replays the same batch.
    Send { from: u8, to: u8, twice: bool },
    /// Sets which replicas are connected: replica i is in group bit i of `group`.
    /// `group == 0` puts everyone together (healed network).
    Partition { group: u8 },
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (0u8..4, 0u8..8, any::<u8>(), any::<u8>())
            .prop_map(|(replica, entity, choice, value)| Step::Local { replica, entity, choice, value }),
        4 => (0u8..4, 0u8..4, any::<bool>())
            .prop_map(|(from, to, twice)| Step::Send { from, to, twice }),
        1 => (0u8..16).prop_map(|group| Step::Partition { group }),
    ]
}

fn side(group: u8, replica: usize) -> bool {
    (group >> replica) & 1 == 1
}

/// Makes one local op on `log`, chosen by the selectors.
fn local_op(log: &mut OpLog, now: u64, entity: u8, choice: u8, value: u8, tag: u64) {
    let v = u64::from(value);
    let pick = |n: u64| (v % n) as u32;
    match entity % 8 {
        0 => {
            let e = Entity::Note {
                id: format!("n{}", v % 3),
            };
            if choice % 3 == 0 {
                log.append_local(now, e, OpKind::Delete);
            } else {
                let f = fields(json!({"content": format!("c{v}"), "book": "Gen"}));
                log.append_local(now, e, OpKind::Upsert { fields: f });
            }
        }
        1 => set_op(
            log,
            now,
            Entity::Highlight {
                book: "Gen".into(),
                chapter: 1,
                verse: pick(2) + 1,
            },
            choice,
            v,
        ),
        2 => set_op(
            log,
            now,
            Entity::Bookmark {
                key: format!("b{}", v % 2),
            },
            choice,
            v,
        ),
        3 => {
            let e = Entity::Favorite {
                strongs: format!("H{}", v % 3),
            };
            if choice % 2 == 0 {
                log.append_local(now, e, OpKind::Delete);
            } else {
                let f = fields(json!({"lemma": "x", "definition": format!("d{v}")}));
                log.append_local(now, e, OpKind::Upsert { fields: f });
            }
        }
        4 => {
            let e = Entity::Vocab {
                id: format!("v{}", v % 2),
            };
            let f = fields(json!({"word": format!("w{v}")}));
            log.append_local(now, e, OpKind::Upsert { fields: f });
        }
        5 => {
            let e = Entity::ReadingEvent {
                id: format!("r{tag}-{}", log.device().as_str()),
            };
            let f = fields(json!({"book": "John", "chapter": pick(21) + 1, "timestamp": now}));
            log.append_local(now, e, OpKind::Append { fields: f });
        }
        6 => {
            let e = Entity::Setting {
                key: format!("s{}", v % 2),
            };
            if choice % 4 == 0 {
                log.append_local(now, e, OpKind::Delete);
            } else {
                log.append_local(
                    now,
                    e,
                    OpKind::Upsert {
                        fields: fields(json!({"value": v})),
                    },
                );
            }
        }
        _ => {
            let e = Entity::InsightsGoal {
                key: "weekly".into(),
            };
            let f = fields(json!({"target": v}));
            log.append_local(now, e, OpKind::Upsert { fields: f });
        }
    }
}

fn set_op(log: &mut OpLog, now: u64, entity: Entity, choice: u8, v: u64) {
    if choice % 2 == 0 {
        let f = fields(json!({"color": format!("#{}", v % 4)}));
        log.append_local(now, entity, OpKind::SetAdd { fields: f });
    } else {
        let observed = log.observed_adds(&entity);
        log.append_local(now, entity, OpKind::SetRemove { observed });
    }
}

/// One anti-entropy exchange. Checks the version-vector diff is exact: every
/// op the receiver lacks is sent, nothing the vector covers is sent, and
/// replaying the batch adds nothing.
fn exchange(from: &OpLog, to: &mut OpLog, now: u64, twice: bool) -> Result<(), TestCaseError> {
    let vv = to.version_vector();
    let sent = from.ops_since(&vv);
    let sent_ids: BTreeSet<OpId> = sent.iter().map(|o| o.id.clone()).collect();
    prop_assert_eq!(sent_ids.len(), sent.len(), "batch has duplicate ids");
    for op in from.ops() {
        if !to.contains(&op.id) {
            prop_assert!(
                sent_ids.contains(&op.id),
                "missing op {:?} was not sent",
                op.id
            );
        }
    }
    for op in &sent {
        prop_assert!(
            !vv.covers(&op.id),
            "op {:?} is covered by the vector and must not be sent",
            op.id
        );
    }
    let expected_new = sent.iter().filter(|o| !to.contains(&o.id)).count();
    let fresh = to
        .apply_remote(now, sent.clone())
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
    prop_assert_eq!(fresh.len(), expected_new);
    if twice {
        let again = to
            .apply_remote(now, sent)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert!(again.is_empty(), "replayed batch must be a no-op");
    }
    Ok(())
}

/// Pairwise exchanges in every direction until nothing changes.
fn full_anti_entropy(logs: &mut [OpLog], now: u64) -> Result<(), TestCaseError> {
    let n = logs.len();
    loop {
        let mut changed = false;
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                let before = logs[j].len();
                let sent = logs[i].ops_since(&logs[j].version_vector());
                logs[j]
                    .apply_remote(now, sent)
                    .map_err(|e| TestCaseError::fail(e.to_string()))?;
                changed |= logs[j].len() != before;
            }
        }
        if !changed {
            return Ok(());
        }
    }
}

fn run(n: usize, skews: &[u64], steps: &[Step]) -> Result<(), TestCaseError> {
    let mut logs: Vec<OpLog> = (0..n)
        .map(|i| OpLog::new(DeviceId::new(format!("dev{i}")).unwrap()))
        .collect();
    let mut group = 0u8;
    for (t, step) in steps.iter().enumerate() {
        let t = t as u64;
        match *step {
            Step::Partition { group: g } => group = g,
            Step::Local {
                replica,
                entity,
                choice,
                value,
            } => {
                let r = usize::from(replica) % n;
                let now = t * 10 + skews[r];
                local_op(&mut logs[r], now, entity, choice, value, t);
            }
            Step::Send { from, to, twice } => {
                let (f, d) = (usize::from(from) % n, usize::from(to) % n);
                if f == d || side(group, f) != side(group, d) {
                    continue;
                }
                let now = t * 10 + skews[d];
                let (src, dst) = if f < d {
                    let (lo, hi) = logs.split_at_mut(d);
                    (&lo[f], &mut hi[0])
                } else {
                    let (lo, hi) = logs.split_at_mut(f);
                    (&hi[0], &mut lo[d])
                };
                exchange(src, dst, now, twice)?;
            }
        }
    }
    full_anti_entropy(&mut logs, 1_000_000_000)?;

    let reference = logs[0].materialize();
    let ids: BTreeSet<OpId> = logs[0].ops().map(|o| o.id.clone()).collect();
    for log in &logs {
        prop_assert_eq!(log.materialize(), reference.clone(), "replicas diverged");
        let other: BTreeSet<OpId> = log.ops().map(|o| o.id.clone()).collect();
        prop_assert_eq!(&other, &ids);
    }

    // Order independence and idempotence of the fold itself.
    let ops: Vec<&Op> = logs[0].ops().collect();
    let reversed = materialize(ops.iter().rev().copied());
    prop_assert_eq!(&reversed, &reference);
    let rotated_at = ops.len() / 3;
    let rotated = materialize(
        ops[rotated_at..]
            .iter()
            .chain(ops[..rotated_at].iter())
            .copied(),
    );
    prop_assert_eq!(&rotated, &reference);
    let doubled = materialize(ops.iter().chain(ops.iter()).copied());
    prop_assert_eq!(&doubled, &reference);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// 2 to 4 replicas with clock skew, random local edits, random delivery
    /// order and duplication, and partitions. After full anti-entropy, every
    /// replica holds the same op set and materializes the same state, and the
    /// fold is independent of op order and duplication.
    #[test]
    fn replicas_converge_under_random_delivery_partitions_and_duplication(
        n in 2usize..=4,
        skews in prop::collection::vec(prop_oneof![Just(0u64), 0u64..5_000, Just(3_600_000u64)], 4),
        steps in prop::collection::vec(step(), 1..160),
    ) {
        run(n, &skews, &steps)?;
    }
}

#[test]
fn out_of_order_delivery_keeps_prefix_honest_and_resend_is_harmless() {
    let mut a = OpLog::new(dev("a"));
    let o1 = a.append_local(1, Entity::Note { id: "n".into() }, OpKind::Delete);
    a.append_local(2, Entity::Note { id: "m".into() }, OpKind::Delete);
    let o3 = a.append_local(3, Entity::Note { id: "k".into() }, OpKind::Delete);

    let mut b = OpLog::new(dev("b"));
    // b receives seq 1 and seq 3 but not 2.
    b.apply_remote(10, vec![o1.clone(), o3.clone()]).unwrap();
    let vv = b.version_vector();
    assert_eq!(vv.get(&dev("a")), 1, "gap at seq 2 caps the prefix");

    let resend = a.ops_since(&vv);
    let seqs: Vec<u64> = resend.iter().map(|o| o.id.seq).collect();
    assert!(seqs.contains(&2), "missing op must be sent");
    assert!(!seqs.contains(&1), "covered op must not be sent");

    let fresh = b.apply_remote(11, resend).unwrap();
    assert_eq!(
        fresh.len(),
        1,
        "only seq 2 is new; seq 3 is a harmless resend"
    );
    assert_eq!(b.version_vector().get(&dev("a")), 3);
    assert_eq!(b.materialize(), a.materialize());
}

#[test]
fn full_exchange_transfers_exactly_the_missing_ops_between_two_logs() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    for i in 0..5 {
        a.append_local(
            i,
            Entity::Note {
                id: format!("a{i}"),
            },
            OpKind::Delete,
        );
    }
    for i in 0..3 {
        b.append_local(
            i,
            Entity::Note {
                id: format!("b{i}"),
            },
            OpKind::Delete,
        );
    }
    let to_b = a.ops_since(&b.version_vector());
    assert_eq!(to_b.len(), 5, "b has none of a's ops");
    b.apply_remote(100, to_b).unwrap();
    let to_a = b.ops_since(&a.version_vector());
    assert_eq!(to_a.len(), 3, "a has none of b's ops");
    a.apply_remote(100, to_a).unwrap();
    assert_eq!(a.len(), 8);
    assert_eq!(a.materialize(), b.materialize());
    assert!(a.ops_since(&b.version_vector()).is_empty());
}
