#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::activity::{from_telemetry, names, ActivityKind, Layer, StudyKind};
use metanoia_telemetry::{Event, EventKind};

fn record(kind: EventKind, name: &str) -> Event {
    Event::new(1_000, kind, name)
}

#[test]
fn chapter_view_becomes_a_read_with_its_fields() {
    let event = record(EventKind::Screen, names::CHAPTER_VIEW)
        .with_field("work", "Psalms")
        .with_field("chapter", 151)
        .with_field("witness", "LXX")
        .with_field("language", "grc")
        .with_field("layer", "orthodox");
    let mapped = from_telemetry(&event).unwrap();
    let ActivityKind::Read(view) = mapped.kind else {
        panic!("expected a read");
    };
    assert_eq!(mapped.ts_ms, 1_000);
    assert_eq!(view.work, "Psalms");
    assert_eq!(view.chapter, 151);
    assert_eq!(view.witness, "LXX");
    assert_eq!(view.layer, Some(Layer::Orthodox));
    assert_eq!(view.language, "grc");
    assert_eq!(view.author, None);
}

#[test]
fn a_chapter_view_without_a_work_is_ignored() {
    let event = record(EventKind::Screen, names::CHAPTER_VIEW).with_field("chapter", 1);
    assert!(from_telemetry(&event).is_none());
}

#[test]
fn an_unknown_layer_becomes_none_not_an_error() {
    let event = record(EventKind::Screen, names::CHAPTER_VIEW)
        .with_field("work", "Enoch")
        .with_field("chapter", 1)
        .with_field("layer", "mars");
    let ActivityKind::Read(view) = from_telemetry(&event).unwrap().kind else {
        panic!("expected a read");
    };
    assert_eq!(view.layer, None);
}

#[test]
fn dwell_reads_dur_ms_and_rejects_negative_values() {
    let ok = record(EventKind::Metric, names::DWELL).with_dur(45_000.0);
    assert_eq!(
        from_telemetry(&ok).unwrap().kind,
        ActivityKind::Dwell { ms: 45_000 }
    );
    let negative = record(EventKind::Metric, names::DWELL).with_dur(-1.0);
    assert!(from_telemetry(&negative).is_none());
}

#[test]
fn idle_and_background_are_lifecycle_boundaries() {
    let idle = record(EventKind::Lifecycle, names::IDLE);
    let background = record(EventKind::Lifecycle, names::APP_BACKGROUND);
    assert_eq!(from_telemetry(&idle).unwrap().kind, ActivityKind::Idle);
    assert_eq!(
        from_telemetry(&background).unwrap().kind,
        ActivityKind::AppBackground
    );
}

#[test]
fn select_word_is_a_lexicon_lookup_with_its_lemma() {
    let event = record(EventKind::Action, names::SELECT_WORD).with_field("strongs", "G26");
    match from_telemetry(&event).unwrap().kind {
        ActivityKind::Study { kind, lemma, .. } => {
            assert_eq!(kind, StudyKind::Lexicon);
            assert_eq!(lemma.as_deref(), Some("G26"));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn compare_carries_the_verse_and_witness() {
    let event = record(EventKind::Action, names::COMPARE)
        .with_field("work", "Psalms")
        .with_field("chapter", 23)
        .with_field("verse", 1)
        .with_field("witness", "Geez");
    match from_telemetry(&event).unwrap().kind {
        ActivityKind::Study {
            kind, at, witness, ..
        } => {
            assert_eq!(kind, StudyKind::Compare);
            let at = at.unwrap();
            assert_eq!((at.chapter, at.verse), (23, Some(1)));
            assert_eq!(witness.as_deref(), Some("Geez"));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn explicit_study_record_uses_its_kind_field() {
    let event = record(EventKind::Action, names::STUDY).with_field("kind", "interlinear");
    match from_telemetry(&event).unwrap().kind {
        ActivityKind::Study { kind, .. } => assert_eq!(kind, StudyKind::Interlinear),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn navigation_and_other_records_are_not_activity() {
    assert!(from_telemetry(&record(EventKind::Action, "navigate")).is_none());
    assert!(from_telemetry(&record(EventKind::Effect, "load_chapter")).is_none());
    assert!(from_telemetry(&record(EventKind::Log, "anything")).is_none());
}
