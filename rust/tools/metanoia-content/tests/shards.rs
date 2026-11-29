#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Volatility shards, layer packs and the ShardSet runtime helper. The corpus is built
//! in-test from the v2 fixtures (WEB and Brenton USFM, RP 2018 CSV for John).

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use metanoia_assets::Pack;
use metanoia_content::corpus::{self, replace_witness, Token, VerseRecord, WitnessSpec};
use metanoia_content::index::{build_index, fold_greek};
use metanoia_content::layer_pack::{
    build_packs, layer_of_canons, pack_file_name, read_shards_manifest, Layer, PackOptions,
};
use metanoia_content::lexicon::{import_strongs_greek, license_text};
use metanoia_content::rp::import_rp;
use metanoia_content::shard::{
    build_shards, write_witness_shard, ShardSet, INDEX_FILE, SHARD_SCHEMA_VERSION,
};
use metanoia_content::witness_usfm::{import_usfm_dir, UsfmSource};
use metanoia_content::ContentError;
use rusqlite::{params, Connection, OpenFlags};

/// Copies one witness (spec, units, texts, tokens) from a v2 DB into `dst`.
fn copy_witness(dst: &mut Connection, src_db: &Path, witness: &str) {
    let src = corpus::open_readonly(src_db).unwrap();
    let spec = src
        .query_row(
            "SELECT id, name, language, script, edition, source_url, license, attribution
             FROM witnesses WHERE id = ?1",
            params![witness],
            |r| {
                Ok(WitnessSpec {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    language: r.get(2)?,
                    script: r.get(3)?,
                    edition: r.get(4)?,
                    source_url: r.get(5)?,
                    license: r.get(6)?,
                    attribution: r.get(7)?,
                })
            },
        )
        .unwrap();
    let mut keys: BTreeMap<i64, (String, u32, u32)> = BTreeMap::new();
    let mut stmt = src
        .prepare("SELECT id, work, chapter, verse FROM units")
        .unwrap();
    for row in stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                (
                    r.get::<_, String>(1)?,
                    r.get::<_, u32>(2)?,
                    r.get::<_, u32>(3)?,
                ),
            ))
        })
        .unwrap()
    {
        let (id, key) = row.unwrap();
        keys.insert(id, key);
    }
    let mut tokens: BTreeMap<i64, Vec<Token>> = BTreeMap::new();
    let mut stmt = src
        .prepare(
            "SELECT unit_id, surface, lemma, morph, strongs, gloss FROM tokens
             WHERE witness_id = ?1 ORDER BY unit_id, idx",
        )
        .unwrap();
    for row in stmt
        .query_map(params![witness], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                Token {
                    surface: r.get(1)?,
                    lemma: r.get(2)?,
                    morph: r.get(3)?,
                    strongs: r.get(4)?,
                    gloss: r.get(5)?,
                },
            ))
        })
        .unwrap()
    {
        let (unit, tok) = row.unwrap();
        tokens.entry(unit).or_default().push(tok);
    }
    let mut stmt = src
        .prepare(
            "SELECT unit_id, native_ref, text FROM texts WHERE witness_id = ?1 ORDER BY unit_id",
        )
        .unwrap();
    let rows: Vec<VerseRecord> = stmt
        .query_map(params![witness], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .unwrap()
        .map(|row| {
            let (unit, native_ref, text) = row.unwrap();
            let (work, chapter, verse) = keys[&unit].clone();
            VerseRecord {
                work,
                chapter,
                verse,
                native_ref,
                text,
                tokens: tokens.remove(&unit).unwrap_or_default(),
            }
        })
        .collect();
    replace_witness(dst, &spec, &rows).unwrap();
}

/// Corpus with eng-web, eng-lxxe, grc-rp2018 (shipping) and eng-restricted (CC BY-NC-ND).
fn fixture_corpus(dir: &Path) -> PathBuf {
    let web = dir.join("web.db");
    import_usfm_dir(&common::fixture("v2/web"), &web, UsfmSource::Web).unwrap();
    let brenton = dir.join("brenton.db");
    import_usfm_dir(
        &common::fixture("v2/brenton"),
        &brenton,
        UsfmSource::Brenton,
    )
    .unwrap();
    let rp = dir.join("rp.db");
    import_rp(&common::fixture("v2/rp"), &rp).unwrap();

    let corpus_path = dir.join("corpus.db");
    let mut conn = corpus::open_v2(&corpus_path).unwrap();
    copy_witness(&mut conn, &web, "eng-web");
    copy_witness(&mut conn, &brenton, "eng-lxxe");
    copy_witness(&mut conn, &rp, "grc-rp2018");
    replace_witness(
        &mut conn,
        &WitnessSpec {
            id: "eng-restricted".to_string(),
            name: "Restricted test witness".to_string(),
            language: "eng".to_string(),
            script: "Latn".to_string(),
            edition: "test".to_string(),
            source_url: "https://example.invalid/restricted".to_string(),
            license: "CC BY-NC-ND 4.0".to_string(),
            attribution: "test".to_string(),
        },
        &[VerseRecord {
            work: "John".to_string(),
            chapter: 3,
            verse: 16,
            native_ref: "John 3:16".to_string(),
            text: "For God so loved the world".to_string(),
            tokens: Vec::new(),
        }],
    )
    .unwrap();
    corpus_path
}

const STRONGS_JS: &str = "/**\n * Strong's test fixture. CC-BY-SA.\n */\n\
var strongsGreekDictionary = {\"G1\":{\"lemma\":\"α\",\"translit\":\"alpha\",\"strongs_def\":\" first letter\",\"kjv_def\":\"Alpha\",\"derivation\":\"of Hebrew origin\"},\
\"G2\":{\"lemma\":\"β\",\"translit\":\"bēta\",\"strongs_def\":\" second\",\"kjv_def\":\"Beta\"}};\n\
module.exports = strongsGreekDictionary;\n";

fn build_fixture_shards(root: &Path) -> (PathBuf, PathBuf) {
    let corpus = fixture_corpus(root);
    let shards = root.join("shards");
    build_shards(&corpus, &shards).unwrap();
    let js = root.join("strongs.js");
    std::fs::write(&js, STRONGS_JS).unwrap();
    import_strongs_greek(&js, &shards).unwrap();
    (corpus, shards)
}

fn user_version(conn: &Connection, schema: &str) -> i64 {
    conn.query_row(&format!("PRAGMA {schema}.user_version"), [], |r| r.get(0))
        .unwrap()
}

fn table_names(conn: &Connection, schema: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT name FROM {schema}.sqlite_master WHERE type = 'table' ORDER BY name"
        ))
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

#[test]
fn license_gate_refuses_non_shipping_witness_and_unknown_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let corpus = fixture_corpus(tmp.path());
    let err = write_witness_shard(&corpus, "eng-restricted", tmp.path()).unwrap_err();
    assert!(matches!(err, ContentError::LicenseRefused(ref id) if id == "eng-restricted"));
    assert!(!tmp.path().join("witness-eng-restricted.db").exists());
    let err = write_witness_shard(&corpus, "no-such", tmp.path()).unwrap_err();
    assert!(matches!(err, ContentError::UnknownWitness(_)));
}

#[test]
fn build_shards_writes_each_concern_and_reports_refused_witness() {
    let tmp = tempfile::tempdir().unwrap();
    let corpus = fixture_corpus(tmp.path());
    let out = tmp.path().join("out");
    let report = build_shards(&corpus, &out).unwrap();
    assert_eq!(report.refused, vec!["eng-restricted".to_string()]);
    let names: Vec<&str> = report.files.iter().map(|f| f.name.as_str()).collect();
    for expected in [
        "core.db",
        "analysis.db",
        INDEX_FILE,
        "witness-eng-web.db",
        "witness-eng-lxxe.db",
        "witness-grc-rp2018.db",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }
    assert!(!names.iter().any(|n| n.contains("restricted")));
}

#[test]
fn witness_shard_holds_only_texts_and_tokens_at_schema_version() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = Connection::open_with_flags(
        shards.join("witness-grc-rp2018.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(user_version(&conn, "main"), i64::from(SHARD_SCHEMA_VERSION));
    let tables = table_names(&conn, "main");
    assert!(tables.contains(&"texts".to_string()));
    assert!(tables.contains(&"tokens".to_string()));
    for not_here in ["witnesses", "units", "works", "versification"] {
        assert!(!tables.iter().any(|t| t == not_here), "{not_here} leaked");
    }
    let (work, chapter, verse, text): (String, u32, u32, String) = conn
        .query_row(
            "SELECT work, chapter, verse, text FROM texts WHERE work = 'John' AND chapter = 3 AND verse = 16",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!((work.as_str(), chapter, verse), ("John", 3, 16));
    assert!(!text.is_empty());
    let tokens: i64 = conn
        .query_row("SELECT COUNT(*) FROM tokens", [], |r| r.get(0))
        .unwrap();
    assert!(tokens > 0, "tokens {tokens}");
}

#[test]
fn core_has_provenance_registry_and_versification_without_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn =
        Connection::open_with_flags(shards.join("core.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(user_version(&conn, "main"), i64::from(SHARD_SCHEMA_VERSION));
    let tables = table_names(&conn, "main");
    for expected in [
        "works",
        "units",
        "versification",
        "witnesses",
        "authors",
        "lineage",
    ] {
        assert!(tables.iter().any(|t| t == expected), "missing {expected}");
    }
    assert!(!tables.iter().any(|t| t == "texts" || t == "tokens"));
    let registry: i64 = conn
        .query_row("SELECT COUNT(*) FROM witnesses", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        registry, 4,
        "registry keeps the refused witness as metadata"
    );
    let native: String = conn
        .query_row(
            "SELECT v.native_ref FROM versification v JOIN units u ON u.id = v.unit_id
             WHERE v.witness_id = 'eng-web' AND u.work = 'Psalms' AND u.chapter = 22 AND u.verse = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(native, "Psalms 23:1");
}

#[test]
fn shard_set_joins_john_3_16_across_two_witnesses_in_one_statement() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = ShardSet::open_with(&shards, &["grc-rp2018", "eng-web"]).unwrap();
    let (grc, eng): (String, String) = conn
        .query_row(
            "SELECT g.text, w.text
             FROM w_grc_rp2018.texts g
             JOIN w_eng_web.texts w
               ON w.work = g.work AND w.chapter = g.chapter AND w.verse = g.verse AND w.sub = g.sub
             WHERE g.work = 'John' AND g.chapter = 3 AND g.verse = 16",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(!grc.is_empty());
    assert!(eng.starts_with("For God so loved the world"), "{eng}");
}

#[test]
fn lxx_psalm_22_1_resolves_to_web_psalm_23_1() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = ShardSet::open_with(&shards, &["eng-lxxe", "eng-web"]).unwrap();
    // Start from the LXX reference, map to the canonical key through core, then read WEB.
    let (text, native): (String, String) = conn
        .query_row(
            "SELECT w.text, v.native_ref
             FROM main.versification lxx
             JOIN main.units u ON u.id = lxx.unit_id
             JOIN w_eng_web.texts w ON w.work = u.work AND w.chapter = u.chapter
                                   AND w.verse = u.verse AND w.sub = u.sub
             JOIN main.versification v ON v.unit_id = w.unit_id AND v.witness_id = 'eng-web'
             WHERE lxx.witness_id = 'eng-lxxe' AND lxx.native_ref = 'Psalms 22:1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(text.contains("Yahweh is my shepherd"), "{text}");
    assert_eq!(native, "Psalms 23:1");
}

#[test]
fn open_with_attaches_only_the_requested_witness() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = ShardSet::open_with(&shards, &["eng-web"]).unwrap();
    let mut stmt = conn.prepare("PRAGMA database_list").unwrap();
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(names.contains(&"w_eng_web".to_string()), "{names:?}");
    assert!(!names.contains(&"w_grc_rp2018".to_string()), "{names:?}");
    // Core is read-only: writes are refused.
    assert!(conn.execute("DELETE FROM works", []).is_err());
}

#[test]
fn shard_set_rejects_a_shard_with_another_schema_version() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let path = shards.join("witness-eng-web.db");
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 1)
        .unwrap();
    let err = ShardSet::open_with(&shards, &["eng-web"]).unwrap_err();
    assert!(matches!(err, ContentError::InvalidShard { .. }), "{err}");
}

#[test]
fn analysis_shard_is_an_empty_placeholder_at_schema_version() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn =
        Connection::open_with_flags(shards.join("analysis.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(user_version(&conn, "main"), i64::from(SHARD_SCHEMA_VERSION));
    for table in ["citations_of_scripture", "variants", "timeline"] {
        let n: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

#[test]
fn fts_matches_greek_folded_without_accents_or_final_sigma() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = ShardSet::open_with(&shards, &[]).unwrap();
    metanoia_content::shard::attach_index(&conn, &shards).unwrap();
    // John 3:16 contains κόσμον (accented). The query is folded with the same function
    // as the index, so accents and final sigma do not matter.
    let hits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM idx.fts_grc_rp2018 WHERE fts_grc_rp2018 MATCH ?1",
            params![format!("\"{}\"", fold_greek("κόσμον"))],
            |r| r.get(0),
        )
        .unwrap();
    assert!(hits >= 1, "no hits for folded kosmon");
}

#[test]
fn token_indexes_join_lemma_and_strongs_per_witness() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let conn = ShardSet::open_with(&shards, &[]).unwrap();
    metanoia_content::shard::attach_index(&conn, &shards).unwrap();
    let (strongs, n): (String, i64) = conn
        .query_row(
            "SELECT strongs, COUNT(*) FROM idx.token_strongs WHERE witness_id = 'grc-rp2018'
             GROUP BY strongs ORDER BY COUNT(*) DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(strongs.starts_with('G') && n >= 1, "{strongs} {n}");
}

#[test]
fn reindex_rebuilds_the_same_index_after_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let index = shards.join(INDEX_FILE);
    let first = build_index(&shards, &index).unwrap();
    std::fs::remove_file(&index).unwrap();
    let second = build_index(&shards, &index).unwrap();
    assert_eq!(first, second);
    assert!(index.is_file());
}

#[test]
fn lexicon_import_is_cc_by_sa_with_attribution_and_license_text() {
    let tmp = tempfile::tempdir().unwrap();
    let js = tmp.path().join("strongs.js");
    std::fs::write(&js, STRONGS_JS).unwrap();
    let report = import_strongs_greek(&js, tmp.path()).unwrap();
    assert_eq!(report.entries, 2);
    assert_eq!(
        report.path.file_name().unwrap().to_string_lossy(),
        "lexicon-strongs-greek.db"
    );
    let conn = Connection::open(&report.path).unwrap();
    assert_eq!(user_version(&conn, "main"), i64::from(SHARD_SCHEMA_VERSION));
    let (lemma, def): (String, String) = conn
        .query_row(
            "SELECT lemma, strongs_def FROM entries WHERE strongs = 'G1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(lemma, "α");
    assert!(def.contains("first letter"));
    let text = license_text(&conn).unwrap();
    assert!(text.contains("CC-BY-SA"));
    assert!(text.contains("ShareAlike"));
    assert!(text.contains("Open Scriptures"));
}

#[test]
fn packs_group_by_layer_and_round_trip_through_extracted_shards() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let out = tmp.path().join("packs");
    let outputs = build_packs(&PackOptions {
        shards: shards.clone(),
        out: out.clone(),
        version: 1,
        obb_package: None,
        min_core: "0.1.0".to_string(),
    })
    .unwrap();
    let ids: Vec<&str> = outputs.iter().map(|p| p.pack_id.as_str()).collect();
    assert_eq!(ids, vec!["content-orthodox", "content-analysis", "lexicon"]);
    let orthodox = outputs
        .iter()
        .find(|p| p.pack_id == "content-orthodox")
        .unwrap();
    assert_eq!(
        orthodox.path.file_name().unwrap(),
        "content-orthodox-1.pack"
    );
    let manifest = read_shards_manifest(&orthodox.path).unwrap();
    assert_eq!(manifest, orthodox.manifest);
    let kinds: Vec<&str> = manifest.shards.iter().map(|s| s.kind.as_str()).collect();
    assert!(kinds.contains(&"core") && kinds.contains(&"index") && kinds.contains(&"witness"));
    assert!(manifest
        .shards
        .iter()
        .all(|s| s.schema_version == SHARD_SCHEMA_VERSION));
    assert!(manifest
        .licenses
        .iter()
        .any(|l| l.id == "eng-web" && l.license == "Public Domain"));
    assert!(!manifest
        .shards
        .iter()
        .any(|s| s.file.contains("restricted")));

    // Round trip: extract core and WEB from the pack, check sha256, open via ShardSet.
    let pack = Pack::open(&orthodox.path).unwrap();
    pack.verify("0.1.0").unwrap();
    let extract = tmp.path().join("extract");
    std::fs::create_dir_all(&extract).unwrap();
    for name in ["core.db", "witness-eng-web.db"] {
        pack.extract_to(name, &extract.join(name)).unwrap();
        let entry = manifest.shards.iter().find(|s| s.file == name).unwrap();
        let bytes = std::fs::read(extract.join(name)).unwrap();
        assert_eq!(bytes.len() as u64, entry.bytes);
    }
    let conn = ShardSet::open_with(&extract, &["eng-web"]).unwrap();
    let text: String = conn
        .query_row(
            "SELECT w.text FROM main.versification v
             JOIN main.units u ON u.id = v.unit_id
             JOIN w_eng_web.texts w ON w.unit_id = u.id
             WHERE v.witness_id = 'eng-web' AND v.native_ref = 'Psalms 23:1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(text.contains("Yahweh is my shepherd"));

    let lexicon = outputs.iter().find(|p| p.pack_id == "lexicon").unwrap();
    let lex_files: Vec<&str> = lexicon
        .manifest
        .shards
        .iter()
        .map(|s| s.file.as_str())
        .collect();
    assert!(lex_files.contains(&"lexicon-strongs-greek.db"));
    let pack = Pack::open(&lexicon.path).unwrap();
    let license = String::from_utf8(pack.read("LICENSE.txt").unwrap()).unwrap();
    assert!(license.contains("CC-BY-SA") && license.contains("ShareAlike"));
}

#[test]
fn packs_are_deterministic_across_builds() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, shards) = build_fixture_shards(tmp.path());
    let run = |name: &str| {
        let out = tmp.path().join(name);
        build_packs(&PackOptions {
            shards: shards.clone(),
            out,
            version: 3,
            obb_package: None,
            min_core: "0.1.0".to_string(),
        })
        .unwrap()
    };
    let a = run("a");
    let b = run("b");
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.manifest, y.manifest, "{}", x.pack_id);
    }
}

#[test]
fn obb_pack_names_follow_the_android_patch_convention() {
    assert_eq!(
        pack_file_name("content-orthodox", 7, Some("com.bytecats.metanoia")),
        "patch.7.com.bytecats.metanoia.content-orthodox.obb"
    );
    assert_eq!(pack_file_name("lexicon", 2, None), "lexicon-2.pack");
}

#[test]
fn layers_follow_canon_membership() {
    assert_eq!(
        layer_of_canons("Protestant,Catholic,Orthodox,Ethiopian"),
        Layer::Orthodox
    );
    assert_eq!(layer_of_canons("Orthodox"), Layer::Orthodox);
    assert_eq!(layer_of_canons("Ethiopian"), Layer::Ethiopian);
    assert_eq!(layer_of_canons(""), Layer::SecondTemple);
}

#[test]
fn build_packs_needs_a_core_shard() {
    let tmp = tempfile::tempdir().unwrap();
    let err = build_packs(&PackOptions {
        shards: tmp.path().to_path_buf(),
        out: tmp.path().join("out"),
        version: 1,
        obb_package: None,
        min_core: "0.1.0".to_string(),
    })
    .unwrap_err();
    assert!(matches!(err, ContentError::ShardNotFound(_)), "{err}");
}
