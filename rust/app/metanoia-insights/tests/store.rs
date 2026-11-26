#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{
    ActivityEvent, ActivityKind, ChapterRef, Layer, Location, StudyKind,
};
use metanoia_insights::error::InsightsError;
use metanoia_insights::fold::fold_all;
use metanoia_insights::store::InsightsDb;
use metanoia_insights::summary::Goals;
use metanoia_insights::time::{FixedOffset, OffsetSchedule, DAY_MS, HOUR_MS};
use proptest::prelude::*;

const WORKS: [&str; 3] = ["Psalms", "Genesis", "Ephraem"];
const WITNESSES: [&str; 3] = ["NKJV", "LXX", "Geez"];
const LANGS: [&str; 3] = ["en", "grc", "gez"];
const BASE: i64 = 1_700_000_000_000;

/// Maps raw random tuples to a mix of every activity kind, timestamps non-decreasing.
fn events_from(raw: &[(u32, u8, u8)]) -> Vec<ActivityEvent> {
    let mut ts = BASE;
    raw.iter()
        .map(|&(delta, selector, pick)| {
            ts += i64::from(delta);
            let p = pick as usize;
            let kind = match selector % 7 {
                0 | 1 => ActivityKind::Read(ChapterRef {
                    work: WORKS[p % 3].into(),
                    chapter: 1 + u16::from(pick % 3),
                    witness: WITNESSES[p % 3].into(),
                    layer: Layer::ALL.get(p % 5).copied(),
                    language: LANGS[p % 3].into(),
                    author: (pick % 4 == 0).then(|| "Ephrem".to_owned()),
                }),
                2 => ActivityKind::Dwell {
                    ms: u64::from(delta) * 3,
                },
                3 => ActivityKind::Study {
                    kind: StudyKind::ALL[p % 6],
                    lemma: (pick % 2 == 0).then(|| format!("G{}", pick % 4)),
                    at: Some(Location {
                        work: "Psalms".into(),
                        chapter: 1 + u16::from(pick % 2),
                        verse: Some(u16::from(pick % 3)),
                    }),
                    witness: Some(WITNESSES[p % 3].into()),
                },
                4 => ActivityKind::Idle,
                5 => ActivityKind::AppBackground,
                _ => ActivityKind::Study {
                    kind: StudyKind::Lexicon,
                    lemma: None,
                    at: None,
                    witness: None,
                },
            };
            ActivityEvent::new(ts, kind)
        })
        .collect()
}

fn fixed() -> FixedOffset {
    FixedOffset { ms: -5 * HOUR_MS }
}

#[test]
fn rebuild_matches_the_in_memory_fold_and_is_idempotent() {
    let events = events_from(&[(5_000, 0, 1), (9_000, 3, 2), (200_000, 2, 0), (1_000, 0, 4)]);
    let tz = fixed();
    let mut db = InsightsDb::open_in_memory().unwrap();
    db.rebuild(&events, &tz).unwrap();
    let first = db.state().unwrap();
    assert_eq!(first, fold_all(&events, &tz).unwrap());

    db.rebuild(&events, &tz).unwrap();
    assert_eq!(db.state().unwrap(), first, "rebuild must not double count");
}

#[test]
fn rebuild_sorts_out_of_order_input() {
    let events = events_from(&[(5_000, 0, 1), (9_000, 0, 2)]);
    let mut reversed = events.clone();
    reversed.reverse();
    let tz = fixed();
    let mut db = InsightsDb::open_in_memory().unwrap();
    db.rebuild(&reversed, &tz).unwrap();
    assert_eq!(db.state().unwrap(), fold_all(&events, &tz).unwrap());
}

#[test]
fn incremental_apply_rejects_events_before_the_high_water_mark() {
    let events = events_from(&[(5_000, 0, 1), (9_000, 0, 2)]);
    let tz = fixed();
    let mut db = InsightsDb::open_in_memory().unwrap();
    db.rebuild(&events, &tz).unwrap();
    let late = events_from(&[(1, 0, 0)]);
    // An event at BASE + 1 precedes the stored last event at BASE + 14_000.
    let err = db.apply_incremental(&late, &tz).unwrap_err();
    assert!(matches!(err, InsightsError::OutOfOrder { .. }));
}

#[test]
fn goals_default_and_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("insights.db");
    {
        let db = InsightsDb::open(&path).unwrap();
        assert_eq!(db.goals().unwrap(), Goals::default());
        db.set_goals(&Goals {
            read_minutes: 30,
            chapters: 4,
            study_actions: 6,
        })
        .unwrap();
    }
    let db = InsightsDb::open(&path).unwrap();
    assert_eq!(db.goals().unwrap().read_minutes, 30);
    assert_eq!(db.goals().unwrap().study_actions, 6);
}

#[test]
fn a_rebuild_keeps_user_goals() {
    let mut db = InsightsDb::open_in_memory().unwrap();
    db.set_goals(&Goals {
        read_minutes: 45,
        chapters: 3,
        study_actions: 5,
    })
    .unwrap();
    db.rebuild(&events_from(&[(1, 0, 0)]), &fixed()).unwrap();
    assert_eq!(db.goals().unwrap().read_minutes, 45);
}

#[test]
fn state_round_trips_through_a_file_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("insights.db");
    let events = events_from(&[(5_000, 0, 1), (9_000, 3, 2), (20_000, 2, 0), (2_000, 0, 5)]);
    let tz = fixed();
    let expected = fold_all(&events, &tz).unwrap();
    {
        let mut db = InsightsDb::open(&path).unwrap();
        db.rebuild(&events, &tz).unwrap();
    }
    let db = InsightsDb::open(&path).unwrap();
    assert_eq!(db.state().unwrap(), expected);
}

#[test]
fn summary_reads_from_the_store() {
    let mut db = InsightsDb::open_in_memory().unwrap();
    let events = events_from(&[(5_000, 0, 1), (9_000, 0, 2)]);
    db.rebuild(&events, &fixed()).unwrap();
    let summary = db.summary(BASE + DAY_MS, &fixed()).unwrap();
    assert!(summary.heatmap.iter().map(|c| c.visits).sum::<u32>() > 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Rebuilding everything equals rebuilding a prefix and applying the rest, for any split,
    /// including splits that land mid-span, and for a timezone with a DST transition.
    #[test]
    fn rebuild_equals_incremental_over_random_splits(
        raw in prop::collection::vec((0u32..400_000, 0u8..8, 0u8..12), 0..60),
        cut_a in 0usize..61,
        cut_b in 0usize..61,
        dst in any::<bool>(),
    ) {
        let events = events_from(&raw);
        let a = cut_a.min(events.len());
        let b = cut_b.min(events.len()).max(a);
        let (first, rest) = events.split_at(a);
        let (second, third) = rest.split_at(b - a);

        let tz: Box<dyn metanoia_insights::time::Timezone> = if dst {
            Box::new(OffsetSchedule::new(
                -5 * HOUR_MS,
                [(BASE + 1_000_000, -4 * HOUR_MS)],
            ))
        } else {
            Box::new(FixedOffset { ms: 0 })
        };
        let tz = tz.as_ref();

        let mut whole = InsightsDb::open_in_memory().unwrap();
        whole.rebuild(&events, tz).unwrap();

        let mut incremental = InsightsDb::open_in_memory().unwrap();
        incremental.rebuild(first, tz).unwrap();
        incremental.apply_incremental(second, tz).unwrap();
        incremental.apply_incremental(third, tz).unwrap();

        let whole_state = whole.state().unwrap();
        prop_assert_eq!(&whole_state, &incremental.state().unwrap());
        prop_assert_eq!(&whole_state, &fold_all(&events, tz).unwrap());
    }
}
