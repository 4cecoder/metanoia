#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::strongs::normalize_strongs;

fn join_count(db: &std::path::Path, on: &str) -> i64 {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row(
        &format!("SELECT COUNT(*) FROM interlinear i JOIN lexicon l ON l.strongs = {on}"),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn bare_strongs_join_hit_rate_before_and_after_normalization() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_real(tmp.path(), "real.db");
    // Before: only rows that already carry a prefix can ever join.
    assert_eq!(join_count(&db, "i.strongs"), 2691);

    let report = normalize_strongs(&db).unwrap();
    assert_eq!(report.rows_with_strongs, 166416);
    assert_eq!(report.unresolved, 80, "lone H prefix rows stay NULL");
    // After: the normalized column joins the lexicon for every resolvable row.
    assert_eq!(join_count(&db, "i.strongs_norm"), 165603);
}

#[test]
fn normalization_rules_hold_for_every_row() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    normalize_strongs(&db).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let mut stmt = conn
        .prepare("SELECT source, strongs, strongs_norm FROM interlinear")
        .unwrap();
    let rows: Vec<(String, Option<String>, Option<String>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(!rows.is_empty());
    for (source, raw, norm) in rows {
        let raw = raw.unwrap_or_default();
        let expected = if raw.is_empty() || raw == "G" || raw == "H" {
            None
        } else if raw.starts_with('G') || raw.starts_with('H') {
            Some(raw.clone())
        } else {
            let prefix = if source == "MT" { "H" } else { "G" };
            Some(format!("{prefix}{raw}"))
        };
        assert_eq!(norm, expected, "source={source} strongs={raw:?}");
    }
}

#[test]
fn normalization_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db = common::copy_fixture(tmp.path(), "f.db");
    let first = normalize_strongs(&db).unwrap();
    let second = normalize_strongs(&db).unwrap();
    assert_eq!(first.unresolved, second.unresolved);
    assert_eq!(first.updated, second.updated);
}
