#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_content::swete::{
    cer, clean_word, fold_letters, greek_numeral_value, parse_hocr, parse_tsv, post_process,
    usfm_verse_sets, validate_word, LayoutOptions, PostOptions, WordIssue,
};
use std::process::Command;

const TINY: &str = include_str!("fixtures/swete/ps22_p257_tiny.tsv");

fn opts(start: Option<(u32, u32)>) -> PostOptions {
    PostOptions {
        work: "Psalms".into(),
        scan_id: "oldtestamentingr02swetuoft".into(),
        start,
        low_conf: 85.0,
        layout: LayoutOptions::default(),
        verse_counts: Default::default(),
    }
}

#[test]
fn tsv_page_parses_with_dimensions() {
    let page = parse_tsv("p257", TINY).unwrap();
    assert_eq!((page.width, page.height), (2176, 3510));
    assert!(page.words.len() > 100);
    assert!(parse_tsv("bad", "level\tpage_num\n").is_err());
}

#[test]
fn hocr_words_and_lines_parse() {
    let hocr = "<div class='ocr_page' title='bbox 0 0 100 200'>\
        <span class='ocr_line' id='line_1_1' title=\"bbox 0 0 9 9\">\
        <span class='ocrx_word' id='w1' title='bbox 1 2 30 40; x_wconf 91'>λόγος</span>\
        <span class='ocrx_word' id='w2' title='bbox 40 2 60 40; x_wconf 50'>&amp;</span></span></div>";
    let page = parse_hocr("h", hocr).unwrap();
    assert_eq!((page.width, page.height), (100, 200));
    assert_eq!(page.words.len(), 2);
    assert_eq!(page.words[0].text, "λόγος");
    assert!((page.words[0].conf - 91.0).abs() < 0.01);
    assert_eq!(page.words[1].text, "&");
}

#[test]
fn fixture_segments_verses_chapters_and_apparatus() {
    let page = parse_tsv("p257", TINY).unwrap();
    let out = post_process(&[page], &opts(Some((22, 4))));
    let keys: Vec<(u32, u32)> = out.verses.iter().map(|v| (v.chapter, v.verse)).collect();
    assert!(keys.contains(&(22, 4)) && keys.contains(&(22, 5)) && keys.contains(&(22, 6)));
    assert!(keys.contains(&(23, 1)));
    // Psalm number heading opens chapter 23 with the unnumbered title as verse 0.
    let title = out
        .verses
        .iter()
        .find(|v| (v.chapter, v.verse) == (23, 0))
        .unwrap();
    assert!(title.text.starts_with("Ψαλμὸς"));
    let v5 = out
        .verses
        .iter()
        .find(|v| (v.chapter, v.verse) == (22, 5))
        .unwrap();
    assert!(v5.text.contains("ἡτοίμασας"));
    // Margin numerals, sigla and the running head never leak into the text.
    assert!(!v5.text.contains("ΨΑΛΜΟΙ"));
    assert!(!out.verses.iter().any(|v| v.text.contains(" Β ")));
    // The apparatus is kept apart.
    assert!(!out.apparatus.is_empty());
    assert!(out.verses.iter().all(|v| !v.text.contains("πονηρὰ")));
    assert!(out
        .verses
        .iter()
        .all(|v| v.status == "ocr" || v.status == "auto-checked"));
    assert!(out.verses.last().unwrap().partial);
}

#[test]
fn clean_word_fixes_latin_lookalikes_and_sigma() {
    // Latin o/v in a Greek word are Greek omicron/nu.
    let c = clean_word("τov");
    assert_eq!(c.text, "τον");
    assert!(c.fixes.contains(&"latin-lookalike"));
    // Medial final-sigma and final plain sigma are repaired.
    assert_eq!(clean_word("λόγοσ").text, "λόγος");
    assert_eq!(clean_word("ἀνθρωπςν").text, "ἀνθρωπσν");
    // Quote junk is stripped and apostrophes unified to U+2019.
    assert_eq!(clean_word("“μετ\u{1FBD}").text, "μετ\u{2019}");
    // NFC: decomposed alpha + acute becomes precomposed.
    assert_eq!(clean_word("α\u{0301}").text, "\u{03AC}");
}

#[test]
fn validation_flags_illegal_polytonic_sequences() {
    assert!(validate_word("ἐποίησεν").is_empty());
    assert!(validate_word("ᾠδή").is_empty());
    // Two accents on one vowel.
    assert!(validate_word("α\u{0301}\u{0300}").contains(&WordIssue::BadCombining));
    // Accent on a consonant.
    assert!(validate_word("κ\u{0301}α").contains(&WordIssue::MarkOnWrongLetter));
    // Iota subscript on epsilon.
    assert!(validate_word("ε\u{0345}").contains(&WordIssue::MarkOnWrongLetter));
    // Leftover Latin letter and a digit.
    assert!(validate_word("λογοx").contains(&WordIssue::LatinMixed));
    assert!(validate_word("λο7ος").contains(&WordIssue::StrayChar));
    // Final sigma in the middle.
    assert!(validate_word("λόγςο").contains(&WordIssue::SigmaPosition));
}

#[test]
fn numerals_cer_and_usfm_helpers() {
    assert_eq!(greek_numeral_value("ΚΓ\u{2032}"), Some(23));
    assert_eq!(greek_numeral_value("ΚΒ\u{0384}"), Some(22));
    assert_eq!(cer("abc", "abd"), 1.0 / 3.0);
    assert_eq!(cer("", ""), 0.0);
    assert_eq!(fold_letters("Λόγος, ὁ"), "λογοσο");
    let sets = usfm_verse_sets("\\c 1\n\\p\n\\v 1 a b\n\\v 2 c\n\\q1 d\n\\c 2\n\\v 1 e\n");
    assert_eq!(sets[&1].len(), 2);
    assert_eq!(sets[&1][&2].trim(), "c d");
    assert_eq!(sets[&2].len(), 1);
}

#[test]
fn hyphenated_words_join_across_lines() {
    let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t2034\t3372\t-1\t\n\
5\t1\t1\t1\t1\t1\t300\t400\t200\t50\t95\tκαὶ\n\
5\t1\t1\t1\t1\t2\t520\t400\t300\t50\t95\tεἶπεν\n\
5\t1\t1\t1\t1\t3\t900\t400\t300\t50\t95\tΓενη-\n\
5\t1\t1\t1\t2\t1\t300\t475\t300\t50\t95\tθήτω\n\
5\t1\t1\t1\t2\t2\t650\t475\t200\t50\t95\tφῶς\n";
    let page = parse_tsv("t", tsv).unwrap();
    let out = post_process(&[page], &opts(Some((1, 1))));
    let all: String = out
        .verses
        .iter()
        .map(|v| v.text.clone())
        .collect::<Vec<_>>()
        .join(" ");
    let leading = out.leading_fragments.join(" ");
    assert!(
        all.contains("Γενηθήτω") || leading.contains("Γενηθήτω"),
        "{all} / {leading}"
    );
}

#[test]
fn cli_writes_outputs_and_a_non_shipping_corpus_witness() {
    let tmp = tempfile::tempdir().unwrap();
    let tsv = tmp.path().join("p257.tsv");
    std::fs::write(&tsv, TINY).unwrap();
    let out_dir = tmp.path().join("out");
    let db = tmp.path().join("corpus.db");
    let out = Command::new(env!("CARGO_BIN_EXE_metanoia-content"))
        .arg("swete-ocr-post")
        .arg(&tsv)
        .args([
            "--work",
            "Psalms",
            "--scan-id",
            "oldtestamentingr02swetuoft",
            "--start",
            "22:4",
        ])
        .arg("--out-dir")
        .arg(&out_dir)
        .arg("--db")
        .arg(&db)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for f in ["verses.jsonl", "apparatus.jsonl", "lowconf.tsv"] {
        assert!(out_dir.join(f).exists(), "{f}");
    }
    let conn = rusqlite::Connection::open(&db).unwrap();
    let (ships, license, attribution): (i64, String, String) = conn
        .query_row(
            "SELECT ships, license, attribution FROM witnesses WHERE id = 'grc-swete'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(ships, 0);
    assert_eq!(license, "CC0-1.0");
    assert_eq!(
        attribution,
        "Transcribed by Metanoia from Swete (PD scans: archive.org/oldtestamentingr02swetuoft)"
    );
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM swete_proof WHERE status IN ('ocr','auto-checked')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(n >= 4);
}
