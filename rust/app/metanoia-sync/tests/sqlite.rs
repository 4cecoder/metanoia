#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{dev, fields, highlight, note, set_add, upsert, user_db};
use metanoia_sync::store::{
    ensure_sync_schema, open_log, peer_record, persist_ops, record_peer_sync,
};
use metanoia_sync::{apply_to_user_db, materialize, Entity, OpKind, OpLog, SyncError};
use rusqlite::Connection;
use serde_json::json;

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn ops_persist_reload_and_rebuild_the_same_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("user.db");
    let mut a = OpLog::new(dev("a"));
    let mut b = OpLog::new(dev("b"));
    let o1 = upsert(
        &mut a,
        10,
        note("n1"),
        json!({"content": "one", "book": "Gen"}),
    );
    let o2 = upsert(&mut b, 20, note("n1"), json!({"content": "two"}));
    let o3 = set_add(&mut a, 30, highlight(4), json!({"color": "#123"}));
    let remote = vec![o2.clone()];
    a.apply_remote(40, remote).unwrap();

    let expected_state = a.materialize();
    let expected_vv = a.version_vector();
    let last_hlc = a.ops().map(|o| o.hlc.clone()).max().unwrap();

    {
        let mut conn = Connection::open(&path).unwrap();
        ensure_sync_schema(&conn).unwrap();
        let inserted = persist_ops(&mut conn, &[o1.clone(), o3.clone(), o2.clone()]).unwrap();
        assert_eq!(inserted, 3);
    }

    let conn = Connection::open(&path).unwrap();
    let mut reloaded = open_log(&conn, dev("a")).unwrap();
    assert_eq!(reloaded.materialize(), expected_state);
    assert_eq!(reloaded.version_vector(), expected_vv);
    assert_eq!(reloaded.len(), a.len());

    // The clock resumes past every persisted stamp, and the local sequence
    // continues after the last local op.
    let next = reloaded.append_local(0, note("fresh"), OpKind::Delete);
    assert!(next.hlc > last_hlc);
    assert_eq!(next.id.seq, o3.id.seq + 1);
}

#[test]
fn persisting_the_same_ops_twice_is_a_no_op() {
    let mut conn = user_db();
    ensure_sync_schema(&conn).unwrap();
    let mut a = OpLog::new(dev("a"));
    let o = upsert(&mut a, 1, note("n"), json!({"content": "x"}));
    assert_eq!(persist_ops(&mut conn, std::slice::from_ref(&o)).unwrap(), 1);
    assert_eq!(persist_ops(&mut conn, std::slice::from_ref(&o)).unwrap(), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM ops"), 1);
}

#[test]
fn forged_op_with_a_stored_id_aborts_the_whole_batch() {
    let mut conn = user_db();
    ensure_sync_schema(&conn).unwrap();
    let mut a = OpLog::new(dev("a"));
    let genuine = upsert(&mut a, 1, note("n"), json!({"content": "real"}));
    persist_ops(&mut conn, std::slice::from_ref(&genuine)).unwrap();

    let other = upsert(&mut a, 2, note("m"), json!({"content": "new"}));
    let mut forged = genuine.clone();
    forged.kind = OpKind::Delete;
    let err = persist_ops(&mut conn, &[other, forged]).unwrap_err();
    assert!(matches!(err, SyncError::Conflict(_)));
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM ops"),
        1,
        "batch rolled back"
    );
}

#[test]
fn peer_sync_bookkeeping_round_trips() {
    let conn = user_db();
    ensure_sync_schema(&conn).unwrap();
    let mut a = OpLog::new(dev("a"));
    upsert(&mut a, 1, note("n"), json!({"c": 1}));
    let vv = a.version_vector();
    record_peer_sync(&conn, &dev("pixel"), "Pixel 9", &vv, 1_700_000_000_000).unwrap();
    let rec = peer_record(&conn, &dev("pixel")).unwrap().unwrap();
    assert_eq!(rec.label, "Pixel 9");
    assert_eq!(rec.vv, vv);
    assert_eq!(rec.last_synced_ms, 1_700_000_000_000);
    assert!(peer_record(&conn, &dev("nobody")).unwrap().is_none());
}

#[test]
fn adapter_writes_expected_user_rows_and_follows_later_states() {
    let mut conn = user_db();
    let mut log = OpLog::new(dev("a"));
    let ops = vec![
        log.append_local(
            1,
            note("n1"),
            OpKind::Upsert {
                fields: fields(json!({"book": "John", "chapter": 3, "verse": 16, "content": "For God so loved"})),
            },
        ),
        log.append_local(
            2,
            Entity::Highlight { book: "John".into(), chapter: 3, verse: 16 },
            OpKind::SetAdd { fields: fields(json!({"color": "#ffcc00"})) },
        ),
        log.append_local(
            3,
            Entity::Bookmark { key: "bm1".into() },
            OpKind::SetAdd { fields: fields(json!({"book": "Gen", "chapter": 1, "verse": 1, "note": "start"})) },
        ),
        log.append_local(
            4,
            Entity::Favorite { strongs: "G25".into() },
            OpKind::Upsert { fields: fields(json!({"lemma": "agapao", "definition": "love"})) },
        ),
        log.append_local(
            5,
            Entity::Vocab { id: "v1".into() },
            OpKind::Upsert { fields: fields(json!({"word": "agape", "language": "grc", "strongs": "G26"})) },
        ),
        log.append_local(
            6,
            Entity::ReadingEvent { id: "r1".into() },
            OpKind::Append { fields: fields(json!({"book": "John", "chapter": 3, "timestamp": 999})) },
        ),
        log.append_local(
            7,
            Entity::Setting { key: "font".into() },
            OpKind::Upsert { fields: fields(json!({"value": "serif"})) },
        ),
        log.append_local(
            8,
            Entity::InsightsGoal { key: "weekly".into() },
            OpKind::Upsert { fields: fields(json!({"value": 5})) },
        ),
    ];
    let state = materialize(ops.iter());
    let report = apply_to_user_db(&mut conn, &state).unwrap();
    assert_eq!(report.written, 8);
    assert_eq!(report.removed, 0);

    let (content, book): (String, String) = conn
        .query_row("SELECT content, book FROM notes", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(
        (content.as_str(), book.as_str()),
        ("For God so loved", "John")
    );
    let color: String = conn
        .query_row(
            "SELECT color FROM highlights WHERE book='John' AND chapter=3 AND verse=16",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(color, "#ffcc00");
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM bookmarks WHERE note = 'start'"),
        1
    );
    let lemma: String = conn
        .query_row(
            "SELECT lemma FROM lexical_favorites WHERE strongs='G25'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(lemma, "agapao");
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM vocab_list WHERE word='agape' AND id = 1"
        ),
        1
    );
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM reading_events WHERE timestamp = 999"
        ),
        1
    );
    let setting: String = conn
        .query_row("SELECT value FROM meta WHERE key='setting:font'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(setting, "serif");
    assert_eq!(
        count(
            &conn,
            "SELECT COUNT(*) FROM meta WHERE key='insights_goal:weekly'"
        ),
        1
    );

    // Idempotent: same state again changes nothing about row counts or ids.
    let note_id_before: i64 = conn
        .query_row("SELECT id FROM notes", [], |r| r.get(0))
        .unwrap();
    apply_to_user_db(&mut conn, &state).unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notes"), 1);
    let note_id_after: i64 = conn
        .query_row("SELECT id FROM notes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        note_id_before, note_id_after,
        "rowids stay stable across applies"
    );

    // A later state: content edited, highlight removed, favorite deleted.
    let edit = log.append_local(
        10,
        note("n1"),
        OpKind::Upsert {
            fields: fields(json!({"content": "edited"})),
        },
    );
    let hl = Entity::Highlight {
        book: "John".into(),
        chapter: 3,
        verse: 16,
    };
    let remove = log.append_local(
        11,
        hl.clone(),
        OpKind::SetRemove {
            observed: log.observed_adds(&hl),
        },
    );
    let drop_fav = log.append_local(
        12,
        Entity::Favorite {
            strongs: "G25".into(),
        },
        OpKind::Delete,
    );
    let mut all = ops.clone();
    all.extend([edit, remove, drop_fav]);
    let later = materialize(all.iter());
    let report = apply_to_user_db(&mut conn, &later).unwrap();
    assert_eq!(report.removed, 2);
    let content: String = conn
        .query_row(
            "SELECT content FROM notes WHERE id = ?1",
            [note_id_before],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(content, "edited");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM highlights"), 0);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM lexical_favorites"), 0);
}

#[test]
fn unmanaged_rows_are_left_alone() {
    let mut conn = user_db();
    conn.execute(
        "INSERT INTO notes (book, chapter, verse, content) VALUES ('Ps', 23, 1, 'local only')",
        [],
    )
    .unwrap();
    let mut log = OpLog::new(dev("a"));
    let op = upsert(
        &mut log,
        1,
        note("synced"),
        json!({"book": "Gen", "chapter": 1, "verse": 1, "content": "x"}),
    );
    let state = materialize([&op]);
    apply_to_user_db(&mut conn, &state).unwrap();
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM notes"), 2);
    let local: String = conn
        .query_row("SELECT content FROM notes WHERE book = 'Ps'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(local, "local only");
}

#[test]
fn failed_apply_leaves_user_db_unchanged() {
    let mut conn = user_db();
    conn.execute_batch("DROP TABLE vocab_list;").unwrap();
    let mut log = OpLog::new(dev("a"));
    let n = upsert(
        &mut log,
        1,
        note("n"),
        json!({"book": "Gen", "chapter": 1, "verse": 1, "content": "x"}),
    );
    let v = log.append_local(
        2,
        Entity::Vocab { id: "v".into() },
        OpKind::Upsert {
            fields: fields(json!({"word": "w"})),
        },
    );
    let state = materialize([&n, &v]);
    assert!(apply_to_user_db(&mut conn, &state).is_err());
    assert_eq!(
        count(&conn, "SELECT COUNT(*) FROM notes"),
        0,
        "note write rolled back"
    );
}
