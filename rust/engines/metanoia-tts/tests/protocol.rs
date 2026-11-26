#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::protocol::{parse_request, read_line, write_response, Response};
use metanoia_tts::Error;
use std::io::Cursor;

#[test]
fn request_parser_accepts_a_clone_request() {
    let req = parse_request(
        r#"{"id":"1","text":"hello","voice":"jordan","output":"cache/a.wav","reference_audio":"data/jordan_ref.wav","reference_text":"hello","speed":1.0}"#,
    )
    .unwrap();
    assert_eq!(req.id, "1");
    assert_eq!(req.voice, "jordan");
    assert_eq!(req.reference_audio.as_deref(), Some("data/jordan_ref.wav"));
    assert_eq!(req.seed, None);
}

#[test]
fn request_parser_defaults_voice_and_speed() {
    let req = parse_request(r#"{"id":"2","text":"hi","output":"a.wav"}"#).unwrap();
    assert_eq!(req.voice, "");
    assert!((req.speed - 1.0).abs() < f32::EPSILON);
}

#[test]
fn request_parser_rejects_missing_required_fields() {
    assert!(matches!(
        parse_request(r#"{"id":"1","text":"hello"}"#),
        Err(Error::InvalidRequest)
    ));
}

#[test]
fn request_parser_rejects_empty_required_fields() {
    assert!(matches!(
        parse_request(r#"{"id":"","text":"hello","output":"a.wav"}"#),
        Err(Error::InvalidRequest)
    ));
    assert!(matches!(
        parse_request(r#"{"id":"1","text":"","output":"a.wav"}"#),
        Err(Error::InvalidRequest)
    ));
}

#[test]
fn request_parser_rejects_invalid_speed() {
    assert!(matches!(
        parse_request(r#"{"id":"1","text":"hello","output":"a.wav","speed":0}"#),
        Err(Error::InvalidRequest)
    ));
    assert!(matches!(
        parse_request(r#"{"id":"1","text":"hello","output":"a.wav","speed":-1.5}"#),
        Err(Error::InvalidRequest)
    ));
}

#[test]
fn request_parser_rejects_unknown_fields_like_the_zig_parser() {
    assert!(matches!(
        parse_request(r#"{"id":"1","text":"hello","output":"a.wav","bogus":true}"#),
        Err(Error::InvalidRequest)
    ));
}

#[test]
fn request_parser_rejects_non_json() {
    assert!(matches!(
        parse_request("not json"),
        Err(Error::InvalidRequest)
    ));
}

#[test]
fn line_reader_consumes_delimiters_for_resident_workers() {
    let mut reader = Cursor::new("one\ntwo\n");
    assert_eq!(read_line(&mut reader).unwrap().as_deref(), Some("one"));
    assert_eq!(read_line(&mut reader).unwrap().as_deref(), Some("two"));
    assert_eq!(read_line(&mut reader).unwrap(), None);
}

#[test]
fn line_reader_strips_crlf() {
    let mut reader = Cursor::new("x\r\n");
    assert_eq!(read_line(&mut reader).unwrap().as_deref(), Some("x"));
}

#[test]
fn response_serializes_with_nulls_like_zig() {
    let ok = Response::ok("7", "cache/a.wav", 24_000);
    let mut buf = Vec::new();
    write_response(&mut buf, &ok).unwrap();
    let line = String::from_utf8(buf).unwrap();
    assert!(line.ends_with('\n'));
    assert_eq!(
        line.trim_end(),
        r#"{"id":"7","ok":true,"output":"cache/a.wav","error_message":null,"sample_rate":24000}"#
    );
}

#[test]
fn error_response_roundtrips() {
    let err = Response::error("9", "boom");
    let mut buf = Vec::new();
    write_response(&mut buf, &err).unwrap();
    let back: Response = serde_json::from_slice(buf.trim_ascii_end()).unwrap();
    assert_eq!(back, err);
    assert!(!back.ok);
    assert_eq!(back.error_message.as_deref(), Some("boom"));
}
