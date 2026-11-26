#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::fts::build_fts;

fn phrase_hits(db: &std::path::Path, query: &str) -> Vec<(String, i64, i64, String)> {
    let conn = rusqlite::Connection::open(db).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT v.book, v.chapter, v.verse, v.version FROM verses v \
             JOIN verses_fts f ON f.rowid = v.id WHERE verses_fts MATCH ?1 \
             ORDER BY v.book, v.chapter, v.verse, v.version",
        )
        .unwrap();
    stmt.query_map([query], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })
    .unwrap()
    .map(|r| r.unwrap())
    .collect()
}

#[test]
fn living_water_phrase_hits_real_db_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_real(tmp.path(), "real.db");
    build_fts(&db).unwrap();
    let hits = phrase_hits(&db, "\"living water\"");
    let got: Vec<String> = hits
        .iter()
        .map(|(b, c, v, ver)| format!("{b} {c}:{v} {ver}"))
        .collect();
    assert_eq!(
        got,
        vec![
            "Genesis 26:19 LXXE",
            "John 4:10 NKJV",
            "John 4:11 NKJV",
            "John 7:38 NKJV",
            "Zechariah 14:8 LXXE",
        ]
    );
}

#[test]
fn fts_uses_spec_options_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    build_fts(&db).unwrap();
    build_fts(&db).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name='verses_fts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(sql.contains("content='verses'"), "{sql}");
    assert!(sql.contains("unicode61 remove_diacritics 2"), "{sql}");
    let triggers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND name LIKE 'verses_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(triggers, 3);
    let indexed: i64 = conn
        .query_row("SELECT COUNT(*) FROM verses_fts", [], |r| r.get(0))
        .unwrap();
    let verses: i64 = conn
        .query_row("SELECT COUNT(*) FROM verses", [], |r| r.get(0))
        .unwrap();
    assert_eq!(indexed, verses);
}

#[test]
fn triggers_keep_index_in_sync_on_insert_update_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    build_fts(&db).unwrap();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO verses (book, chapter, verse, text, version) VALUES ('Test', 1, 1, 'Zephyr blossoms here', 'NKJV')",
            [],
        )
        .unwrap();
    }
    assert_eq!(phrase_hits(&db, "zephyr").len(), 1);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("UPDATE verses SET text='quartz only' WHERE book='Test'", [])
            .unwrap();
    }
    assert!(phrase_hits(&db, "zephyr").is_empty());
    assert_eq!(phrase_hits(&db, "quartz").len(), 1);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("DELETE FROM verses WHERE book='Test'", [])
            .unwrap();
    }
    assert!(phrase_hits(&db, "quartz").is_empty());
}
