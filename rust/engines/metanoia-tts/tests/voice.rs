#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::voice::VoiceRegistry;
use std::path::Path;

const VOICES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/voices.json");
const BASE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

#[test]
fn loads_real_voices_json() {
    let reg = VoiceRegistry::load(Path::new(VOICES), Path::new(BASE)).unwrap();
    let names = reg.names();
    assert_eq!(names.len(), 17);
    assert!(names.contains(&"tommy"));
    assert!(names.contains(&"trump"));
}

#[test]
fn names_are_sorted() {
    let reg = VoiceRegistry::load(Path::new(VOICES), Path::new(BASE)).unwrap();
    let names = reg.names();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
    assert_eq!(names.first().copied(), Some("aiden"));
}

#[test]
fn cloned_voice_resolves_audio_relative_to_base_dir() {
    let reg = VoiceRegistry::load(Path::new(VOICES), Path::new(BASE)).unwrap();
    let jordan = reg.get("jordan").unwrap();
    assert_eq!(jordan.name, "jordan");
    assert_eq!(jordan.mode, "speedy");
    assert!(jordan
        .reference_text
        .as_deref()
        .unwrap()
        .starts_with("Look around"));
    let audio = jordan.reference_audio.as_deref().unwrap();
    assert!(audio.is_file());
    assert!(audio.ends_with("data/jordan_ref.wav"));
}

#[test]
fn custom_voice_has_no_reference() {
    let reg = VoiceRegistry::load(Path::new(VOICES), Path::new(BASE)).unwrap();
    let ryan = reg.get("ryan").unwrap();
    assert_eq!(ryan.mode, "custom");
    assert!(ryan.reference_audio.is_none());
    assert!(ryan.reference_text.is_none());
}

#[test]
fn lookup_is_case_insensitive() {
    let reg = VoiceRegistry::load(Path::new(VOICES), Path::new(BASE)).unwrap();
    assert!(reg.get("TOMMY").is_some());
    assert!(reg.get("Uncle_Fu").is_some());
    assert!(reg.get("nobody").is_none());
}

#[test]
fn missing_reference_file_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("voices.json");
    std::fs::write(
        &json,
        r#"{"ghost":{"audio":"nope.wav","text":"hi","mode":"speedy"}}"#,
    )
    .unwrap();
    assert!(VoiceRegistry::load(&json, dir.path()).is_err());
}

#[test]
fn non_wav_reference_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.wav"), b"not a wav at all").unwrap();
    let json = dir.path().join("voices.json");
    std::fs::write(
        &json,
        r#"{"bad":{"audio":"bad.wav","text":"hi","mode":"speedy"}}"#,
    )
    .unwrap();
    assert!(VoiceRegistry::load(&json, dir.path()).is_err());
}

#[test]
fn malformed_json_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("voices.json");
    std::fs::write(&json, "[1,2,3]").unwrap();
    assert!(VoiceRegistry::load(&json, dir.path()).is_err());
}
