#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::{AudioChunk, Engine, NullEngine, SynthRequest, VoiceRef, OUTPUT_SAMPLE_RATE};

fn req(text: &str) -> SynthRequest {
    SynthRequest {
        text: text.to_owned(),
        voice: VoiceRef::new("tommy"),
        seed: Some(42),
        language: "en".to_owned(),
    }
}

#[test]
fn null_engine_is_deterministic_silence() {
    let mut engine = NullEngine;
    let mut first = Vec::new();
    let stats = engine
        .synthesize(
            &req("In the beginning. God created."),
            &mut |c: AudioChunk| {
                first.push(c);
                true
            },
        )
        .unwrap();
    assert!(!stats.cancelled);
    assert_eq!(stats.chunks, first.len());
    assert_eq!(
        stats.samples,
        first.iter().map(|c| c.samples.len()).sum::<usize>()
    );
    assert!(first.iter().all(|c| c.sample_rate == OUTPUT_SAMPLE_RATE));
    assert!(first.iter().all(|c| c.samples.iter().all(|s| *s == 0.0)));

    let mut second = Vec::new();
    engine
        .synthesize(
            &req("In the beginning. God created."),
            &mut |c: AudioChunk| {
                second.push(c);
                true
            },
        )
        .unwrap();
    assert_eq!(first, second);
}

#[test]
fn null_engine_length_scales_with_text() {
    let mut engine = NullEngine;
    let short = engine.synthesize(&req("ab"), &mut |_| true).unwrap();
    let long = engine
        .synthesize(&req("abcdefghij"), &mut |_| true)
        .unwrap();
    assert!(long.samples > short.samples);
    assert!(short.samples > 0);
}

#[test]
fn empty_text_emits_nothing() {
    let mut engine = NullEngine;
    let mut calls = 0usize;
    let stats = engine
        .synthesize(&req("   "), &mut |_| {
            calls += 1;
            true
        })
        .unwrap();
    assert_eq!(calls, 0);
    assert_eq!(stats.chunks, 0);
    assert_eq!(stats.samples, 0);
}

#[test]
fn sink_returning_false_cancels_synthesis() {
    let text = "One sentence here. Another sentence there. And a third one now.";
    let mut engine = NullEngine;
    let mut seen = 0usize;
    let stats = engine
        .synthesize(&req(text), &mut |_| {
            seen += 1;
            false
        })
        .unwrap();
    assert_eq!(seen, 1, "no chunks are emitted after cancellation");
    assert!(stats.cancelled);
    assert_eq!(stats.chunks, 0);
}

#[test]
fn voice_ref_exposes_name() {
    assert_eq!(VoiceRef::new("lennox").name, "lennox");
}
