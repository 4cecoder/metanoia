#![cfg(feature = "net")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::remote::{build_generate_request, RemoteEngine, Transport, DEFAULT_EMOTION};
use metanoia_tts::{wav, AudioChunk, Engine, Error, SynthRequest, VoiceRef, OUTPUT_SAMPLE_RATE};
use std::collections::VecDeque;
use std::time::Duration;

#[derive(Debug, Default)]
struct FakeTransport {
    calls: Vec<(String, String)>,
    replies: VecDeque<metanoia_tts::Result<Vec<u8>>>,
}

impl Transport for FakeTransport {
    fn post_json(&mut self, url: &str, body: &str) -> metanoia_tts::Result<Vec<u8>> {
        self.calls.push((url.to_owned(), body.to_owned()));
        self.replies
            .pop_front()
            .unwrap_or_else(|| Err(Error::Transport("no canned reply".into())))
    }
}

fn canned_wav() -> Vec<u8> {
    // 16 kHz input so the engine has to resample to 24 kHz.
    let samples: Vec<f32> = (0..1600).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    wav::encode_pcm16(&samples, 16_000).unwrap()
}

fn req(text: &str) -> SynthRequest {
    SynthRequest {
        text: text.to_owned(),
        voice: VoiceRef::new("Jordan"),
        seed: Some(7),
        language: "en".to_owned(),
    }
}

fn engine_with(replies: Vec<metanoia_tts::Result<Vec<u8>>>) -> RemoteEngine<FakeTransport> {
    let transport = FakeTransport {
        calls: Vec::new(),
        replies: replies.into(),
    };
    RemoteEngine::new("http://127.0.0.1:8000/", transport).with_retry_delay(Duration::ZERO)
}

#[test]
fn generate_body_matches_tts_server_schema() {
    let body = build_generate_request(&req("hello"), "hello");
    let json: serde_json::Value = serde_json::to_value(&body).unwrap();
    assert_eq!(json["text"], "hello");
    assert_eq!(json["voice"], "Jordan");
    assert_eq!(json["speed"], 1.0);
    assert_eq!(json["emotion"], DEFAULT_EMOTION);
    assert_eq!(json["mode"], "base");
    assert_eq!(json["force_refresh"], false);
    assert_eq!(json["temperature"], 0.5);
    assert_eq!(json["cfg_scale"], 2.0);
    assert!(json.get("seed").is_none(), "server has no seed field");
}

#[test]
fn posts_one_generate_request_per_unit_to_normalized_url() {
    let mut engine = engine_with(vec![Ok(canned_wav()), Ok(canned_wav())]);
    let mut chunks: Vec<AudioChunk> = Vec::new();
    let stats = engine
        .synthesize(&req("First sentence. Second sentence."), &mut |c| {
            chunks.push(c);
            true
        })
        .unwrap();
    assert_eq!(stats.chunks, 1, "two short sentences pack into one unit");
    let calls = &engine.transport().calls;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "http://127.0.0.1:8000/generate");
    assert!(calls[0]
        .1
        .contains("\"text\":\"First sentence. Second sentence.\""));
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].sample_rate, OUTPUT_SAMPLE_RATE);
    assert!(!chunks[0].samples.is_empty());
}

#[test]
fn long_text_is_sent_as_multiple_units_in_order() {
    let text = "Alpha beta gamma. ".repeat(60);
    let mut engine = engine_with((0..10).map(|_| Ok(canned_wav())).collect());
    let stats = engine.synthesize(&req(&text), &mut |_| true).unwrap();
    assert!(stats.chunks > 1);
    let calls = &engine.transport().calls;
    assert_eq!(calls.len(), stats.chunks);
    for (_, body) in calls {
        assert!(body.contains("\"voice\":\"Jordan\""));
    }
}

#[test]
fn transport_failures_are_retried_up_to_three_attempts() {
    let mut engine = engine_with(vec![
        Err(Error::Transport("refused".into())),
        Err(Error::Transport("refused".into())),
        Ok(canned_wav()),
    ]);
    let stats = engine
        .synthesize(&req("hello there"), &mut |_| true)
        .unwrap();
    assert_eq!(stats.chunks, 1);
    assert_eq!(engine.transport().calls.len(), 3);
}

#[test]
fn gives_up_after_three_failed_attempts() {
    let mut engine = engine_with(vec![
        Err(Error::Transport("1".into())),
        Err(Error::Transport("2".into())),
        Err(Error::Transport("3".into())),
    ]);
    let result = engine.synthesize(&req("hello there"), &mut |_| true);
    assert!(matches!(result, Err(Error::Transport(_))));
    assert_eq!(engine.transport().calls.len(), 3);
}

#[test]
fn undecodable_response_is_an_error_not_silence() {
    let mut engine = engine_with(vec![Ok(b"<html>oops</html>".to_vec())]);
    assert!(engine
        .synthesize(&req("hello there"), &mut |_| true)
        .is_err());
}

#[test]
fn cancellation_stops_further_requests() {
    let text = "Alpha beta gamma. ".repeat(60);
    let mut engine = engine_with((0..10).map(|_| Ok(canned_wav())).collect());
    let stats = engine.synthesize(&req(&text), &mut |_| false).unwrap();
    assert!(stats.cancelled);
    assert_eq!(engine.transport().calls.len(), 1);
}
