#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_content::swete::{
    write_corpus_db_multi, DbEntry, LowConfWord, PostOutput, VerseRow, WITNESS_ID,
};
use metanoia_content::swete_proof::{
    apply_corrections, build_queue, items_from_book, reviewer_ok, rfc3339_from_secs, Action,
    Correction,
};
use rusqlite::Connection;

fn verse(chapter: u32, v: u32, text: &str) -> VerseRow {
    VerseRow {
        work: "Genesis".into(),
        chapter,
        verse: v,
        native_ref: format!("{chapter}:{v}"),
        text: text.into(),
        status: "ocr".into(),
        mean_conf: 80.0,
        pages: vec!["oldtestamentingr01swetuoft_0033_grc".into()],
        flags: vec![],
        partial: false,
        token_flags: vec![],
    }
}

fn make_db(dir: &std::path::Path) -> std::path::PathBuf {
    let out = PostOutput {
        verses: vec![
            verse(1, 1, "ΕΝ ΑΡΧΗ ἐποίησεν ὁ θεὸς"),
            verse(1, 2, "ἡ δὲ γῆ ἦν"),
        ],
        apparatus: vec![],
        lowconf: vec![],
        leading_fragments: vec![],
        head_mismatches: vec![],
        dropped_noise_lines: 0,
    };
    let path = dir.join("grc-swete.db");
    write_corpus_db_multi(
        &[DbEntry {
            work: "Genesis".into(),
            title: "Genesis".into(),
            grp: "Law".into(),
            sub: String::new(),
            output: &out,
        }],
        &["oldtestamentingr01swetuoft".into()],
        &path,
    )
    .unwrap();
    path
}

fn corr(action: Action, verse: u32, reviewer: &str) -> Correction {
    Correction {
        work: "Genesis".into(),
        chapter: 1,
        verse,
        sub: String::new(),
        action,
        word_index: None,
        from: None,
        to: None,
        text: None,
        reviewer: reviewer.into(),
        ts: None,
        note: String::new(),
    }
}

fn edit(verse: u32, idx: usize, from: &str, to: &str, reviewer: &str) -> Correction {
    Correction {
        word_index: Some(idx),
        from: Some(from.into()),
        to: Some(to.into()),
        ..corr(Action::Edit, verse, reviewer)
    }
}

fn status(conn: &Connection, v: u32) -> String {
    conn.query_row(
        "SELECT p.status FROM swete_proof p JOIN units u ON u.id = p.unit_id WHERE u.verse = ?1",
        [v],
        |r| r.get(0),
    )
    .unwrap()
}

fn text(conn: &Connection, v: u32) -> String {
    conn.query_row(
        "SELECT t.text FROM texts t JOIN units u ON u.id = t.unit_id WHERE u.verse = ?1",
        [v],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn witness_row_is_a_non_shipping_cc0_draft_with_scan_attribution() {
    let dir = tempfile::tempdir().unwrap();
    let conn = Connection::open(make_db(dir.path())).unwrap();
    let (ships, lic, attr): (i64, String, String) = conn
        .query_row(
            "SELECT ships, license, attribution FROM witnesses WHERE id = ?1",
            [WITNESS_ID],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((ships, lic.as_str()), (0, "CC0-1.0"));
    assert!(attr.contains("archive.org/oldtestamentingr01swetuoft"));
}

#[test]
fn status_machine_model_then_human_then_second_human() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(make_db(dir.path())).unwrap();
    // A model fixes a word: ocr -> auto-checked, never beyond.
    let r = apply_corrections(
        &mut conn,
        &[edit(1, 0, "ΕΝ", "Ἐν", "model:vision-x")],
        false,
    )
    .unwrap();
    assert_eq!(r.applied, 1, "{r:?}");
    assert_eq!(status(&conn, 1), "auto-checked");
    assert!(text(&conn, 1).starts_with("Ἐν ΑΡΧΗ"));
    // A human edit proofreads it.
    let r = apply_corrections(
        &mut conn,
        &[edit(1, 1, "ΑΡΧΗ", "ἀρχῇ", "human:anna")],
        false,
    )
    .unwrap();
    assert_eq!(r.applied, 1);
    assert_eq!(status(&conn, 1), "proofread");
    // The same human cannot verify; a model cannot verify or change reviewed text.
    let r = apply_corrections(
        &mut conn,
        &[
            corr(Action::Verify, 1, "human:anna"),
            corr(Action::Verify, 1, "model:vision-x"),
            edit(1, 2, "ἐποίησεν", "ἐποίησε", "model:vision-x"),
        ],
        false,
    )
    .unwrap();
    assert_eq!(r.applied, 0, "{r:?}");
    assert_eq!(r.rejected.len(), 3);
    assert_eq!(status(&conn, 1), "proofread");
    // A different human verifies.
    let r = apply_corrections(&mut conn, &[corr(Action::Verify, 1, "human:ben")], false).unwrap();
    assert_eq!(r.applied, 1);
    assert_eq!(status(&conn, 1), "verified");
    assert_eq!(
        r.status_changes,
        vec![(
            "Genesis".into(),
            1,
            1,
            "proofread".into(),
            "verified".into()
        )]
    );
    // Provenance is logged for every applied step.
    let rows: Vec<(String, String, String, String)> = conn
        .prepare("SELECT reviewer, action, ts, status_after FROM proof_log ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].0, "model:vision-x");
    assert_eq!(rows[2].3, "verified");
    assert!(rows.iter().all(|r| r.2.len() == 20 && r.2.ends_with('Z')));
}

#[test]
fn stale_or_malformed_corrections_are_rejected_without_aborting_the_batch() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(make_db(dir.path())).unwrap();
    let r = apply_corrections(
        &mut conn,
        &[
            edit(1, 0, "WRONG", "x", "human"), // stale guard
            edit(1, 99, "x", "y", "human"),    // out of range
            corr(Action::Accept, 7, "human"),  // no such verse
            corr(Action::Accept, 1, "robot"),  // bad reviewer
            Correction {
                text: Some("ἡ δὲ γῆ ἦν ἀόρατος".into()),
                ..corr(Action::Edit, 2, "human")
            },
        ],
        false,
    )
    .unwrap();
    assert_eq!(r.applied, 1, "{r:?}");
    assert_eq!(r.rejected.len(), 4);
    assert_eq!(status(&conn, 1), "ocr");
    assert_eq!(text(&conn, 2), "ἡ δὲ γῆ ἦν ἀόρατος");
    assert_eq!(status(&conn, 2), "proofread");
}

#[test]
fn dry_run_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = Connection::open(make_db(dir.path())).unwrap();
    let r = apply_corrections(&mut conn, &[corr(Action::Accept, 1, "human")], true).unwrap();
    assert_eq!(r.applied, 1);
    assert_eq!(status(&conn, 1), "ocr");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM proof_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn reviewer_ids_and_timestamps() {
    assert!(reviewer_ok("human") && reviewer_ok("human:anna") && reviewer_ok("model:opus"));
    assert!(!reviewer_ok("model:") && !reviewer_ok("bot") && !reviewer_ok(""));
    assert_eq!(rfc3339_from_secs(0), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339_from_secs(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(rfc3339_from_secs(951_782_400), "2000-02-29T00:00:00Z");
}

#[test]
fn queue_lists_flagged_words_with_page_box_and_context() {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("Genesis");
    std::fs::create_dir_all(&book).unwrap();
    let v = verse(1, 1, "ΕΝ ΑΡΧΗ ἐποίησεν ὁ θεὸς");
    std::fs::write(
        book.join("verses.jsonl"),
        format!("{}\n", serde_json::to_string(&v).unwrap()),
    )
    .unwrap();
    let lw = |text: &str, conf: f32, idx: usize, reasons: &[&str]| LowConfWord {
        chapter: 1,
        verse: 1,
        page: "oldtestamentingr01swetuoft_0033_grc".into(),
        text: text.into(),
        conf,
        reasons: reasons.iter().map(|s| (*s).to_string()).collect(),
        word_index: idx,
        bbox: [315, 940, 74, 37],
    };
    let rows = [
        lw("ΑΡΧΗ", 90.0, 1, &["conf<85"]),
        lw("ΕΝ", 68.0, 0, &["conf<85"]),
        lw("ὁ", 95.0, 3, &["StrayChar"]),
    ];
    let body: String = rows
        .iter()
        .map(|l| format!("{}\n", serde_json::to_string(l).unwrap()))
        .collect();
    std::fs::write(book.join("lowconf.jsonl"), body).unwrap();
    let items = items_from_book(&book, "Genesis").unwrap();
    assert_eq!(items[1].id, "Genesis/1:1/0");
    assert_eq!(items[1].page_id, "oldtestamentingr01swetuoft_0033");
    assert_eq!(items[1].bbox, [315, 940, 74, 37]);
    assert!(items[1].verse_text.contains("ἐποίησεν"));
    // conf <= 85 or a validator hit; lowest confidence first.
    let q = build_queue(dir.path(), None, 85.0, None).unwrap();
    let ids: Vec<&str> = q.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, vec!["Genesis/1:1/0", "Genesis/1:1/3"]);
    assert_eq!(
        build_queue(dir.path(), None, 85.0, Some(1)).unwrap().len(),
        1
    );
    assert!(
        build_queue(dir.path(), Some(&["Exodus".to_string()]), 85.0, None)
            .unwrap()
            .is_empty()
    );
}
