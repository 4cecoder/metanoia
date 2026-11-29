#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Segmentation fixes: margin geometry, old-style numerals, strip re-OCR merge, structural prior,
//! lacuna token flags, book mapping. Fixtures are trimmed tesseract output of our own OCR of the PD scan.

use metanoia_content::swete::{
    page_geometry, parse_tsv, post_process, verse_counts_from_usfm, LayoutOptions, PostOptions,
};
use metanoia_content::swete_books::{assign_books, norm_head, read_head, BOOKS};
use metanoia_content::swete_margin::{
    parse_list_tsv, parse_readings_tsv, plan_strips, readings_to_tsv,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const GEN_TSV: &str = include_str!("fixtures/swete/gen_p33_tiny.tsv");
const GEN_MARGIN: &str = include_str!("fixtures/swete/gen_p33_tiny_margin.tsv");

fn opts(start: Option<(u32, u32)>, counts: &[(u32, u32)]) -> PostOptions {
    PostOptions {
        work: "Genesis".into(),
        scan_id: "oldtestamentingr01swetuoft".into(),
        start,
        low_conf: 85.0,
        layout: LayoutOptions::default(),
        verse_counts: counts.iter().copied().collect::<BTreeMap<_, _>>(),
    }
}

/// Build a synthetic tesseract TSV: one page of `lines`, each `(cy, margin_word, text)`; the margin word
/// is placed left of the text column, like a recto verse numeral.
fn synth_page(lines: &[(i32, &str, &str)]) -> String {
    let mut s = String::from("level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n");
    s.push_str("1\t1\t0\t0\t0\t0\t0\t0\t2000\t3000\t-1\t\n");
    for (n, (cy, margin, text)) in lines.iter().enumerate() {
        let ln = n + 1;
        let mut word = 1;
        if !margin.is_empty() {
            let _ = writeln!(
                s,
                "5\t1\t1\t1\t{ln}\t{word}\t180\t{}\t24\t28\t90\t{margin}",
                cy - 14
            );
            word += 1;
        }
        let mut x = 260;
        for w in text.split(' ') {
            let width = 40 + 12 * w.chars().count() as i32;
            let _ = writeln!(
                s,
                "5\t1\t1\t1\t{ln}\t{word}\t{x}\t{}\t{width}\t40\t95\t{w}",
                cy - 20
            );
            x += width + 20;
            word += 1;
        }
    }
    s
}

const LINE: &str = "καὶ εἶπεν ὁ θεὸς Γενηθήτω φῶς καὶ ἐγένετο φῶς ὅτι καλόν";

#[test]
fn geometry_finds_text_column_and_margin_zones() {
    let page = parse_tsv("p", GEN_TSV).unwrap();
    let g = page_geometry(&page);
    assert!(g.detected);
    assert!((200..270).contains(&g.text_left), "{g:?}");
    assert!(g.left_zone_right < g.text_left);
    assert!(g.right_zone_left > g.text_left + 1000);
    assert!((50..110).contains(&g.pitch), "{g:?}");
}

#[test]
fn strips_are_planned_beside_text_lines_outside_the_text_column() {
    let page = parse_tsv("p", GEN_TSV).unwrap();
    let g = page_geometry(&page);
    let strips = plan_strips(&page);
    assert!(strips.len() >= 10);
    for s in strips.iter().filter(|s| !s.right_side) {
        assert!(s.x + s.w <= g.left_zone_right);
    }
    for s in strips.iter().filter(|s| s.right_side) {
        assert!(s.x >= g.right_zone_left);
    }
    assert!(strips.iter().any(|s| s.right_side) && strips.iter().any(|s| !s.right_side));
}

#[test]
fn margin_readings_round_trip_and_list_tsv_groups_by_image() {
    let r = parse_readings_tsv(GEN_MARGIN);
    assert!(r.iter().any(|m| !m.right_side && m.text == "3"));
    assert_eq!(parse_readings_tsv(&readings_to_tsv(&r)), r);
    let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
               5\t1\t1\t1\t1\t1\t0\t0\t9\t9\t90\tΙ\n5\t1\t1\t1\t1\t2\t9\t0\t9\t9\t80\tΟ\n5\t3\t1\t1\t1\t1\t0\t0\t9\t9\t70\t7\n";
    let out = parse_list_tsv(tsv, 3);
    assert_eq!(out[0].0, "Ι Ο");
    assert!((out[0].1 - 85.0).abs() < 0.01);
    assert!(out[1].0.is_empty());
    assert_eq!(out[2].0, "7");
}

#[test]
fn strip_reocr_recovers_numerals_the_full_page_pass_lost() {
    let mut page = parse_tsv("p_grc", GEN_TSV).unwrap();
    let without = post_process(std::slice::from_ref(&page), &opts(Some((1, 1)), &[(1, 31)]));
    page.margin = parse_readings_tsv(GEN_MARGIN);
    let with = post_process(&[page], &opts(Some((1, 1)), &[(1, 31)]));
    let keys: Vec<u32> = with.verses.iter().map(|v| v.verse).collect();
    assert_eq!(&keys[..8], &[1, 2, 3, 4, 5, 6, 7, 8], "{keys:?}");
    let v5 = with.verses.iter().find(|v| v.verse == 5).unwrap();
    assert!(v5.text.starts_with("καὶ ἐκάλεσεν"));
    assert!(with.verses.len() >= without.verses.len());
}

#[test]
#[ignore = "CONTENT.swete-ocr is parked mid-work (docs/ROADMAP.md #5); red since 0f66d99"]
fn old_style_margin_numerals_read_as_digits() {
    // 9 is a plain digit; 10 and 11 are printed as small-capital I plus o / I plus I; the OCR gives `ιο`, `ΙΙ`.
    let tsv = synth_page(&[
        (400, "9", LINE),
        (470, "", LINE),
        (540, "ιο", LINE),
        (610, "", LINE),
        (680, "ΙΙ", LINE),
        (750, "", LINE),
        (820, "τ2", LINE),
        (890, "", LINE),
        (960, "", LINE),
        (1030, "", LINE),
    ]);
    let page = parse_tsv("p", &tsv).unwrap();
    let out = post_process(&[page], &opts(Some((1, 9)), &[(1, 31)]));
    let keys: Vec<u32> = out.verses.iter().map(|v| v.verse).collect();
    assert_eq!(keys, vec![9, 10, 11, 12], "{keys:?}");
}

#[test]
fn prior_places_the_chapter_boundary_and_ignores_stray_ones() {
    // Chapter 1 has 4 verses. A stray `1` read at verse 2 must not open a chapter; the real `1` after verse 4 does.
    let tsv = synth_page(&[
        (400, "1", LINE),
        (470, "2", LINE),
        (540, "1", LINE),
        (610, "3", LINE),
        (680, "4", LINE),
        (750, "1", LINE),
        (820, "2", LINE),
    ]);
    let page = parse_tsv("p", &tsv).unwrap();
    let out = post_process(&[page], &opts(Some((1, 1)), &[(1, 4), (2, 2)]));
    let keys: Vec<(u32, u32)> = out.verses.iter().map(|v| (v.chapter, v.verse)).collect();
    assert_eq!(
        keys,
        vec![(1, 1), (1, 2), (1, 3), (1, 4), (2, 1), (2, 2)],
        "{keys:?}"
    );
}

#[test]
fn lacuna_brackets_become_token_flags() {
    let tsv = synth_page(&[(
        400,
        "1",
        "καὶ ἐποίησεν ὁ θεὸς τὰ [θηρία τῆς γῆς] κατὰ γένος καὶ πᾶσαν",
    )]);
    let page = parse_tsv("p", &tsv).unwrap();
    let out = post_process(&[page], &opts(Some((1, 1)), &[]));
    let v = &out.verses[0];
    assert!(v.flags.iter().any(|f| f == "lacuna"), "{:?}", v.flags);
    let kinds: Vec<(usize, &str)> = v
        .token_flags
        .iter()
        .map(|t| (t.word_index, t.kind.as_str()))
        .collect();
    assert!(kinds.contains(&(5, "lacuna-open")), "{kinds:?}");
    assert!(kinds.contains(&(6, "lacuna-inside")), "{kinds:?}");
    assert!(kinds.contains(&(7, "lacuna-close")), "{kinds:?}");
}

#[test]
fn verse_counts_come_from_structure_only() {
    let usfm = "\\c 1\n\\v 1 text\n\\v 2 text\n\\c 2\n\\v 1 x\n";
    let c = verse_counts_from_usfm(usfm);
    assert_eq!(c.get(&1), Some(&2));
    assert_eq!(c.get(&2), Some(&1));
}

fn head_page(words: &[(i32, i32, &str)]) -> metanoia_content::swete::OcrPage {
    let mut s = String::from("level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n1\t1\t0\t0\t0\t0\t0\t0\t2000\t3000\t-1\t\n");
    for (n, (x, y, w)) in words.iter().enumerate() {
        let _ = writeln!(s, "5\t1\t1\t1\t1\t{}\t{x}\t{y}\t200\t40\t90\t{w}", n + 1);
    }
    parse_tsv("h", &s).unwrap()
}

#[test]
fn running_heads_map_to_canon_books_fuzzily() {
    assert_eq!(norm_head("Γένεσις"), "ΓΕΝΕΣΙΣ");
    let name = |w: &[(i32, i32, &str)]| BOOKS[read_head(&head_page(w)).book.unwrap()].canon;
    assert_eq!(
        name(&[(100, 60, "ΧΧΧΥ"), (400, 60, "24"), (800, 60, "ΤΈΝΕΣΙΣ")]),
        "Genesis"
    );
    assert_eq!(name(&[(100, 60, "ΛΔΛΕΥΕΙΤΙΚΟΝ")]), "Leviticus");
    assert_eq!(name(&[(100, 60, "ΒΑΣΙΛΕΙΩΝ"), (400, 60, "Γ")]), "1Kings");
    assert_eq!(name(&[(100, 60, "ΒΑΣΙΛΕΙΩΝ"), (400, 60, "Β")]), "2Samuel");
    assert_eq!(name(&[(100, 60, "ΣΟΦΙΑ"), (400, 60, "ΣΕΙΡΑΧ")]), "Sirach");
    // Body text without a head matches nothing.
    assert!(read_head(&head_page(&[(100, 800, "ΓΕΝΕΣΙΣ")]))
        .book
        .is_none());
}

#[test]
fn leaves_are_assigned_to_books_and_one_leaf_misreads_are_smoothed() {
    let gen = BOOKS.iter().position(|b| b.canon == "Genesis").unwrap();
    let exo = BOOKS.iter().position(|b| b.canon == "Exodus").unwrap();
    let asma = BOOKS
        .iter()
        .position(|b| b.canon == "SongofSolomon")
        .unwrap();
    let hr = |b: Option<usize>| metanoia_content::swete_books::HeadRead {
        book: b,
        dist: 1,
        from_title: false,
    };
    let reads: Vec<(u32, _)> = vec![
        (33, hr(Some(gen))),
        (34, hr(Some(gen))),
        (35, hr(Some(asma))), // misread
        (36, hr(Some(gen))),
        (37, hr(None)),
        (38, hr(Some(exo))),
        (39, hr(Some(exo))),
        (40, hr(Some(exo))),
    ];
    let spans = assign_books(&reads);
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!((spans[0].book, spans[0].first_leaf), (gen, 33));
    assert_eq!(spans[1].book, exo);
    assert!(spans[0].last_leaf >= 36 && spans[0].last_leaf < spans[1].first_leaf);
}

#[test]
#[ignore = "CONTENT.swete-ocr is parked mid-work (docs/ROADMAP.md #5); red since 0f66d99"]
fn verso_running_head_re_anchors_a_lagging_verse_count() {
    // The page head says verse 5 is the first to start here; the margin shows 6 and 7. Starting from 1:1 the
    // numerals 6 and 7 are out of reach (+3) unless the head anchors the count.
    let mut tsv = synth_page(&[
        (400, "", LINE),
        (470, "6", LINE),
        (540, "7", LINE),
        (610, "", LINE),
    ]);
    tsv.push_str("5\t1\t1\t1\t90\t1\t100\t100\t30\t30\t90\t5\n");
    tsv.push_str("5\t1\t1\t1\t90\t2\t700\t100\t300\t40\t90\tΓΕΝΕΣΙΣ\n");
    let page = parse_tsv("p", &tsv).unwrap();
    let out = post_process(&[page], &opts(Some((1, 1)), &[(1, 31)]));
    let keys: Vec<u32> = out.verses.iter().map(|v| v.verse).collect();
    assert!(keys.contains(&6) && keys.contains(&7), "{keys:?}");
    assert!(out.head_mismatches.iter().any(|m| m.contains("anchored")));
}
