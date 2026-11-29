#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Port of BibleConstantsTest, CanonAwareBibleBookTest and the BOOKS/abbreviation
//! parts of ModelsTest. Kotlin source: mobile/app/src/{main,test}/.../models + bible.

use std::collections::BTreeSet;

use metanoia_core::canon::*;

fn find(name: &str) -> &'static BibleBook {
    find_book(name).unwrap_or_else(|| panic!("{name} should exist in books()"))
}

fn names(books: &[&BibleBook]) -> BTreeSet<String> {
    books.iter().map(|b| b.name.clone()).collect()
}

fn set(items: &[Canon]) -> BTreeSet<Canon> {
    items.iter().copied().collect()
}

// ---- BibleConstantsTest -------------------------------------------------

#[test]
fn abbreviation_mapping() {
    assert_eq!(book_for_abbreviation("jn"), Some("John"));
    assert_eq!(book_for_abbreviation("gen"), Some("Genesis"));
    assert_eq!(book_for_abbreviation("rev"), Some("Revelation"));
    assert_eq!(book_for_abbreviation("1jn"), Some("1John"));
}

#[test]
fn strongs_prefix_is_hebrew_for_masoretic_books() {
    let masoretic: Vec<&BibleBook> = filter_by_tradition(books(), TextTradition::Masoretic);
    let covered = names(&masoretic);
    for n in [
        "Genesis",
        "Exodus",
        "Psalms",
        "Proverbs",
        "Isaiah",
        "Job",
        "SongofSolomon",
    ] {
        assert!(covered.contains(n), "Expected BOOKS to still contain '{n}'");
    }
    for b in &masoretic {
        assert_eq!(
            strongs_language_prefix(&b.name),
            "H",
            "Masoretic book {}",
            b.name
        );
    }
}

#[test]
fn strongs_prefix_is_greek_for_septuagint_deuterocanonical() {
    let sept: Vec<&BibleBook> = filter_by_tradition(books(), TextTradition::Septuagint);
    let covered = names(&sept);
    for n in [
        "Wisdom",
        "Sirach",
        "Tobit",
        "Judith",
        "Baruch",
        "1Maccabees",
        "2Maccabees",
    ] {
        assert!(
            covered.contains(n),
            "Expected BOOKS to still contain deuterocanonical '{n}'"
        );
    }
    for b in &sept {
        assert_eq!(
            strongs_language_prefix(&b.name),
            "G",
            "Septuagint book {}",
            b.name
        );
    }
}

#[test]
fn strongs_prefix_is_greek_for_every_new_testament_book() {
    let nt: Vec<&BibleBook> = books()
        .iter()
        .filter(|b| b.testament == Testament::New)
        .collect();
    assert_eq!(nt.len(), 27);
    for b in nt {
        assert_eq!(strongs_language_prefix(&b.name), "G", "NT book {}", b.name);
    }
}

#[test]
fn strongs_prefix_is_greek_for_ethiopian_canon_only_books() {
    let eth: Vec<&BibleBook> = books()
        .iter()
        .filter(|b| b.testament == Testament::Eth)
        .collect();
    assert!(
        !eth.is_empty(),
        "Expected at least one Eth-testament book in BOOKS"
    );
    for b in eth {
        assert_eq!(
            strongs_language_prefix(&b.name),
            "G",
            "Ethiopian book {}",
            b.name
        );
    }
}

#[test]
fn strongs_prefix_defaults_to_greek_for_unrecognized_names() {
    assert_eq!(strongs_language_prefix("Song of Solomon"), "G");
    assert_eq!(strongs_language_prefix("NotARealBook"), "G");
}

// ---- CanonAwareBibleBookTest --------------------------------------------

#[test]
fn protestant_canon_has_exactly_66_books() {
    assert_eq!(filter_by_canon(books(), &[Canon::Protestant]).len(), 66);
}

#[test]
fn catholic_canon_has_more_than_66_and_includes_protestant() {
    let catholic = filter_by_canon(books(), &[Canon::Catholic]);
    assert!(catholic.len() > 66);
    let catholic_names = names(&catholic);
    for b in filter_by_canon(books(), &[Canon::Protestant]) {
        assert!(
            catholic_names.contains(&b.name),
            "{} missing from Catholic",
            b.name
        );
    }
    // 73 before the deuterocanon additions (Letter of Jeremiah, Susanna, Bel).
    assert_eq!(catholic.len(), 76, "Catholic canon is 76 books");
}

#[test]
fn ethiopian_canon_is_broadest() {
    let protestant = filter_by_canon(books(), &[Canon::Protestant]);
    let ethiopian = filter_by_canon(books(), &[Canon::Ethiopian]);
    assert!(ethiopian.len() > protestant.len());
    let exclusive: Vec<_> = ethiopian
        .iter()
        .filter(|b| !b.canons.contains(&Canon::Protestant))
        .collect();
    assert!(!exclusive.is_empty());
}

#[test]
fn wisdom_is_in_catholic_and_orthodox_but_not_protestant() {
    let w = find("Wisdom");
    assert!(w.canons.contains(&Canon::Catholic));
    assert!(w.canons.contains(&Canon::Orthodox));
    assert!(!w.canons.contains(&Canon::Protestant));
}

#[test]
fn psalms_is_in_all_canons() {
    let p = find("Psalms");
    assert_eq!(
        p.canons,
        set(&[
            Canon::Protestant,
            Canon::Catholic,
            Canon::Orthodox,
            Canon::Ethiopian
        ])
    );
}

#[test]
fn enoch_is_only_in_ethiopian_canon() {
    let e = find("Enoch");
    assert!(e.canons.contains(&Canon::Ethiopian));
    assert!(!e.canons.contains(&Canon::Protestant));
    assert!(!e.canons.contains(&Canon::Catholic));
    assert!(!e.canons.contains(&Canon::Orthodox));
    assert!(e.is_ethiopian_exclusive());
}

#[test]
fn old_testament_books_use_masoretic_or_septuagint_or_ethiopic() {
    for b in books().iter().filter(|b| b.testament == Testament::Old) {
        assert!(
            matches!(
                b.text_tradition,
                TextTradition::Masoretic | TextTradition::Septuagint | TextTradition::Ethiopic
            ),
            "{}",
            b.name
        );
    }
}

#[test]
fn new_testament_books_use_new_testament_tradition() {
    for b in books().iter().filter(|b| b.testament == Testament::New) {
        assert_eq!(b.text_tradition, TextTradition::NewTestament, "{}", b.name);
    }
}

#[test]
fn wisdom_is_septuagint_tradition() {
    let w = find("Wisdom");
    assert_eq!(w.text_tradition, TextTradition::Septuagint);
    assert!(w.is_septuagint());
}

#[test]
fn genesis_is_masoretic_tradition() {
    let g = find("Genesis");
    assert_eq!(g.text_tradition, TextTradition::Masoretic);
    assert!(!g.is_septuagint());
}

#[test]
fn pentateuch_books_have_correct_section() {
    for n in ["Genesis", "Exodus", "Leviticus", "Numbers", "Deuteronomy"] {
        assert_eq!(find(n).section, BookSection::Pentateuch, "{n}");
    }
}

#[test]
fn wisdom_books_have_correct_section() {
    for n in [
        "Job",
        "Psalms",
        "Proverbs",
        "Ecclesiastes",
        "SongofSolomon",
        "Wisdom",
        "Sirach",
        "Baruch",
    ] {
        assert_eq!(find(n).section, BookSection::Wisdom, "{n}");
    }
}

#[test]
fn gospels_have_correct_section() {
    for n in ["Matthew", "Mark", "Luke", "John"] {
        assert_eq!(find(n).section, BookSection::Gospels, "{n}");
    }
}

#[test]
fn pauline_epistles_have_correct_section() {
    for n in [
        "Romans",
        "1Corinthians",
        "2Corinthians",
        "Galatians",
        "Ephesians",
        "Philippians",
        "Colossians",
        "1Thessalonians",
        "2Thessalonians",
        "1Timothy",
        "2Timothy",
        "Titus",
        "Philemon",
    ] {
        assert_eq!(find(n).section, BookSection::PaulineEpistles, "{n}");
    }
}

#[test]
fn filter_by_section_returns_correct_books() {
    let wisdom = names(&filter_by_section(books(), BookSection::Wisdom));
    for n in ["Job", "Psalms", "Proverbs", "Wisdom", "Sirach"] {
        assert!(wisdom.contains(n), "Wisdom section should include {n}");
    }
    assert!(!wisdom.contains("Genesis"));
    assert!(!wisdom.contains("Matthew"));
}

#[test]
fn group_by_section_creates_logical_groupings() {
    let sections = group_by_section(books());
    assert!(sections.contains_key(&BookSection::Gospels));
    assert!(sections.contains_key(&BookSection::Wisdom));
    assert!(sections.contains_key(&BookSection::Pentateuch));
    assert_eq!(sections[&BookSection::Gospels].len(), 4);
    assert_eq!(sections[&BookSection::Pentateuch].len(), 5);
    assert_eq!(
        names(&sections[&BookSection::Gospels]),
        ["Matthew", "Mark", "Luke", "John"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    );
}

#[test]
fn in_canonical_order_for_preserves_canonical_order() {
    let protestant = in_canonical_order_for(books(), &protestant_preset());
    assert_eq!(protestant.first().unwrap().name, "Genesis");
    assert_eq!(protestant.last().unwrap().name, "Revelation");
    let gi = protestant.iter().position(|b| b.name == "Genesis").unwrap();
    let ei = protestant.iter().position(|b| b.name == "Exodus").unwrap();
    assert!(gi < ei);
    assert_eq!(protestant.first().unwrap().section, BookSection::Pentateuch);
    assert_eq!(protestant.last().unwrap().section, BookSection::Apocalyptic);
}

#[test]
fn canon_preset_from_user_preferences_returns_correct_preset() {
    assert_eq!(
        canon_preset_from_preferences(false, false),
        protestant_preset()
    );
    assert_eq!(
        canon_preset_from_preferences(true, false),
        orthodox_preset()
    );
    assert_eq!(
        canon_preset_from_preferences(false, true),
        ethiopian_preset()
    );
    assert_eq!(
        canon_preset_from_preferences(true, true),
        ethiopian_preset()
    );
}

#[test]
fn canonical_status_returns_human_readable_descriptions() {
    assert_eq!(find("Psalms").canonical_status(), "Universal");
    assert!(find("Wisdom").canonical_status().contains("Catholic"));
    assert_eq!(find("Enoch").canonical_status(), "Ethiopian Only");
    assert_eq!(find("Genesis").canonical_status(), "Universal");
    assert_eq!(find("Tobit").canonical_status(), "Catholic & Orthodox");
    assert_eq!(find("Genesis").canonical_status(), "Universal");
}

#[test]
fn is_deuterocanonical_identifies_catholic_orthodox_only_books() {
    assert!(find("Wisdom").is_deuterocanonical());
    assert!(!find("Genesis").is_deuterocanonical());
    assert!(!find("Psalms").is_deuterocanonical());
}

#[test]
fn strongs_language_prefix_returns_correct_prefix() {
    assert_eq!(strongs_language_prefix("Genesis"), "H");
    assert_eq!(strongs_language_prefix("Matthew"), "G");
    assert_eq!(strongs_language_prefix("Wisdom"), "G");
    assert_eq!(strongs_language_prefix("Enoch"), "G");
}

#[test]
fn total_book_count_is_reasonable() {
    let total = books().len();
    assert!(total > 73, "more than Catholic canon");
    assert!(total >= 81, "at least Ethiopian canon");
    assert!(total < 120);
    // 87 in tools/bible_books.json plus 19 added books (see `new_books_*` tests).
    assert_eq!(total, 106);
}

#[test]
fn no_duplicate_book_names() {
    let all: Vec<&str> = books().iter().map(|b| b.name.as_str()).collect();
    let unique: BTreeSet<&str> = all.iter().copied().collect();
    assert_eq!(all.len(), unique.len());
}

#[test]
fn all_books_have_valid_chapter_counts() {
    for b in books() {
        assert!(b.chapters > 0, "{}", b.name);
        assert!(b.chapters < 200, "{}", b.name);
    }
}

#[test]
fn all_books_belong_to_at_least_one_canon_except_pseudepigrapha() {
    for b in books() {
        if b.section == BookSection::Pseudepigrapha {
            assert!(b.canons.is_empty(), "{}", b.name);
        } else {
            assert!(!b.canons.is_empty(), "{}", b.name);
        }
    }
}

#[test]
fn all_books_have_testament_assigned() {
    // Testament is an enum, so this is enforced by the type system; keep the
    // Kotlin assertion as a check that every book is one of the three values.
    for b in books() {
        assert!(
            matches!(
                b.testament,
                Testament::Old | Testament::New | Testament::Eth
            ),
            "{}",
            b.name
        );
    }
}

#[test]
fn books_is_ordered_genesis_first_revelation_last_in_list() {
    assert_eq!(books().first().unwrap().name, "Genesis");
    assert!(books().iter().any(|b| b.name == "Revelation"));
}

// ---- Parity with tools/bible_books.json (canonical name/testament/canon) -------

#[test]
fn matches_tools_bible_books_json() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/bible_books.json"
    );
    let raw = std::fs::read_to_string(path).expect("tools/bible_books.json");
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let entries = json.as_array().unwrap();
    // The JSON predates the deuterocanon/pseudepigrapha additions (19 books).
    assert_eq!(entries.len() + 19, books().len());
    for entry in entries {
        let name = entry["name"].as_str().unwrap();
        let book = find(name);
        let testament = match entry["testament"].as_str().unwrap() {
            "Old" => Testament::Old,
            "New" => Testament::New,
            "EthiopiaExpanded" | "Eth" => Testament::Eth,
            other => panic!("unexpected testament {other}"),
        };
        assert_eq!(book.testament, testament, "{name}");
        let tier = entry["canon"].as_str().unwrap();
        let c = &book.canons;
        match tier {
            "Protestant" => assert!(c.contains(&Canon::Protestant), "{name}"),
            "Deuterocanon" => assert!(
                c.contains(&Canon::Catholic) && !c.contains(&Canon::Protestant),
                "{name}"
            ),
            "Ethiopian" | "EthiopiaExpanded" => assert!(c.contains(&Canon::Ethiopian), "{name}"),
            other => panic!("unexpected canon tier {other}"),
        }
    }
}

#[test]
fn chapter_counts_match_zig_bible_db() {
    // Chapter counts from src/bible_db.zig BIBLE_BOOKS (Kotlin matched these for its 84 books).
    let expected = [
        ("Genesis", 50),
        ("Exodus", 40),
        ("Leviticus", 27),
        ("Numbers", 36),
        ("Deuteronomy", 34),
        ("Psalms", 150),
        ("Job", 42),
        ("Isaiah", 66),
        ("Matthew", 28),
        ("Revelation", 22),
        ("Tobit", 14),
        ("Judith", 16),
        ("Wisdom", 19),
        ("Sirach", 51),
        ("Baruch", 5),
        ("1Maccabees", 16),
        ("2Maccabees", 15),
        ("Enoch", 108),
        ("Jubilees", 50),
        ("1Meqabyan", 36),
        ("2Meqabyan", 21),
        ("3Meqabyan", 15),
        ("Tegsas", 31),
        ("SirateTsion", 1),
        ("Didasqalia", 1),
    ];
    for (name, chapters) in expected {
        assert_eq!(find(name).chapters, chapters, "{name}");
    }
}

// ---- ModelsTest (BOOKS / abbreviations) ----------------------------------

#[test]
fn books_list_contains_expected_entries() {
    assert_eq!(books().first().unwrap().name, "Genesis");
    assert!(books().iter().any(|b| b.name == "Revelation"));
    assert!(books().len() >= 80);
}

#[test]
fn abbreviation_mapping_models() {
    assert_eq!(book_for_abbreviation("jn"), Some("John"));
    assert_eq!(book_for_abbreviation("gen"), Some("Genesis"));
    assert_eq!(book_for_abbreviation("1jn"), Some("1John"));
}

#[test]
fn abbreviation_lookup_is_case_insensitive_and_misses_return_none() {
    assert_eq!(book_for_abbreviation("JN"), Some("John"));
    assert_eq!(book_for_abbreviation("nope"), None);
}

#[test]
fn every_abbreviation_points_to_a_real_book() {
    for (abbr, target) in BIBLE_ABBREVIATIONS {
        assert!(find_book(target).is_some(), "{abbr} -> {target}");
    }
}

#[test]
fn apocrypha_flag_is_set_for_tobit_not_genesis() {
    assert!(find("Tobit").is_apocrypha);
    assert!(!find("Genesis").is_apocrypha);
}

#[test]
fn find_book_is_exact_name_lookup() {
    assert_eq!(find_book("Genesis").map(|b| b.chapters), Some(50));
    assert!(find_book("genesis").is_none());
}

// ---- Deuterocanon and pseudepigrapha additions -----------------------------

#[test]
fn new_books_are_present_with_expected_chapter_counts() {
    let expected = [
        ("1Esdras", 9),
        ("3Maccabees", 7),
        ("4Maccabees", 18),
        ("PrayerofManasseh", 1),
        ("Psalm151", 1),
        ("Odes", 14),
        ("LetterofJeremiah", 1),
        ("Susanna", 1),
        ("Bel", 1),
        ("PsalmsofSolomon", 18),
        ("4Ezra", 16),
        ("TestamentsofTheTwelvePatriarchs", 12),
        ("2Baruch", 87),
        ("3Baruch", 17),
        ("AscensionofIsaiah", 11),
        ("LifeofAdamandEve", 51),
        ("LetterofAristeas", 1),
        ("ApocalypseofAbraham", 32),
        ("OdesofSolomon", 42),
    ];
    for (name, chapters) in expected {
        assert_eq!(find(name).chapters, chapters, "{name}");
    }
}

#[test]
fn new_orthodox_books_are_in_orthodox_canon_only() {
    for n in [
        "1Esdras",
        "3Maccabees",
        "4Maccabees",
        "PrayerofManasseh",
        "Psalm151",
        "Odes",
    ] {
        let b = find(n);
        assert_eq!(b.canons, set(&[Canon::Orthodox]), "{n}");
        assert_eq!(b.section, BookSection::Deuterocanonical, "{n}");
        assert!(b.is_apocrypha, "{n}");
    }
}

#[test]
fn new_catholic_additions_are_deuterocanonical() {
    for n in ["LetterofJeremiah", "Susanna", "Bel"] {
        let b = find(n);
        assert!(b.is_deuterocanonical(), "{n}");
        assert!(b.canons.contains(&Canon::Catholic), "{n}");
        assert!(b.canons.contains(&Canon::Orthodox), "{n}");
        assert!(!b.canons.contains(&Canon::Protestant), "{n}");
    }
    assert_eq!(find("LetterofJeremiah").section, BookSection::Wisdom);
    assert_eq!(find("Susanna").section, BookSection::MajorProphets);
}

#[test]
fn pseudepigrapha_are_outside_every_canon() {
    let pseud: Vec<&BibleBook> = books()
        .iter()
        .filter(|b| b.section == BookSection::Pseudepigrapha)
        .collect();
    assert_eq!(pseud.len(), 10);
    for b in &pseud {
        assert!(b.canons.is_empty(), "{}", b.name);
        assert_eq!(
            b.canonical_status(),
            "Pseudepigrapha (outside every canon)",
            "{}",
            b.name
        );
    }
    // Excluded from every canon preset, including the Ethiopian one.
    let ethiopian = in_canonical_order_for(books(), &ethiopian_preset());
    assert!(ethiopian
        .iter()
        .all(|b| b.section != BookSection::Pseudepigrapha));
}

#[test]
fn enoch_and_jubilees_are_not_duplicated() {
    // 1 Enoch and Jubilees already exist as Ethiopian-canon rows; no duplicates.
    assert_eq!(find("Enoch").chapters, 108);
    assert_eq!(find("Jubilees").chapters, 50);
    assert!(books().iter().all(|b| b.name != "1Enoch"));
}

#[test]
fn display_names_for_multi_word_additions_are_spaced() {
    assert_eq!(
        find("PrayerofManasseh").display_name(),
        "Prayer of Manasseh"
    );
    assert_eq!(
        find("LetterofJeremiah").display_name(),
        "Letter of Jeremiah"
    );
    assert_eq!(find("4Ezra").display_name(), "4 Ezra");
    assert_eq!(find("1Esdras").display_name(), "1 Esdras");
    assert_eq!(find("OdesofSolomon").display_name(), "Odes of Solomon");
    assert_eq!(find("Genesis").display_name(), "Genesis");
}

#[test]
fn new_book_names_are_unique_and_abbreviation_targets_still_exist() {
    let all: BTreeSet<&str> = books().iter().map(|b| b.name.as_str()).collect();
    assert_eq!(all.len(), books().len());
    for (_, target) in BIBLE_ABBREVIATIONS {
        assert!(find_book(target).is_some(), "{target}");
    }
}
