#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use metanoia_content::usfm::{parse_usfm, Chapter};

fn text_of(src: &str) -> Vec<(u32, Vec<(u32, String)>)> {
    parse_usfm(src)
        .into_iter()
        .map(|c| {
            (
                c.chapter,
                c.verses.into_iter().map(|v| (v.verse, v.text)).collect(),
            )
        })
        .collect()
}

#[test]
fn parse_gen_fixture_matches_python_golden() {
    let raw = std::fs::read_to_string(common::fixture("usfm/02-GENeng-web.usfm")).unwrap();
    let got = parse_usfm(&raw);
    let want: Vec<Chapter> = common::golden("usfm_parse_gen.json");
    assert_eq!(got, want);
}

#[test]
fn footnotes_and_xrefs_are_dropped() {
    // Python oracle: parse_usfm -> "A B C"
    let got =
        text_of("\\c 1\n\\v 1 A\\f + \\fr 1:1 \\ft note\\f* B \\x - \\xo 1:1 \\xt Joh\\x* C\n");
    assert_eq!(got, vec![(1, vec![(1, "A B C".to_string())])]);
}

#[test]
fn word_markup_keeps_surface_word_and_splits_verse_letters() {
    let got = text_of(
        "\\c 1\n\\v 1 Hello \\w God|strong=\"H430\"\\w* there\n\\v 1a more\n\\v 1b end\n\\c 2\n\\v 2 Second",
    );
    assert_eq!(
        got,
        vec![
            (1, vec![(1, "Hello God there more end".to_string())]),
            (2, vec![(2, "Second".to_string())]),
        ]
    );
}

#[test]
fn stray_plus_wh_leaves_trailing_asterisk() {
    // Python quirk: only the \+wh marker is removed, so the closing '*' survives.
    let got = text_of("\\c 1\n\\v 1 x\n\\+wh stray\\+wh* text\n\\s heading\n\\p\nlast");
    assert_eq!(
        got,
        vec![(1, vec![(1, "x stray* text heading last".to_string())])]
    );
}

#[test]
fn plus_w_and_character_styles() {
    let got = text_of("\\c 1\n\\v 1 Lord \\+w God|strong=\"H3068\"\\+w*'s \\add added\\add*.");
    assert_eq!(got, vec![(1, vec![(1, "Lord God's added.".to_string())])]);
}

#[test]
fn verses_before_first_chapter_are_dropped() {
    let got = text_of("\\v 1 before chapter\n\\c 1\n\\v 1 ok");
    assert_eq!(got, vec![(1, vec![(1, "ok".to_string())])]);
}

#[test]
fn multiline_footnote_and_empty_verse() {
    let got = text_of(
        "\\c 1\n\\v 1 multi\nline\\f + \\ft gone\nalso gone\\f*tail\n\\v 2\\ca\n\\v 3 x \\nd Lord\\nd* \\sc y\\sc*",
    );
    assert_eq!(
        got,
        vec![(
            1,
            vec![
                (1, "multi linetail".to_string()),
                (2, String::new()),
                (3, "x Lord y".to_string()),
            ]
        )]
    );
}

#[test]
fn unknown_markers_removed_but_nd_plus_survives() {
    // Python oracle: "\+nd" is not a stripped marker.
    let got =
        text_of("\\c 1\n\\v 1 Stray \\bd bold\\bd* and \\+nd x\\+nd*\n\\c 2\n\\c 3\n\\v 1 text 3");
    assert_eq!(
        got,
        vec![
            (1, vec![(1, "Stray bold and \\+nd x\\+nd*".to_string())]),
            (3, vec![(1, "text 3".to_string())]),
        ]
    );
}
