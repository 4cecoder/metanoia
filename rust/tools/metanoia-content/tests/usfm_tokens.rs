#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::usfm::{parse_usfm, parse_usfm_tokens};

#[test]
fn plain_text_matches_parse_usfm_for_every_verse() {
    let raw = std::fs::read_to_string(common::fixture("v2/web/73-JHNeng-web.usfm")).unwrap();
    let plain = parse_usfm(&raw);
    let tok = parse_usfm_tokens(&raw);
    assert_eq!(plain.len(), tok.len());
    for (p, t) in plain.iter().zip(tok.iter()) {
        assert_eq!(p.chapter, t.chapter);
        assert_eq!(p.verses.len(), t.verses.len());
        for (pv, tv) in p.verses.iter().zip(t.verses.iter()) {
            assert_eq!(pv.verse, tv.verse);
            assert_eq!(pv.text, tv.text, "John {} verse {}", p.chapter, pv.verse);
        }
    }
}

#[test]
fn w_attributes_become_token_strongs() {
    let raw = std::fs::read_to_string(common::fixture("v2/web/73-JHNeng-web.usfm")).unwrap();
    let chapters = parse_usfm_tokens(&raw);
    let v1 = &chapters[0].verses[0];
    assert_eq!(v1.verse, 1);
    assert_eq!(v1.tokens[0].surface, "Now");
    assert_eq!(v1.tokens[0].strongs.as_deref(), Some("G1161"));
    let nic = v1
        .tokens
        .iter()
        .find(|t| t.surface == "Nicodemus")
        .expect("Nicodemus token");
    assert_eq!(nic.strongs.as_deref(), Some("G3530"));
}

#[test]
fn unannotated_words_have_no_strongs_and_punctuation_is_trimmed() {
    let raw = std::fs::read_to_string(common::fixture("v2/web/73-JHNeng-web.usfm")).unwrap();
    let chapters = parse_usfm_tokens(&raw);
    let v16 = chapters[0].verses.iter().find(|v| v.verse == 16).unwrap();
    let plain: Vec<&str> = v16.tokens.iter().map(|t| t.surface.as_str()).collect();
    assert!(plain.contains(&"born"), "{plain:?}");
    let born = v16.tokens.iter().find(|t| t.surface == "born").unwrap();
    assert!(born.strongs.is_none());
    assert!(v16.tokens.iter().all(|t| !t.surface.ends_with('.')));
    assert!(!v16.tokens.iter().any(|t| t.surface.is_empty()));
}

#[test]
fn tokens_cover_every_word_of_the_plain_text() {
    let raw = std::fs::read_to_string(common::fixture("v2/web/73-JHNeng-web.usfm")).unwrap();
    for ch in parse_usfm_tokens(&raw) {
        for v in ch.verses {
            let words = v.text.split_whitespace().count();
            assert_eq!(
                v.tokens.len(),
                words,
                "chapter {} verse {}",
                ch.chapter,
                v.verse
            );
        }
    }
}
