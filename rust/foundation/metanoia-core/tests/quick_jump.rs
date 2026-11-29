#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_core::reference::{
    mt_psalm_to_lxx, parse_quick_jump, suggest_books, Numbering, QuickJump, ReferenceError,
};

type Target = (&'static str, u32, Option<u32>);

fn ok(input: &str) -> (String, u32, Option<u32>) {
    let q: QuickJump =
        parse_quick_jump(input).unwrap_or_else(|e| panic!("{input:?} should parse, got {e}"));
    (q.book, q.chapter, q.verse)
}

fn jump(book: &str, chapter: u32, verse: Option<u32>) -> (String, u32, Option<u32>) {
    (book.to_string(), chapter, verse)
}

fn check_table(table: &[(&str, Target)]) {
    for (input, (book, ch, vs)) in table {
        assert_eq!(ok(input), jump(book, *ch, *vs), "input {input:?}");
    }
}

#[test]
fn english_abbreviations_and_full_names() {
    check_table(&[
        ("Gen 1", ("Genesis", 1, None)),
        ("Genesis 1:3", ("Genesis", 1, Some(3))),
        ("genesis 1:3", ("Genesis", 1, Some(3))),
        ("Gen 1:3-5", ("Genesis", 1, Some(3))),
        ("Jn 3:16", ("John", 3, Some(16))),
        ("John 3:16", ("John", 3, Some(16))),
        ("Ps 22", ("Psalms", 22, None)),
        ("Psalms 22:1", ("Psalms", 22, Some(1))),
        ("Psalm 22", ("Psalms", 22, None)),
        ("Mal 4", ("Malachi", 4, None)),
        ("Rev 22:21", ("Revelation", 22, Some(21))),
        ("Mt 1", ("Matthew", 1, None)),
        ("Matt 1:1", ("Matthew", 1, Some(1))),
        ("Mk 16:6", ("Mark", 16, Some(6))),
        ("Lk 2:14", ("Luke", 2, Some(14))),
        ("Song of Solomon 2", ("SongofSolomon", 2, None)),
        ("Song 8:6", ("SongofSolomon", 8, Some(6))),
        ("Ecclesiastes 3", ("Ecclesiastes", 3, None)),
        ("1 Cor 13", ("1Corinthians", 13, None)),
        ("1Cor 13:4", ("1Corinthians", 13, Some(4))),
        ("1 John 1:1-3", ("1John", 1, Some(1))),
        ("1 Jn 1:9", ("1John", 1, Some(9))),
        ("Ex 20:1", ("Exodus", 20, Some(1))),
        ("Gen1", ("Genesis", 1, None)),
        ("Jn3:16", ("John", 3, Some(16))),
        ("1Jn1:1", ("1John", 1, Some(1))),
        ("Gen", ("Genesis", 1, None)),
    ]);
}

#[test]
fn single_chapter_books_take_a_bare_verse() {
    assert_eq!(ok("Jude 3"), jump("Jude", 1, Some(3)));
    assert_eq!(ok("Jude"), jump("Jude", 1, None));
    assert_eq!(ok("Philemon 6"), jump("Philemon", 1, Some(6)));
    assert_eq!(ok("3 John 4"), jump("3John", 1, Some(4)));
    assert_eq!(ok("Obadiah 1:3"), jump("Obadiah", 1, Some(3)));
}

#[test]
fn orthodox_names_map_to_canonical_books() {
    check_table(&[
        ("1 Kingdoms 2:4", ("1Samuel", 2, Some(4))),
        ("2 Kingdoms 7", ("2Samuel", 7, None)),
        ("3 Kingdoms 17", ("1Kings", 17, None)),
        ("4 Kingdoms 2:11", ("2Kings", 2, Some(11))),
        ("3 Kgdms 17:1", ("1Kings", 17, Some(1))),
        ("4 Kgdms 5", ("2Kings", 5, None)),
        ("1 Paralipomenon 1", ("1Chronicles", 1, None)),
        ("2 Paralipomenon 36:23", ("2Chronicles", 36, Some(23))),
        ("Paralipomenon 2 1", ("2Chronicles", 1, None)),
        ("Psalter 50", ("Psalms", 50, None)),
        ("Canticles 2:1", ("SongofSolomon", 2, Some(1))),
        ("Osee 1", ("Hosea", 1, None)),
        ("Sophonias 1:2", ("Zephaniah", 1, Some(2))),
        // One-chapter book: the bare number is the verse.
        ("Abdias 1", ("Obadiah", 1, Some(1))),
        ("Malachias 4", ("Malachi", 4, None)),
        ("Esaias 53:5", ("Isaiah", 53, Some(5))),
        ("Iob 1", ("Job", 1, None)),
        ("Apocalypse 1:8", ("Revelation", 1, Some(8))),
    ]);
}

#[test]
fn greek_names_and_abbreviations_with_and_without_accents() {
    check_table(&[
        ("Γεν 1", ("Genesis", 1, None)),
        ("Γένεσις 1:1", ("Genesis", 1, Some(1))),
        ("Ψαλ 22", ("Psalms", 22, None)),
        ("Ψαλμοί 22:1", ("Psalms", 22, Some(1))),
        ("Ἰω 3:16", ("John", 3, Some(16))),
        ("Ἰωάννης 3:16", ("John", 3, Some(16))),
        ("ιω 3:16", ("John", 3, Some(16))),
        ("Ματθ 5:3", ("Matthew", 5, Some(3))),
        ("Ματθαῖος 5", ("Matthew", 5, None)),
        ("Ῥωμ 8:28", ("Romans", 8, Some(28))),
        ("Ἀποκάλυψις 1:1", ("Revelation", 1, Some(1))),
        ("Αποκ 22:21", ("Revelation", 22, Some(21))),
        ("Δαν 3", ("Daniel", 3, None)),
        ("Ἰησοῦς Ναυῆ 1", ("Joshua", 1, None)),
        ("1 Κορ 13:4", ("1Corinthians", 13, Some(4))),
        ("α Κορ 13", ("1Corinthians", 13, None)),
        ("β Βασ 17", ("2Samuel", 17, None)),
        ("γ' Βασ 17", ("1Kings", 17, None)),
        ("δ Βασ 2:11", ("2Kings", 2, Some(11))),
        ("Ἐκκλησιαστής 3", ("Ecclesiastes", 3, None)),
        ("Ἆσμα ἀσμάτων 8:6", ("SongofSolomon", 8, Some(6))),
        ("Ὠσηέ 14", ("Hosea", 14, None)),
    ]);
}

#[test]
fn greek_ordinal_only_counts_as_a_separate_word() {
    // "Αμ" is Amos, not an ordinal followed by a word.
    assert_eq!(ok("Αμ 2"), jump("Amos", 2, None));
    assert_eq!(ok("Αμώς 3"), jump("Amos", 3, None));
}

#[test]
fn septuagint_is_the_default_numbering() {
    let q = parse_quick_jump("Ps 22").unwrap();
    assert_eq!((q.book.as_str(), q.chapter), ("Psalms", 22));
    assert_eq!(Numbering::default(), Numbering::Lxx);
}

#[test]
fn hebrew_numbering_maps_psalms_to_lxx() {
    assert_eq!(ok("Ps 23 (Heb)"), jump("Psalms", 22, None));
    assert_eq!(ok("Ps 23:1 (Heb)"), jump("Psalms", 22, Some(1)));
    assert_eq!(ok("Ps 23 (MT)"), jump("Psalms", 22, None));
    assert_eq!(ok("MT Ps 23:4"), jump("Psalms", 22, Some(4)));
    assert_eq!(ok("Psalm 23 (Hebrew)"), jump("Psalms", 22, None));
    assert_eq!(ok("Ps 23(heb)"), jump("Psalms", 22, None));
    assert_eq!(ok("ps 23 (HEB)"), jump("Psalms", 22, None));
    // Books other than Psalms are never renumbered.
    assert_eq!(ok("Mal 4 (Heb)"), jump("Malachi", 4, None));
}

#[test]
fn hebrew_split_psalms_drop_the_verse() {
    // MT 9 and 10 are both LXX 9; MT 114-115 are LXX 113; MT 116 is LXX 114-115;
    // MT 147 is LXX 146-147. A verse cannot be mapped there, so only the chapter is kept.
    assert_eq!(ok("Ps 9:3 (Heb)"), jump("Psalms", 9, None));
    assert_eq!(ok("Ps 10 (Heb)"), jump("Psalms", 9, None));
    assert_eq!(ok("Ps 115:4 (Heb)"), jump("Psalms", 113, None));
    assert_eq!(ok("Ps 116:1 (Heb)"), jump("Psalms", 114, None));
    assert_eq!(ok("Ps 147:1 (Heb)"), jump("Psalms", 146, None));
}

#[test]
fn mt_psalm_table_matches_the_standard_mapping() {
    let cases = [
        (1, (1, false)),
        (8, (8, false)),
        (9, (9, true)),
        (10, (9, true)),
        (11, (10, false)),
        (113, (112, false)),
        (114, (113, true)),
        (115, (113, true)),
        (116, (114, true)),
        (117, (116, false)),
        (146, (145, false)),
        (147, (146, true)),
        (148, (148, false)),
        (150, (150, false)),
    ];
    for (mt, expect) in cases {
        assert_eq!(mt_psalm_to_lxx(mt), expect, "MT {mt}");
    }
}

#[test]
fn whole_canonical_name_wins_over_a_trailing_number() {
    // "Psalm151" is a canonical book name here, not Psalms 151.
    assert_eq!(ok("Psalm151"), jump("Psalm151", 1, None));
}

#[test]
fn errors_are_reported() {
    assert_eq!(parse_quick_jump("   "), Err(ReferenceError::EmptyInput));
    assert_eq!(parse_quick_jump(""), Err(ReferenceError::EmptyInput));
    assert!(matches!(
        parse_quick_jump("Nope 1"),
        Err(ReferenceError::UnknownBook(b)) if b == "Nope"
    ));
    assert!(matches!(
        parse_quick_jump("3:16"),
        Err(ReferenceError::UnknownBook(_))
    ));
    assert!(matches!(
        parse_quick_jump("Gen 51"),
        Err(ReferenceError::ChapterOutOfRange {
            chapter: 51,
            max: 50,
            ..
        })
    ));
    assert!(matches!(
        parse_quick_jump("Gen 0"),
        Err(ReferenceError::ChapterOutOfRange { chapter: 0, .. })
    ));
    assert!(matches!(
        parse_quick_jump("Ps 151"),
        Err(ReferenceError::ChapterOutOfRange {
            chapter: 151,
            max: 150,
            ..
        })
    ));
    assert!(matches!(
        parse_quick_jump("Gen 1:0"),
        Err(ReferenceError::Malformed(_))
    ));
    assert!(matches!(
        parse_quick_jump("Gen 1:5-3"),
        Err(ReferenceError::Malformed(_))
    ));
    assert!(matches!(
        parse_quick_jump("Gen x:1"),
        Err(ReferenceError::UnknownBook(b)) if b == "Gen x"
    ));
    assert!(matches!(
        parse_quick_jump("Gen 1:2:3"),
        Err(ReferenceError::Malformed(_))
    ));
    assert!(matches!(
        parse_quick_jump("Gen 1:"),
        Err(ReferenceError::Malformed(_))
    ));
}

#[test]
fn suggestions_rank_exact_then_prefix_then_contains_then_typo() {
    let top = suggest_books("gen", 5);
    assert_eq!(top.first().map(|s| s.book), Some("Genesis"));
    assert_eq!(top.first().map(|s| s.rank), Some(0));

    let jn = suggest_books("Jn 3:16", 8);
    assert_eq!(jn.first().map(|s| s.book), Some("John"));

    let psalms = suggest_books("Psal", 8);
    assert_eq!(psalms.first().map(|s| s.book), Some("Psalms"));
    assert_eq!(psalms.first().map(|s| s.rank), Some(1));

    // A typo still finds the book, at the lowest rank.
    let typo = suggest_books("Genezis", 5);
    assert_eq!(typo.first().map(|s| s.book), Some("Genesis"));
    assert_eq!(typo.first().map(|s| s.rank), Some(3));
}

#[test]
fn suggestions_are_unique_sorted_and_limited() {
    let list = suggest_books("1", 40);
    assert!(list.len() <= 40);
    let mut names: Vec<&str> = list.iter().map(|s| s.book).collect();
    let before = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), before, "a book appears once");
    assert!(list.windows(2).all(|w| w[0].rank <= w[1].rank));
    assert_eq!(suggest_books("Gen", 1).len(), 1);
}

#[test]
fn suggestions_for_blank_input_are_empty() {
    assert!(suggest_books("", 8).is_empty());
    assert!(suggest_books("   ", 8).is_empty());
    assert!(suggest_books("3:16", 8).is_empty());
}

#[test]
fn greek_suggestions_find_books_by_greek_prefix() {
    let list = suggest_books("Ἰωάν", 4);
    assert_eq!(list.first().map(|s| s.book), Some("John"));
}
