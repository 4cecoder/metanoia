#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Schema v2 (multi-witness corpus): tables, license gate, witness writes and
//! the shipping-only pack export.

use metanoia_content::corpus::{
    self, license_ships, Token, VerseRecord, WitnessSpec, SCHEMA_VERSION,
};
use rusqlite::Connection;

fn spec(id: &str, license: &str, script: &str) -> WitnessSpec {
    WitnessSpec {
        id: id.to_string(),
        name: format!("{id} test witness"),
        language: "grc".to_string(),
        script: script.to_string(),
        edition: "test edition".to_string(),
        source_url: "https://example.invalid/source".to_string(),
        license: license.to_string(),
        attribution: "test attribution".to_string(),
    }
}

fn verse(work: &str, chapter: u32, verse: u32, text: &str) -> VerseRecord {
    VerseRecord {
        work: work.to_string(),
        chapter,
        verse,
        native_ref: format!("{work} {chapter}:{verse}"),
        text: text.to_string(),
        tokens: text
            .split(' ')
            .map(|w| Token {
                surface: w.to_string(),
                lemma: None,
                morph: None,
                strongs: Some("G1".to_string()),
                gloss: None,
            })
            .collect(),
    }
}

fn table_names(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn create_tables_makes_every_v2_table() {
    let conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let tables = table_names(&conn);
    for expected in [
        "works",
        "witnesses",
        "units",
        "texts",
        "tokens",
        "alignments",
        "work_info",
        "manuscripts",
        "witness_sources",
        "lineage",
        "citations",
        "schema_meta",
    ] {
        assert!(tables.iter().any(|t| t == expected), "missing {expected}");
    }
    // The v1 verses table is not part of v2.
    assert!(!tables.iter().any(|t| t == "verses"));
}

#[test]
fn create_tables_is_idempotent_and_records_schema_version() {
    let conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    corpus::create_tables(&conn).unwrap();
    let version: String = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION.to_string());
    assert_eq!(SCHEMA_VERSION, 2);
}

#[test]
fn works_are_seeded_from_the_canon_table() {
    let conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n as usize, metanoia_core::canon::books().len());
    let group: String = conn
        .query_row("SELECT grp FROM works WHERE id='Tobit'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(group, "Deuterocanonical");
}

#[test]
fn license_gate_ships_only_open_licenses() {
    for ok in [
        "Public Domain",
        "PD",
        "CC0",
        "CC0-1.0",
        "CC-BY-4.0",
        "CC BY 3.0",
        "CC-BY-SA-4.0",
    ] {
        assert!(license_ships(ok), "{ok} should ship");
    }
    for blocked in [
        "CC-BY-NC-SA-3.0",
        "CC-BY-NC-4.0",
        "CC-BY-ND-4.0",
        "CC-BY-NC-ND",
        "unknown",
        "",
        "All rights reserved",
    ] {
        assert!(!license_ships(blocked), "{blocked} must not ship");
    }
}

#[test]
fn witness_ships_flag_is_derived_from_license_on_write() {
    let mut conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let pd = corpus::replace_witness(
        &mut conn,
        &spec("pd", "Public Domain", "Grek"),
        &[verse("John", 3, 16, "a b")],
    )
    .unwrap();
    let nc = corpus::replace_witness(
        &mut conn,
        &spec("nc", "CC-BY-NC-SA-3.0", "Grek"),
        &[verse("John", 3, 16, "c d")],
    )
    .unwrap();
    assert!(pd.ships);
    assert!(!nc.ships);
}

#[test]
fn replace_witness_writes_texts_tokens_and_units() {
    let mut conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let rows = vec![
        verse("John", 3, 16, "οὕτως γὰρ ἠγάπησεν"),
        verse("John", 3, 17, "οὐ γὰρ ἀπέστειλεν"),
    ];
    let counts = corpus::replace_witness(&mut conn, &spec("w", "CC0", "Grek"), &rows).unwrap();
    assert_eq!(counts.verses, 2);
    assert_eq!(counts.tokens, 6);
    assert_eq!(counts.chapters, 1);
    assert_eq!(counts.books, 1);

    let (native, text): (String, String) = conn
        .query_row(
            "SELECT t.native_ref, t.text FROM texts t JOIN units u ON u.id=t.unit_id
             WHERE t.witness_id='w' AND u.work='John' AND u.chapter=3 AND u.verse=16",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(native, "John 3:16");
    assert_eq!(text, "οὕτως γὰρ ἠγάπησεν");

    let strongs: String = conn
        .query_row(
            "SELECT tk.strongs FROM tokens tk JOIN units u ON u.id=tk.unit_id
             WHERE tk.witness_id='w' AND u.verse=16 AND tk.idx=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(strongs, "G1");
}

#[test]
fn replace_witness_is_idempotent_for_the_same_witness() {
    let mut conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let rows = vec![verse("John", 3, 16, "a b c")];
    corpus::replace_witness(&mut conn, &spec("w", "CC0", "Grek"), &rows).unwrap();
    let again = corpus::replace_witness(&mut conn, &spec("w", "CC0", "Grek"), &rows).unwrap();
    assert_eq!(again.verses, 1);
    assert_eq!(again.tokens, 3);
    assert_eq!(corpus::witness_counts(&conn, "w").unwrap().tokens, 3);
}

#[test]
fn rtl_scripts_are_flagged_on_texts() {
    let mut conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    corpus::replace_witness(
        &mut conn,
        &spec("heb", "CC0", "Hebr"),
        &[verse("Genesis", 1, 1, "x")],
    )
    .unwrap();
    let rtl: i64 = conn
        .query_row("SELECT rtl FROM texts WHERE witness_id='heb'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(rtl, 1);
}

#[test]
fn unknown_work_is_rejected() {
    let mut conn = Connection::open_in_memory().unwrap();
    corpus::create_tables(&conn).unwrap();
    let err = corpus::replace_witness(
        &mut conn,
        &spec("w", "CC0", "Grek"),
        &[verse("NotABook", 1, 1, "x")],
    );
    assert!(err.is_err());
}

#[test]
fn export_pack_includes_only_shipping_witnesses() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.db");
    let out = dir.path().join("pack.db");
    {
        let mut conn = corpus::open_v2(&src).unwrap();
        corpus::replace_witness(
            &mut conn,
            &spec("open", "CC0", "Grek"),
            &[verse("John", 3, 16, "a b")],
        )
        .unwrap();
        corpus::replace_witness(
            &mut conn,
            &spec("closed", "CC-BY-NC-SA-3.0", "Grek"),
            &[verse("John", 3, 16, "c d e")],
        )
        .unwrap();
    }
    let exported = corpus::export_shipping(&src, &out).unwrap();
    assert_eq!(exported, vec!["open".to_string()]);

    let conn = Connection::open(&out).unwrap();
    let witnesses: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM witnesses WHERE id='closed'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(witnesses, 0);
    let leaked: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM texts WHERE witness_id='closed')
              + (SELECT COUNT(*) FROM tokens WHERE witness_id='closed')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaked, 0, "non-shipping witness leaked into the pack");
    let open_tokens: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM tokens WHERE witness_id='open'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(open_tokens, 2);
}
