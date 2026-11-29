#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{
    delete, dev, fields, highlight, note, set_add, set_remove_observed, sync_one_way, upsert,
};
use metanoia_sync::{materialize, Entity, OpKind, OpLog, SyncError};
use serde_json::json;

/// Applies the same ops in two orders and checks the materialized states match.
fn both_orders_agree(ops: &[metanoia_sync::Op]) -> metanoia_sync::State {
    let forward = materialize(ops.iter());
    let reverse = materialize(ops.iter().rev());
    assert_eq!(forward, reverse);
    forward
}

#[test]
fn lww_is_per_field_not_per_record() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let o1 = upsert(
        &mut a,
        10,
        note("n"),
        json!({"content": "first", "book": "Gen"}),
    );
    let o2 = upsert(&mut b, 20, note("n"), json!({"content": "second"}));
    let state = both_orders_agree(&[o1, o2]);
    let fields = state.get(&note("n")).unwrap();
    assert_eq!(fields["content"], json!("second"), "newer field write wins");
    assert_eq!(
        fields["book"],
        json!("Gen"),
        "untouched field keeps its value"
    );
}

#[test]
fn lww_older_write_arriving_later_does_not_win() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let older = upsert(&mut a, 10, note("n"), json!({"content": "old"}));
    let newer = upsert(&mut b, 30, note("n"), json!({"content": "new"}));
    let state = both_orders_agree(&[newer.clone(), older.clone()]);
    assert_eq!(state.get(&note("n")).unwrap()["content"], json!("new"));
}

#[test]
fn equal_physical_time_breaks_on_device_then_counter() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let oa = upsert(&mut a, 50, note("n"), json!({"content": "from a"}));
    let ob = upsert(&mut b, 50, note("n"), json!({"content": "from b"}));
    let state = both_orders_agree(&[oa, ob]);
    // Same ms and counter 0 on both devices, so "b" > "a" decides.
    assert_eq!(state.get(&note("n")).unwrap()["content"], json!("from b"));
}

#[test]
fn tombstone_beats_older_upsert() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let w = upsert(&mut a, 10, note("n"), json!({"content": "x"}));
    let d = delete(&mut b, 20, note("n"));
    let state = both_orders_agree(&[w, d]);
    assert!(state.get(&note("n")).is_none());
}

#[test]
fn newer_upsert_after_delete_resurrects_only_with_newer_hlc() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let before = upsert(&mut a, 10, note("n"), json!({"content": "old body"}));
    let del = delete(&mut b, 20, note("n"));

    // Upsert stamped before the delete does not bring the note back.
    let mut c = OpLog::new(dev("c"));
    let stale = upsert(
        &mut c,
        15,
        note("n"),
        json!({"content": "late stale write"}),
    );
    let state = both_orders_agree(&[before.clone(), del.clone(), stale]);
    assert!(
        state.get(&note("n")).is_none(),
        "older upsert stays deleted"
    );

    // Upsert stamped after the delete resurrects it, and only fields written
    // after the delete survive, so pre-delete content does not come back.
    let mut d = OpLog::new(dev("d"));
    let fresh = upsert(&mut d, 25, note("n"), json!({"content": "revived"}));
    let state = both_orders_agree(&[before, del, fresh]);
    let revived = state.get(&note("n")).expect("newer upsert resurrects");
    assert_eq!(revived, &fields(json!({"content": "revived"})));
}

#[test]
fn set_add_wins_over_concurrent_remove_that_did_not_observe_it() {
    let h = highlight(1);
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let mut c = OpLog::new(dev("c"));

    // A adds; B observes it, then removes it.
    let add_a = set_add(&mut a, 10, h.clone(), json!({"color": "#ff0"}));
    sync_one_way(&a, &mut b, 11);
    let remove_b = set_remove_observed(&mut b, 20, h.clone());
    // C concurrently adds again with a new tag B never observed.
    let add_c = set_add(&mut c, 15, h.clone(), json!({"color": "#0f0"}));

    let ops = [add_a, remove_b, add_c];
    let state = both_orders_agree(&ops);
    let view = state.get(&h).expect("concurrent add survives the remove");
    assert_eq!(view["color"], json!("#0f0"));
}

#[test]
fn set_remove_only_removes_observed_tags() {
    let h = highlight(2);
    let mut a = OpLog::new(dev("a"));
    let add_old = set_add(&mut a, 10, h.clone(), json!({"color": "#111"}));
    let remove = set_remove_observed(&mut a, 11, h.clone());
    assert!(a.materialize().get(&h).is_none());
    // A tag created after the remove is not affected by it.
    let add_new = set_add(&mut a, 12, h.clone(), json!({"color": "#222"}));
    let state = materialize([&add_old, &remove, &add_new]);
    assert_eq!(state.get(&h).unwrap()["color"], json!("#222"));
}

#[test]
fn removing_a_highlight_removes_it_for_every_replica_after_sync() {
    let h = highlight(3);
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    set_add(&mut a, 10, h.clone(), json!({"color": "#abc"}));
    sync_one_way(&a, &mut b, 11);
    set_remove_observed(&mut b, 12, h.clone());
    sync_one_way(&b, &mut a, 13);
    assert!(a.materialize().get(&h).is_none());
    assert!(b.materialize().get(&h).is_none());
}

#[test]
fn append_is_idempotent_by_op_id() {
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let event = a.append_local(
        10,
        Entity::ReadingEvent { id: "r1".into() },
        OpKind::Append {
            fields: fields(json!({"book": "John", "chapter": 3, "timestamp": 10})),
        },
    );
    let first = b.apply_remote(11, vec![event.clone()]).unwrap();
    assert_eq!(first.len(), 1);
    let again = b
        .apply_remote(12, vec![event.clone(), event.clone()])
        .unwrap();
    assert!(again.is_empty(), "replayed append is a no-op");
    assert_eq!(b.len(), 1);
    assert_eq!(b.materialize(), a.materialize());
}

#[test]
fn same_op_id_with_different_content_is_a_conflict_and_changes_nothing() {
    let mut a = OpLog::new(dev("a"));
    let genuine = upsert(&mut a, 10, note("n"), json!({"content": "real"}));
    let mut forged = genuine.clone();
    forged.kind = OpKind::Upsert {
        fields: fields(json!({"content": "forged"})),
    };
    let mut b = OpLog::new(dev("b"));
    b.apply_remote(11, vec![genuine.clone()]).unwrap();
    let err = b.apply_remote(12, vec![forged]).unwrap_err();
    assert!(matches!(err, SyncError::Conflict(_)));
    assert_eq!(
        b.materialize().get(&note("n")).unwrap()["content"],
        json!("real")
    );
}

#[test]
fn invalid_op_rejects_whole_batch_without_partial_apply() {
    let mut a = OpLog::new(dev("a"));
    let good = upsert(&mut a, 10, note("n"), json!({"content": "ok"}));
    let mut bad = good.clone();
    bad.id.seq = 0;
    let mut b = OpLog::new(dev("b"));
    assert!(b.apply_remote(11, vec![good, bad]).is_err());
    assert!(b.is_empty());
}

#[test]
fn applying_our_own_ops_back_never_reuses_their_sequence_numbers() {
    let mut a = OpLog::new(dev("a"));
    let mine = upsert(&mut a, 10, note("n1"), json!({"c": 1}));
    // Simulate a restore onto an empty log, which then receives the old op.
    let mut restored = OpLog::new(dev("a"));
    restored.apply_remote(20, vec![mine.clone()]).unwrap();
    let next = upsert(&mut restored, 30, note("n2"), json!({"c": 2}));
    assert_eq!(next.id.seq, mine.id.seq + 1);
}
