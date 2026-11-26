#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{
    ActivityEvent, ActivityKind, ChapterRef, Layer, Location, StudyKind,
};
use metanoia_insights::fold::{fold_all, Derived};
use metanoia_insights::time::{FixedOffset, DAY_MS, HOUR_MS};

const TZ: FixedOffset = FixedOffset { ms: 0 };
const SEC: i64 = 1_000;

fn chapter(
    work: &str,
    chapter: u16,
    witness: &str,
    language: &str,
    layer: Option<Layer>,
) -> ChapterRef {
    ChapterRef {
        work: work.into(),
        chapter,
        witness: witness.into(),
        layer,
        language: language.into(),
        author: None,
    }
}

fn read(ts: i64, view: ChapterRef) -> ActivityEvent {
    ActivityEvent::new(ts, ActivityKind::Read(view))
}

fn compare(ts: i64, witness: &str) -> ActivityEvent {
    ActivityEvent::new(
        ts,
        ActivityKind::Study {
            kind: StudyKind::Compare,
            lemma: None,
            at: Some(Location {
                work: "Psalms".into(),
                chapter: 23,
                verse: Some(1),
            }),
            witness: Some(witness.into()),
        },
    )
}

fn awarded(state: &Derived, id: &str) -> Option<i64> {
    state.achievements.get(id).copied()
}

#[test]
fn reading_the_whole_psalter_awards_once_at_the_last_chapter() {
    let mut events: Vec<ActivityEvent> = (1..=150u16)
        .map(|n| {
            read(
                i64::from(n) * 30 * SEC,
                chapter("Psalms", n, "NKJV", "en", None),
            )
        })
        .collect();
    let last_ts = 150 * 30 * SEC;
    // Re-reading later must not move or repeat the award.
    events.push(read(
        last_ts + 10 * 60 * SEC,
        chapter("Psalms", 1, "NKJV", "en", None),
    ));
    let state = fold_all(&events, &TZ).unwrap();

    assert_eq!(awarded(&state, "psalter"), Some(last_ts));
    assert_eq!(awarded(&state, "first_chapter"), Some(30 * SEC));
    assert_eq!(awarded(&state, "chapters_100"), Some(100 * 30 * SEC));
}

#[test]
fn an_incomplete_psalter_is_not_awarded() {
    let events: Vec<ActivityEvent> = (1..=149u16)
        .map(|n| read(i64::from(n) * SEC, chapter("Psalms", n, "NKJV", "en", None)))
        .collect();
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "psalter"), None);
}

#[test]
fn three_traditions_on_one_verse_awards_at_the_third_witness() {
    let events = [
        compare(SEC, "NKJV"),
        compare(2 * SEC, "LXX"),
        compare(3 * SEC, "NKJV"), // a repeat does not count as a new tradition
    ];
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "three_traditions"), None);

    let mut more = events.to_vec();
    more.push(compare(4 * SEC, "Geez"));
    let state = fold_all(&more, &TZ).unwrap();
    assert_eq!(awarded(&state, "three_traditions"), Some(4 * SEC));
}

#[test]
fn three_witnesses_on_different_verses_do_not_count() {
    let mut events = Vec::new();
    for (i, witness) in ["NKJV", "LXX", "Geez"].into_iter().enumerate() {
        events.push(ActivityEvent::new(
            i as i64 * SEC,
            ActivityKind::Study {
                kind: StudyKind::Compare,
                lemma: None,
                at: Some(Location {
                    work: "Psalms".into(),
                    chapter: 23,
                    verse: Some(i as u16 + 1),
                }),
                witness: Some(witness.into()),
            },
        ));
    }
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "three_traditions"), None);
}

#[test]
fn a_witness_outside_english_and_greek_awards_once() {
    let events = [
        read(SEC, chapter("Genesis", 1, "NKJV", "en", None)),
        read(2 * SEC, chapter("Genesis", 1, "Greek", "grc", None)),
        read(3 * SEC, chapter("Genesis", 1, "Ge'ez", "gez", None)),
        read(4 * SEC, chapter("Genesis", 1, "Syriac", "syr", None)),
    ];
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "first_foreign_witness"), Some(3 * SEC));
}

#[test]
fn a_seven_day_streak_awards_on_the_seventh_day() {
    let events: Vec<ActivityEvent> = (0..7)
        .map(|day| {
            read(
                day * DAY_MS + 12 * HOUR_MS,
                chapter("Psalms", 1, "NKJV", "en", None),
            )
        })
        .collect();
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "streak_7"), Some(6 * DAY_MS + 12 * HOUR_MS));
    assert_eq!(awarded(&state, "streak_30"), None);
}

#[test]
fn a_hundred_lexicon_lookups_award_on_the_hundredth() {
    let events: Vec<ActivityEvent> = (0..100i64)
        .map(|i| {
            ActivityEvent::new(
                i * SEC,
                ActivityKind::Study {
                    kind: StudyKind::Lexicon,
                    lemma: Some("G26".into()),
                    at: None,
                    witness: None,
                },
            )
        })
        .collect();
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "lexicon_100"), Some(99 * SEC));
}

#[test]
fn a_work_from_every_layer_awards_on_the_last_new_layer() {
    let layers = [
        Layer::Orthodox,
        Layer::Ethiopian,
        Layer::SecondTemple,
        Layer::Fathers,
    ];
    let events: Vec<ActivityEvent> = layers
        .into_iter()
        .enumerate()
        .map(|(i, layer)| {
            let work = ["Matthew", "Enoch", "Judith", "Wisdom"][i];
            read(i as i64 * SEC, chapter(work, 1, "w", "en", Some(layer)))
        })
        .collect();
    let state = fold_all(&events, &TZ).unwrap();
    assert_eq!(awarded(&state, "every_layer"), Some(3 * SEC));
}
