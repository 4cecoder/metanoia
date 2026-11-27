//! Book order and sections for the reader. The default frame is the Orthodox canon in
//! LXX order, with the Anagignoskomena (deuterocanonical books) shown as their own
//! section rather than labelled "Apocrypha".

/// A section header in the book picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Law,
    History,
    Wisdom,
    Prophets,
    Anagignoskomena,
    Gospels,
    Acts,
    Epistles,
    Revelation,
    Ethiopian,
    Pseudepigrapha,
    Other,
}

impl Section {
    /// Neutral, historic label shown in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Section::Law => "Law",
            Section::History => "History",
            Section::Wisdom => "Wisdom",
            Section::Prophets => "Prophets",
            Section::Anagignoskomena => "Anagignoskomena",
            Section::Gospels => "Gospels",
            Section::Acts => "Acts",
            Section::Epistles => "Epistles",
            Section::Revelation => "Revelation",
            Section::Ethiopian => "Ethiopian canon",
            Section::Pseudepigrapha => "Pseudepigrapha",
            Section::Other => "Other writings",
        }
    }
}

/// Which canon the book list is filtered to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CanonFilter {
    #[default]
    Orthodox,
    Catholic,
    Protestant,
    Ethiopian,
    All,
}

impl CanonFilter {
    /// Parses a settings value (`"orthodox"`, ...). Unknown values fall back to Orthodox.
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "catholic" => Self::Catholic,
            "protestant" => Self::Protestant,
            "ethiopian" => Self::Ethiopian,
            "all" => Self::All,
            _ => Self::Orthodox,
        }
    }

    /// The canon name as stored in `works.canons`, or `None` for [`CanonFilter::All`].
    pub fn canon_name(self) -> Option<&'static str> {
        match self {
            Self::Orthodox => Some("Orthodox"),
            Self::Catholic => Some("Catholic"),
            Self::Protestant => Some("Protestant"),
            Self::Ethiopian => Some("Ethiopian"),
            Self::All => None,
        }
    }
}

use Section as S;

/// LXX / Orthodox reading order (canonical work ids).
pub const ORTHODOX_ORDER: &[(&str, Section)] = &[
    ("Genesis", S::Law),
    ("Exodus", S::Law),
    ("Leviticus", S::Law),
    ("Numbers", S::Law),
    ("Deuteronomy", S::Law),
    ("Joshua", S::History),
    ("Judges", S::History),
    ("Ruth", S::History),
    ("1Samuel", S::History),
    ("2Samuel", S::History),
    ("1Kings", S::History),
    ("2Kings", S::History),
    ("1Chronicles", S::History),
    ("2Chronicles", S::History),
    ("Ezra", S::History),
    ("Nehemiah", S::History),
    ("Esther", S::History),
    ("Job", S::Wisdom),
    ("Psalms", S::Wisdom),
    ("Proverbs", S::Wisdom),
    ("Ecclesiastes", S::Wisdom),
    ("SongofSolomon", S::Wisdom),
    ("Hosea", S::Prophets),
    ("Amos", S::Prophets),
    ("Micah", S::Prophets),
    ("Joel", S::Prophets),
    ("Obadiah", S::Prophets),
    ("Jonah", S::Prophets),
    ("Nahum", S::Prophets),
    ("Habakkuk", S::Prophets),
    ("Zephaniah", S::Prophets),
    ("Haggai", S::Prophets),
    ("Zechariah", S::Prophets),
    ("Malachi", S::Prophets),
    ("Isaiah", S::Prophets),
    ("Jeremiah", S::Prophets),
    ("Lamentations", S::Prophets),
    ("Ezekiel", S::Prophets),
    ("Daniel", S::Prophets),
    ("1Esdras", S::Anagignoskomena),
    ("Tobit", S::Anagignoskomena),
    ("Judith", S::Anagignoskomena),
    ("1Maccabees", S::Anagignoskomena),
    ("2Maccabees", S::Anagignoskomena),
    ("3Maccabees", S::Anagignoskomena),
    ("4Maccabees", S::Anagignoskomena),
    ("Wisdom", S::Anagignoskomena),
    ("Sirach", S::Anagignoskomena),
    ("Baruch", S::Anagignoskomena),
    ("LetterofJeremiah", S::Anagignoskomena),
    ("Susanna", S::Anagignoskomena),
    ("Bel", S::Anagignoskomena),
    ("PrayerofManasseh", S::Anagignoskomena),
    ("Psalm151", S::Anagignoskomena),
    ("Odes", S::Anagignoskomena),
    ("Matthew", S::Gospels),
    ("Mark", S::Gospels),
    ("Luke", S::Gospels),
    ("John", S::Gospels),
    ("Acts", S::Acts),
    ("James", S::Epistles),
    ("1Peter", S::Epistles),
    ("2Peter", S::Epistles),
    ("1John", S::Epistles),
    ("2John", S::Epistles),
    ("3John", S::Epistles),
    ("Jude", S::Epistles),
    ("Romans", S::Epistles),
    ("1Corinthians", S::Epistles),
    ("2Corinthians", S::Epistles),
    ("Galatians", S::Epistles),
    ("Ephesians", S::Epistles),
    ("Philippians", S::Epistles),
    ("Colossians", S::Epistles),
    ("1Thessalonians", S::Epistles),
    ("2Thessalonians", S::Epistles),
    ("1Timothy", S::Epistles),
    ("2Timothy", S::Epistles),
    ("Titus", S::Epistles),
    ("Philemon", S::Epistles),
    ("Hebrews", S::Epistles),
    ("Revelation", S::Revelation),
];

/// Position and section of a work in the Orthodox order. Unlisted works sort after
/// every listed one, by the section implied by their `works.grp` value.
pub fn order_key(work: &str, grp: &str) -> (usize, Section) {
    match ORTHODOX_ORDER.iter().position(|(w, _)| *w == work) {
        Some(i) => (i, ORTHODOX_ORDER[i].1),
        None => {
            let section = match grp {
                "EthiopianCanon" => Section::Ethiopian,
                "Pseudepigrapha" => Section::Pseudepigrapha,
                _ => Section::Other,
            };
            (ORTHODOX_ORDER.len(), section)
        }
    }
}

/// Testament of a work by its Orthodox section.
pub fn is_new_testament(work: &str) -> bool {
    matches!(
        ORTHODOX_ORDER
            .iter()
            .find(|(w, _)| *w == work)
            .map(|(_, s)| *s),
        Some(S::Gospels | S::Acts | S::Epistles | S::Revelation)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_is_lxx_with_anagignoskomena_section() {
        let pos = |w: &str| ORTHODOX_ORDER.iter().position(|(n, _)| *n == w).unwrap();
        assert!(pos("Genesis") < pos("Psalms"));
        assert!(pos("Daniel") < pos("Tobit"));
        assert!(pos("Odes") < pos("Matthew"));
        assert!(pos("Acts") < pos("James") && pos("Jude") < pos("Romans"));
        assert_eq!(
            order_key("Tobit", "Deuterocanonical").1,
            Section::Anagignoskomena
        );
        assert!(is_new_testament("John") && !is_new_testament("Tobit"));
    }

    #[test]
    fn labels_never_say_apocrypha() {
        for (_, s) in ORTHODOX_ORDER {
            assert!(!s.label().contains("Apocrypha"));
        }
    }

    #[test]
    fn default_canon_is_orthodox() {
        assert_eq!(CanonFilter::default(), CanonFilter::Orthodox);
        assert_eq!(CanonFilter::from_name("nonsense"), CanonFilter::Orthodox);
        assert_eq!(
            CanonFilter::from_name("Protestant"),
            CanonFilter::Protestant
        );
    }
}
