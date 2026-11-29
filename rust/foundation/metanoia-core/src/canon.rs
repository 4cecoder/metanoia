//! Canon membership, textual tradition, sections and the book table.
//!
//! Port of `mobile/.../models/BibleBook.kt` and `BibleConstants.kt`, extended
//! with Baruch and 1-2 Maccabees from `tools/bible_books.json` and
//! `src/bible_db.zig` (the Kotlin table never had them).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Canon a book belongs to. A book may belong to several at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Canon {
    Protestant,
    Catholic,
    Orthodox,
    Ethiopian,
}

/// Textual tradition (Masoretic Hebrew, Septuagint Greek, NT Greek, Ge'ez).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextTradition {
    Masoretic,
    Septuagint,
    NewTestament,
    Ethiopic,
}

/// Testament label. `Eth` is the Ethiopian-canon-only group
/// (`EthiopiaExpanded` in the Zig/JSON data).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Testament {
    Old,
    New,
    Eth,
}

/// Logical section. Declaration order is the canonical section order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BookSection {
    Pentateuch,
    Historical,
    Wisdom,
    MajorProphets,
    MinorProphets,
    Deuterocanonical,
    EthiopianCanon,
    Gospels,
    Acts,
    PaulineEpistles,
    GeneralEpistles,
    Apocalyptic,
    /// Outside every canon (empty `canons` set).
    Pseudepigrapha,
}

impl BookSection {
    /// Index used for sorting; equals the Kotlin `ordinal`.
    pub fn ordinal(self) -> u32 {
        self as u32
    }
}

/// One Bible book with canon and section metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BibleBook {
    pub name: String,
    pub chapters: u32,
    pub testament: Testament,
    /// Deprecated in Kotlin: use `canons`. Kept for parity.
    pub is_apocrypha: bool,
    pub canons: BTreeSet<Canon>,
    pub text_tradition: TextTradition,
    pub section: BookSection,
}

const P: Canon = Canon::Protestant;
const C: Canon = Canon::Catholic;
const O: Canon = Canon::Orthodox;
const E: Canon = Canon::Ethiopian;

const UNIVERSAL: &[Canon] = &[P, C, O, E];
const DEUTERO: &[Canon] = &[C, O, E];
const ETH_ONLY: &[Canon] = &[E];
const ORTHODOX_ONLY: &[Canon] = &[O];
/// Empty canon set: the book is outside every canon (pseudepigrapha).
const NO_CANON: &[Canon] = &[];

use BookSection as S;
use Testament as Te;
use TextTradition as T;

/// (name, chapters, testament, canons, tradition, section, is_apocrypha)
type Spec = (
    &'static str,
    u32,
    Testament,
    &'static [Canon],
    TextTradition,
    BookSection,
    bool,
);

#[rustfmt::skip]
const SPECS: &[Spec] = &[
    // Pentateuch
    ("Genesis", 50, Te::Old, UNIVERSAL, T::Masoretic, S::Pentateuch, false),
    ("Exodus", 40, Te::Old, UNIVERSAL, T::Masoretic, S::Pentateuch, false),
    ("Leviticus", 27, Te::Old, UNIVERSAL, T::Masoretic, S::Pentateuch, false),
    ("Numbers", 36, Te::Old, UNIVERSAL, T::Masoretic, S::Pentateuch, false),
    ("Deuteronomy", 34, Te::Old, UNIVERSAL, T::Masoretic, S::Pentateuch, false),
    // Historical
    ("Joshua", 24, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("Judges", 21, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("Ruth", 4, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("1Samuel", 31, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("2Samuel", 24, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("1Kings", 22, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("2Kings", 25, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("1Chronicles", 29, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("2Chronicles", 36, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("Ezra", 10, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("Nehemiah", 13, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    ("Esther", 10, Te::Old, UNIVERSAL, T::Masoretic, S::Historical, false),
    // Deuterocanonical (Septuagint, Catholic/Orthodox)
    ("Tobit", 14, Te::Old, DEUTERO, T::Septuagint, S::Deuterocanonical, true),
    ("Judith", 16, Te::Old, DEUTERO, T::Septuagint, S::Deuterocanonical, true),
    ("1Maccabees", 16, Te::Old, DEUTERO, T::Septuagint, S::Deuterocanonical, true),
    ("2Maccabees", 15, Te::Old, DEUTERO, T::Septuagint, S::Deuterocanonical, true),
    // Orthodox-only (LXX/Slavonic appendix books)
    ("1Esdras", 9, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    ("3Maccabees", 7, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    ("4Maccabees", 18, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    ("PrayerofManasseh", 1, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    ("Psalm151", 1, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    ("Odes", 14, Te::Old, ORTHODOX_ONLY, T::Septuagint, S::Deuterocanonical, true),
    // Wisdom
    ("Job", 42, Te::Old, UNIVERSAL, T::Masoretic, S::Wisdom, false),
    ("Psalms", 150, Te::Old, UNIVERSAL, T::Masoretic, S::Wisdom, false),
    ("Proverbs", 31, Te::Old, UNIVERSAL, T::Masoretic, S::Wisdom, false),
    ("Ecclesiastes", 12, Te::Old, UNIVERSAL, T::Masoretic, S::Wisdom, false),
    ("SongofSolomon", 8, Te::Old, UNIVERSAL, T::Masoretic, S::Wisdom, false),
    ("Wisdom", 19, Te::Old, DEUTERO, T::Septuagint, S::Wisdom, true),
    ("Sirach", 51, Te::Old, DEUTERO, T::Septuagint, S::Wisdom, true),
    ("Baruch", 5, Te::Old, DEUTERO, T::Septuagint, S::Wisdom, true),
    ("LetterofJeremiah", 1, Te::Old, DEUTERO, T::Septuagint, S::Wisdom, true),
    // Major prophets
    ("Isaiah", 66, Te::Old, UNIVERSAL, T::Masoretic, S::MajorProphets, false),
    ("Jeremiah", 52, Te::Old, UNIVERSAL, T::Masoretic, S::MajorProphets, false),
    ("Lamentations", 5, Te::Old, UNIVERSAL, T::Masoretic, S::MajorProphets, false),
    ("Ezekiel", 48, Te::Old, UNIVERSAL, T::Masoretic, S::MajorProphets, false),
    ("Daniel", 12, Te::Old, UNIVERSAL, T::Masoretic, S::MajorProphets, false),
    // Greek Daniel additions (LXX), Catholic/Orthodox
    ("Susanna", 1, Te::Old, DEUTERO, T::Septuagint, S::MajorProphets, true),
    ("Bel", 1, Te::Old, DEUTERO, T::Septuagint, S::MajorProphets, true),
    // Minor prophets
    ("Hosea", 14, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Joel", 3, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Amos", 9, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Obadiah", 1, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Jonah", 4, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Micah", 7, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Nahum", 3, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Habakkuk", 3, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Zephaniah", 3, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Haggai", 2, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Zechariah", 14, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    ("Malachi", 4, Te::Old, UNIVERSAL, T::Masoretic, S::MinorProphets, false),
    // Ethiopian canon (Ge'ez)
    ("Enoch", 108, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Jubilees", 50, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("1Meqabyan", 36, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("2Meqabyan", 21, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("3Meqabyan", 15, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Tegsas", 31, Te::Old, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("SirateTsion", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Tizaz", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Gitsiw", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Abtilis", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("1Dominos", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("2Dominos", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Qalementos", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    ("Didasqalia", 1, Te::Eth, ETH_ONLY, T::Ethiopic, S::EthiopianCanon, false),
    // Pseudepigrapha: outside every canon. Chapter counts are the usual
    // chapter/section divisions of the critical editions; testaments count as chapters.
    ("PsalmsofSolomon", 18, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("4Ezra", 16, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("TestamentsofTheTwelvePatriarchs", 12, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("2Baruch", 87, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("3Baruch", 17, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("AscensionofIsaiah", 11, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("LifeofAdamandEve", 51, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("LetterofAristeas", 1, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("ApocalypseofAbraham", 32, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    ("OdesofSolomon", 42, Te::Old, NO_CANON, T::Septuagint, S::Pseudepigrapha, true),
    // New Testament
    ("Matthew", 28, Te::New, UNIVERSAL, T::NewTestament, S::Gospels, false),
    ("Mark", 16, Te::New, UNIVERSAL, T::NewTestament, S::Gospels, false),
    ("Luke", 24, Te::New, UNIVERSAL, T::NewTestament, S::Gospels, false),
    ("John", 21, Te::New, UNIVERSAL, T::NewTestament, S::Gospels, false),
    ("Acts", 28, Te::New, UNIVERSAL, T::NewTestament, S::Acts, false),
    ("Romans", 16, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("1Corinthians", 16, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("2Corinthians", 13, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Galatians", 6, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Ephesians", 6, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Philippians", 4, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Colossians", 4, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("1Thessalonians", 5, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("2Thessalonians", 3, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("1Timothy", 6, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("2Timothy", 4, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Titus", 3, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Philemon", 1, Te::New, UNIVERSAL, T::NewTestament, S::PaulineEpistles, false),
    ("Hebrews", 13, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("James", 5, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("1Peter", 5, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("2Peter", 3, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("1John", 5, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("2John", 1, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("3John", 1, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("Jude", 1, Te::New, UNIVERSAL, T::NewTestament, S::GeneralEpistles, false),
    ("Revelation", 22, Te::New, UNIVERSAL, T::NewTestament, S::Apocalyptic, false),
];

/// Full book table in canonical-list order. Built once.
pub fn books() -> &'static [BibleBook] {
    static BOOKS: OnceLock<Vec<BibleBook>> = OnceLock::new();
    BOOKS.get_or_init(|| {
        SPECS
            .iter()
            .map(
                |&(name, chapters, testament, canons, text_tradition, section, is_apocrypha)| {
                    BibleBook {
                        name: name.to_string(),
                        chapters,
                        testament,
                        is_apocrypha,
                        canons: canons.iter().copied().collect(),
                        text_tradition,
                        section,
                    }
                },
            )
            .collect()
    })
}

/// Exact canonical-name lookup (`"SongofSolomon"`, not `"Song of Solomon"`).
pub fn find_book(name: &str) -> Option<&'static BibleBook> {
    books().iter().find(|b| b.name == name)
}

/// Abbreviation to canonical name. Keys are lowercase, no spaces.
pub const BIBLE_ABBREVIATIONS: &[(&str, &str)] = &[
    ("gen", "Genesis"),
    ("ex", "Exodus"),
    ("lev", "Leviticus"),
    ("num", "Numbers"),
    ("deut", "Deuteronomy"),
    ("josh", "Joshua"),
    ("judg", "Judges"),
    ("ruth", "Ruth"),
    ("1sam", "1Samuel"),
    ("2sam", "2Samuel"),
    ("1ki", "1Kings"),
    ("2ki", "2Kings"),
    ("1chr", "1Chronicles"),
    ("2chr", "2Chronicles"),
    ("ezr", "Ezra"),
    ("neh", "Nehemiah"),
    ("ps", "Psalms"),
    ("prov", "Proverbs"),
    ("eccl", "Ecclesiastes"),
    ("song", "SongofSolomon"),
    ("isa", "Isaiah"),
    ("jer", "Jeremiah"),
    ("lam", "Lamentations"),
    ("eze", "Ezekiel"),
    ("dan", "Daniel"),
    ("hos", "Hosea"),
    ("joe", "Joel"),
    ("am", "Amos"),
    ("oba", "Obadiah"),
    ("jon", "Jonah"),
    ("mic", "Micah"),
    ("nah", "Nahum"),
    ("hab", "Habakkuk"),
    ("zep", "Zephaniah"),
    ("hag", "Haggai"),
    ("zec", "Zechariah"),
    ("mal", "Malachi"),
    ("matt", "Matthew"),
    ("mk", "Mark"),
    ("lk", "Luke"),
    ("jn", "John"),
    ("act", "Acts"),
    ("rom", "Romans"),
    ("1cor", "1Corinthians"),
    ("2cor", "2Corinthians"),
    ("gal", "Galatians"),
    ("eph", "Ephesians"),
    ("phi", "Philippians"),
    ("col", "Colossians"),
    ("1the", "1Thessalonians"),
    ("2the", "2Thessalonians"),
    ("1tim", "1Timothy"),
    ("2tim", "2Timothy"),
    ("tit", "Titus"),
    ("phm", "Philemon"),
    ("heb", "Hebrews"),
    ("jam", "James"),
    ("1pet", "1Peter"),
    ("2pet", "2Peter"),
    ("1jn", "1John"),
    ("2jn", "2John"),
    ("3jn", "3John"),
    ("jud", "Jude"),
    ("rev", "Revelation"),
];

/// Canonical book name for an abbreviation (case-insensitive).
pub fn book_for_abbreviation(abbr: &str) -> Option<&'static str> {
    let key = abbr.to_lowercase();
    BIBLE_ABBREVIATIONS
        .iter()
        .find(|(a, _)| *a == key)
        .map(|(_, b)| *b)
}

/// Strong's-number language prefix, derived from the book table.
/// Masoretic books use "H"; everything else, including unknown names, uses "G".
pub fn strongs_language_prefix(book_name: &str) -> &'static str {
    match find_book(book_name) {
        Some(b) if b.text_tradition == TextTradition::Masoretic => "H",
        _ => "G",
    }
}

impl BibleBook {
    /// True for Septuagint-tradition books, plus every NT and Eth-testament book
    /// (matches the Kotlin `isSeptuagint` expression).
    pub fn is_septuagint(&self) -> bool {
        self.text_tradition == TextTradition::Septuagint
            || self.testament == Testament::New
            || self.testament == Testament::Eth
    }

    /// In Catholic/Orthodox but not Protestant.
    pub fn is_deuterocanonical(&self) -> bool {
        self.canons.contains(&Canon::Catholic) && !self.canons.contains(&Canon::Protestant)
    }

    /// Only in the Ethiopian canon (not Catholic, not Protestant).
    pub fn is_ethiopian_exclusive(&self) -> bool {
        self.canons.contains(&Canon::Ethiopian)
            && !self.canons.contains(&Canon::Catholic)
            && !self.canons.contains(&Canon::Protestant)
    }

    /// Human-readable canonical status.
    pub fn canonical_status(&self) -> String {
        let c = &self.canons;
        if c.is_empty() {
            "Pseudepigrapha (outside every canon)".into()
        } else if c.len() == 1 && c.contains(&Canon::Protestant) {
            "Protestant".into()
        } else if c.len() == 4 {
            "Universal".into()
        } else if c.contains(&Canon::Ethiopian) && !c.contains(&Canon::Catholic) {
            "Ethiopian Only".into()
        } else if c.contains(&Canon::Catholic)
            && c.contains(&Canon::Orthodox)
            && !c.contains(&Canon::Protestant)
        {
            "Catholic & Orthodox".into()
        } else if c.contains(&Canon::Orthodox) && !c.contains(&Canon::Protestant) {
            "Orthodox".into()
        } else {
            c.iter()
                .map(|k| format!("{k:?}"))
                .collect::<Vec<_>>()
                .join(" & ")
        }
    }

    /// Display name: "1John" becomes "1 John", "SongofSolomon" becomes "Song of Solomon".
    pub fn display_name(&self) -> String {
        if let Some((_, spaced)) = SPACED_NAMES.iter().find(|(n, _)| *n == self.name) {
            return (*spaced).to_string();
        }
        let digits = self.name.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && digits < self.name.len() {
            format!("{} {}", &self.name[..digits], &self.name[digits..])
        } else {
            self.name.clone()
        }
    }

    /// Sort key: section ordinal * 1000 plus the position within the section list.
    /// Books missing from their section list sort last within the section.
    pub fn canonical_order(&self) -> u32 {
        let within = section_order(self.section)
            .iter()
            .position(|n| *n == self.name)
            .map(|i| i as u32)
            .unwrap_or(999);
        self.section.ordinal() * 1000 + within
    }
}

/// Display names for books whose canonical name has no digit prefix to split.
const SPACED_NAMES: &[(&str, &str)] = &[
    ("SongofSolomon", "Song of Solomon"),
    ("PrayerofManasseh", "Prayer of Manasseh"),
    ("Psalm151", "Psalm 151"),
    ("LetterofJeremiah", "Letter of Jeremiah"),
    ("PsalmsofSolomon", "Psalms of Solomon"),
    (
        "TestamentsofTheTwelvePatriarchs",
        "Testaments of the Twelve Patriarchs",
    ),
    ("AscensionofIsaiah", "Ascension of Isaiah"),
    ("LifeofAdamandEve", "Life of Adam and Eve"),
    ("LetterofAristeas", "Letter of Aristeas"),
    ("ApocalypseofAbraham", "Apocalypse of Abraham"),
    ("OdesofSolomon", "Odes of Solomon"),
];

/// Explicit ordering within each section (Kotlin `BOOK_ORDER_WITHIN_SECTION`).
fn section_order(section: BookSection) -> &'static [&'static str] {
    match section {
        S::Pentateuch => &["Genesis", "Exodus", "Leviticus", "Numbers", "Deuteronomy"],
        S::Historical => &[
            "Joshua",
            "Judges",
            "Ruth",
            "1Samuel",
            "2Samuel",
            "1Kings",
            "2Kings",
            "1Chronicles",
            "2Chronicles",
            "Ezra",
            "Nehemiah",
            "Esther",
        ],
        S::Deuterocanonical => &[
            "Tobit",
            "Judith",
            "1Maccabees",
            "2Maccabees",
            "1Esdras",
            "3Maccabees",
            "4Maccabees",
            "PrayerofManasseh",
            "Psalm151",
            "Odes",
        ],
        S::Wisdom => &[
            "Job",
            "Psalms",
            "Proverbs",
            "Ecclesiastes",
            "SongofSolomon",
            "Wisdom",
            "Sirach",
            "Baruch",
            "LetterofJeremiah",
        ],
        S::MajorProphets => &[
            "Isaiah",
            "Jeremiah",
            "Lamentations",
            "Ezekiel",
            "Daniel",
            "Susanna",
            "Bel",
        ],
        S::MinorProphets => &[
            "Hosea",
            "Joel",
            "Amos",
            "Obadiah",
            "Jonah",
            "Micah",
            "Nahum",
            "Habakkuk",
            "Zephaniah",
            "Haggai",
            "Zechariah",
            "Malachi",
        ],
        S::EthiopianCanon => &[
            "Enoch",
            "Jubilees",
            "1Meqabyan",
            "2Meqabyan",
            "3Meqabyan",
            "Tegsas",
            "SirateTsion",
            "Tizaz",
            "Gitsiw",
            "Abtilis",
            "1Dominos",
            "2Dominos",
            "Qalementos",
            "Didasqalia",
        ],
        S::Gospels => &["Matthew", "Mark", "Luke", "John"],
        S::Acts => &["Acts"],
        S::PaulineEpistles => &[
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
        ],
        S::GeneralEpistles => &[
            "Hebrews", "James", "1Peter", "2Peter", "1John", "2John", "3John", "Jude",
        ],
        S::Apocalyptic => &["Revelation"],
        S::Pseudepigrapha => &[
            "PsalmsofSolomon",
            "4Ezra",
            "TestamentsofTheTwelvePatriarchs",
            "2Baruch",
            "3Baruch",
            "AscensionofIsaiah",
            "LifeofAdamandEve",
            "LetterofAristeas",
            "ApocalypseofAbraham",
            "OdesofSolomon",
        ],
    }
}

pub fn filter_by_canon<'a>(books: &'a [BibleBook], canons: &[Canon]) -> Vec<&'a BibleBook> {
    if canons.is_empty() {
        return books.iter().collect();
    }
    books
        .iter()
        .filter(|b| canons.iter().any(|c| b.canons.contains(c)))
        .collect()
}

pub fn filter_by_tradition(books: &[BibleBook], tradition: TextTradition) -> Vec<&BibleBook> {
    books
        .iter()
        .filter(|b| b.text_tradition == tradition)
        .collect()
}

pub fn filter_by_section(books: &[BibleBook], section: BookSection) -> Vec<&BibleBook> {
    books.iter().filter(|b| b.section == section).collect()
}

/// Groups by section; each group is sorted by `canonical_order`.
pub fn group_by_section(books: &[BibleBook]) -> BTreeMap<BookSection, Vec<&BibleBook>> {
    let mut map: BTreeMap<BookSection, Vec<&BibleBook>> = BTreeMap::new();
    for b in books {
        map.entry(b.section).or_default().push(b);
    }
    for v in map.values_mut() {
        v.sort_by_key(|b| b.canonical_order());
    }
    map
}

/// Books in any of `canons`, sorted by canonical order.
pub fn in_canonical_order_for<'a>(
    books: &'a [BibleBook],
    canons: &BTreeSet<Canon>,
) -> Vec<&'a BibleBook> {
    let mut out: Vec<&BibleBook> = books
        .iter()
        .filter(|b| canons.iter().any(|c| b.canons.contains(c)))
        .collect();
    out.sort_by_key(|b| b.canonical_order());
    out
}

/// Protestant canon preset: 66 books.
pub fn protestant_preset() -> BTreeSet<Canon> {
    [P].into_iter().collect()
}

/// Catholic preset as defined in Kotlin (Protestant + Catholic).
pub fn catholic_preset() -> BTreeSet<Canon> {
    [P, C].into_iter().collect()
}

/// Orthodox preset (Protestant + Catholic + Orthodox).
pub fn orthodox_preset() -> BTreeSet<Canon> {
    [P, C, O].into_iter().collect()
}

/// Ethiopian preset: all four canons.
pub fn ethiopian_preset() -> BTreeSet<Canon> {
    [P, C, O, E].into_iter().collect()
}

/// Preset for user preferences. Ethiopian wins over apocrypha when both are set.
pub fn canon_preset_from_preferences(
    show_apocrypha: bool,
    show_ethiopian: bool,
) -> BTreeSet<Canon> {
    if show_ethiopian {
        ethiopian_preset()
    } else if show_apocrypha {
        orthodox_preset()
    } else {
        protestant_preset()
    }
}
