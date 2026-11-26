//! Achievement table. Rules are data; each is evaluated after every event and awarded once.
//! Every rule is monotone (once true it stays true), so the awarded timestamp is the first
//! event that made it true, which is the same for rebuild and incremental folds.

use metanoia_core::canon::find_book;

use crate::activity::StudyKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// At least `n` distinct chapters, across all works.
    ChaptersRead { n: u64 },
    /// Every chapter of `work` (chapter count from the canon table).
    ReadAllChapters { work: &'static str },
    /// A chapter read in a language not listed in `exclude_languages`.
    ForeignWitness {
        exclude_languages: &'static [&'static str],
    },
    /// `n` distinct witnesses compared on one verse.
    CompareWitnesses { n: u64 },
    /// Works read from at least `n` layers.
    LayersRead { n: u64 },
    /// Longest streak of at least `days`.
    Streak { days: u64 },
    /// At least `n` study actions of `kind`.
    StudyActions { kind: StudyKind, n: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AchievementSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub rule: Rule,
}

const NON_FOREIGN: &[&str] = &["en", "grc"];

pub const ACHIEVEMENTS: &[AchievementSpec] = &[
    AchievementSpec {
        id: "first_chapter",
        title: "First chapter",
        rule: Rule::ChaptersRead { n: 1 },
    },
    AchievementSpec {
        id: "psalter",
        title: "Read all of the Psalter",
        rule: Rule::ReadAllChapters { work: "Psalms" },
    },
    AchievementSpec {
        id: "first_foreign_witness",
        title: "First non-English, non-Greek text",
        rule: Rule::ForeignWitness {
            exclude_languages: NON_FOREIGN,
        },
    },
    AchievementSpec {
        id: "three_traditions",
        title: "Compared 3 traditions on one verse",
        rule: Rule::CompareWitnesses { n: 3 },
    },
    AchievementSpec {
        id: "streak_7",
        title: "7-day streak",
        rule: Rule::Streak { days: 7 },
    },
    AchievementSpec {
        id: "streak_30",
        title: "30-day streak",
        rule: Rule::Streak { days: 30 },
    },
    AchievementSpec {
        id: "every_layer",
        title: "Read a work from every layer",
        rule: Rule::LayersRead { n: 4 },
    },
    AchievementSpec {
        id: "lexicon_100",
        title: "100 lexicon lookups",
        rule: Rule::StudyActions {
            kind: StudyKind::Lexicon,
            n: 100,
        },
    },
    AchievementSpec {
        id: "chapters_100",
        title: "100 chapters read",
        rule: Rule::ChaptersRead { n: 100 },
    },
];

/// Chapter count of a canonical work, if the canon table knows it.
pub fn chapter_count(work: &str) -> Option<u64> {
    find_book(work).map(|book| u64::from(book.chapters))
}
