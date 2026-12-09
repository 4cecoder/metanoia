#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Shard read path over the tiny fixture corpus (no production shards needed).

use metanoia_db::corpus::fixture::{write_fixture, LXXE, RP, WEB};
use metanoia_db::corpus::{
    CanonFilter, CanonicalKey, Corpus, CorpusError, Section, ShardSet, SHARD_SCHEMA_VERSION,
};
use tempfile::TempDir;

fn corpus() -> (TempDir, Corpus) {
    let dir = TempDir::new().unwrap();
    write_fixture(dir.path()).unwrap();
    let c = Corpus::open(dir.path()).unwrap();
    (dir, c)
}

#[test]
fn witnesses_list_registry_with_license_and_layer() {
    let (_d, c) = corpus();
    let ws = c.witnesses().unwrap();
    let ids: Vec<_> = ws.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, vec![LXXE, WEB, RP]);
    let rp = ws.iter().find(|w| w.id == RP).unwrap();
    assert_eq!((rp.language.as_str(), rp.script.as_str()), ("grc", "Grek"));
    assert_eq!(rp.license, "CC0");
    assert!(!rp.attribution.is_empty());
    assert_eq!(rp.layer, "orthodox");
    assert!(ws.iter().all(|w| w.id != "nkjv" && w.id != "hbo-wlc"));
}

#[test]
fn books_are_orthodox_lxx_order_with_sections_and_canon_filter() {
    let (_d, c) = corpus();
    let books = c.books(CanonFilter::Orthodox, &[]).unwrap();
    let names: Vec<_> = books.iter().map(|b| b.work.as_str()).collect();
    assert_eq!(names, vec!["Genesis", "Psalms", "Tobit", "John", "Acts"]);
    assert_eq!(books[2].section, Section::Anagignoskomena);
    assert_eq!(books[3].chapters, 21);
    assert_eq!(books[1].chapters, 22);
    // Enoch has no text, so it never shows; Tobit is not Protestant.
    let prot = c.books(CanonFilter::Protestant, &[]).unwrap();
    assert!(prot.iter().all(|b| b.work != "Tobit"));
    // Restricting to the Greek witness leaves only John.
    let rp = c.books(CanonFilter::Orthodox, &[RP]).unwrap();
    assert_eq!(rp.len(), 1);
    assert_eq!(rp[0].work, "John");
}

#[test]
fn chapter_is_by_canonical_key_and_witness() {
    let (_d, c) = corpus();
    let lxx = c.chapter(LXXE, "Psalms", 22).unwrap();
    assert_eq!(lxx.len(), 6);
    assert!(lxx[0].text.contains("tends me as a shepherd"));
    let web = c.chapter(WEB, "Psalms", 22).unwrap();
    assert!(web[0].text.contains("Yahweh is my shepherd"));
    assert!(c.chapter(LXXE, "John", 3).unwrap().is_empty());
    assert!(matches!(
        c.chapter("nkjv", "John", 3),
        Err(CorpusError::UnknownWitness(_))
    ));
}

#[test]
fn parallel_aligns_by_canonical_key() {
    let (_d, c) = corpus();
    let rows = c.parallel(&[LXXE, WEB], "Psalms", 22).unwrap();
    assert_eq!(rows.len(), 6);
    assert!(rows[0].texts[0].as_ref().unwrap().contains("Lord tends"));
    assert!(rows[0].texts[1].as_ref().unwrap().contains("Yahweh"));
    // Greek has John only: its column is empty for Psalms but present for John 3:16.
    let john = c.parallel(&[WEB, RP], "John", 3).unwrap();
    let v16 = john.iter().find(|r| r.verse == 16).unwrap();
    assert!(v16.texts[0].is_some() && v16.texts[1].is_some());
    let v2 = john.iter().find(|r| r.verse == 2).unwrap();
    assert!(v2.texts[1].is_none());
}

#[test]
fn tokens_carry_morph_strongs_and_gloss() {
    let (_d, c) = corpus();
    let t = c.tokens(RP, "John", 3, 16).unwrap();
    assert_eq!(t.len(), 5);
    assert_eq!(t[2].surface, "ἠγάπησεν");
    assert_eq!(t[2].lemma.as_deref(), Some("ἀγαπάω"));
    assert_eq!(t[2].morph.as_deref(), Some("V-AAI-3S"));
    assert_eq!(t[2].strongs.as_deref(), Some("G25"));
    assert_eq!(t[2].gloss.as_deref(), Some("loved"));
    assert!(c.tokens(RP, "Genesis", 1, 1).unwrap().is_empty());
}

#[test]
fn lexicon_returns_entry_with_cc_by_sa_source() {
    let (_d, c) = corpus();
    let e = c.lexicon("G26").unwrap().unwrap();
    assert_eq!(e.lemma, "ἀγάπη");
    assert!(e.definition.starts_with("love"));
    assert_eq!(e.source.license, "CC-BY-SA");
    assert!(e.source.attribution.contains("Open Scriptures"));
    assert_eq!(c.lexicon("26").unwrap().unwrap().strongs, "G26");
    assert!(c.lexicon("G99999").unwrap().is_none());
    assert_eq!(c.lexicon_source().unwrap().unwrap().id, "strongs-greek");
}

#[test]
fn search_english_greek_and_reference() {
    let (_d, c) = corpus();
    let hits = c.search("living water", &[WEB], 50).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].work.as_str(), hits[0].chapter, hits[0].verse),
        ("John", 4, 10)
    );

    // Greek folding: unaccented, lowercase query finds the polytonic text.
    let greek = c.search("αρχη λογοσ", &[RP], 50).unwrap();
    assert_eq!(greek.len(), 1);
    assert_eq!(greek[0].verse, 1);
    let accented = c.search("Λόγος", &[RP], 50).unwrap();
    assert_eq!(accented.len(), 1);

    // Prefix terms, and a reference resolves before text search.
    assert!(!c.search("shepher", &[LXXE], 50).unwrap().is_empty());
    let r = c.search("John 3:16", &[WEB], 50).unwrap();
    assert_eq!(r.len(), 1);
    assert!(r[0].text.contains("For God so loved"));
    assert!(c.search("a", &[WEB], 50).unwrap().is_empty());
    assert_eq!(c.search("God", &[WEB, LXXE], 2).unwrap().len(), 2);
}

#[test]
fn native_reference_and_canonical_key_round_trip() {
    let (_d, c) = corpus();
    // WEB Psalm 23 is LXX Psalm 22.
    let key = c.to_canonical(WEB, "Psalms 23:1").unwrap().unwrap();
    assert_eq!(
        key,
        CanonicalKey {
            work: "Psalms".into(),
            chapter: 22,
            verse: 1
        }
    );
    assert_eq!(
        c.to_native(WEB, &key).unwrap().as_deref(),
        Some("Psalms 23:1")
    );
    assert_eq!(
        c.to_native(LXXE, &key).unwrap().as_deref(),
        Some("Psalms 22:1")
    );
    assert!(c.to_canonical(WEB, "Psalms 99:1").unwrap().is_none());

    let mapped = c.english_to_canonical("Psalms", 23, 4).unwrap();
    assert_eq!((mapped.chapter, mapped.verse), (22, 4));
    // Unmapped positions are identities.
    let same = c.english_to_canonical("John", 3, 16).unwrap();
    assert_eq!(
        (same.work.as_str(), same.chapter, same.verse),
        ("John", 3, 16)
    );
}

#[test]
fn shardset_checks_schema_version_and_missing_core() {
    let dir = TempDir::new().unwrap();
    assert!(matches!(
        ShardSet::open(dir.path()),
        Err(CorpusError::ShardNotFound(_))
    ));
    write_fixture(dir.path()).unwrap();
    let conn = ShardSet::open_with(dir.path(), &[WEB]).unwrap();
    let v: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, i64::from(SHARD_SCHEMA_VERSION));
    // A shard stamped with another version is refused.
    let path = dir.path().join("witness-eng-web.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    assert!(matches!(
        Corpus::open(dir.path()),
        Err(CorpusError::InvalidShard { .. })
    ));
}

#[test]
fn greek_bible_composite_resolves_per_book_with_documented_fallback() {
    use metanoia_db::corpus::{ENGLISH_BIBLE, GREEK_BIBLE};
    let (_d, c) = corpus();
    // No grc-swete shard yet: the OT falls back to Brenton, the NT is the RP Greek text.
    assert_eq!(c.resolve_witness(GREEK_BIBLE, "Genesis"), LXXE);
    assert_eq!(c.resolve_witness(GREEK_BIBLE, "John"), RP);
    assert_eq!(c.resolve_witness(ENGLISH_BIBLE, "Psalms"), LXXE);
    assert_eq!(c.resolve_witness(ENGLISH_BIBLE, "John"), WEB);
    assert_eq!(c.resolve_witness(WEB, "Genesis"), WEB);
    // One continuous book list: OT, Anagignoskomena, then the NT.
    let names: Vec<_> = c
        .books_for(CanonFilter::Orthodox, GREEK_BIBLE)
        .unwrap()
        .into_iter()
        .map(|b| b.work)
        .collect();
    assert_eq!(names, vec!["Genesis", "Psalms", "Tobit", "John", "Acts"]);
}

#[test]
fn search_supports_cross_language_regex_and_fuzzy_regression() {
    let (_d, c) = corpus();

    // 1. Regex without Greek accents matches polytonic Greek text.
    let rx_grk = c.search("/λογ.*θεο/", &[RP], 20).unwrap();
    assert!(!rx_grk.is_empty(), "expected /λογ.*θεο/ to match RP Greek");

    // 2. Regex on English witness.
    let rx_en = c.search("/\\bworld\\b/i", &[WEB], 20).unwrap();
    assert!(!rx_en.is_empty(), "expected /\\bworld\\b/i to match WEB");

    // 3. Invalid regex returns empty without crashing or erroring.
    let rx_bad = c.search("/[unclosed/", &[WEB, RP], 20).unwrap();
    assert!(rx_bad.is_empty());

    // 4. Explicit fuzzy search with Latin transliteration finds Greek λόγος.
    let fz_grk = c.search("~logos", &[RP], 20).unwrap();
    assert!(!fz_grk.is_empty(), "expected ~logos to match Greek λόγος");

    // 5. Explicit fuzzy search tolerates English typos (e.g. "beggining" -> "beginning").
    let fz_en = c.search("~beggining", &[WEB], 20).unwrap();
    assert!(
        !fz_en.is_empty(),
        "expected ~beggining to fuzzy-match beginning"
    );

    // 6. Automatic fuzzy fallback when exact FTS has 0 hits.
    let auto_fz = c.search("beggining", &[WEB], 20).unwrap();
    assert!(
        !auto_fz.is_empty(),
        "expected auto-fuzzy fallback for beggining"
    );

    // 7. Shorthand Bible references (space-separated, dot-separated, ranges, abbreviations).
    for shorthand in ["jn 3 16", "Jn. 3:16", "jn 3.16", "jn 3:16-18", "jhn3:16"] {
        let hits = c.search(shorthand, &[WEB], 10).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.work == "John" && h.chapter == 3 && h.verse == 16),
            "expected shorthand '{shorthand}' to resolve to John 3:16, got {hits:?}"
        );
    }
    let ps = c.search("ps 22 1", &[LXXE], 10).unwrap();
    assert!(!ps.is_empty(), "expected 'ps 22 1' to resolve in LXXE");
}
