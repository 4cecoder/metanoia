#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Real-model check: downloads Whisper tiny (once) and verifies real reference clips.
//!
//! Ignored by default (network + ~44 MB + the founder's files). Run with
//! `WHISPER_DATA_DIR=<Application Support/Metanoia> JORDAN_REF_WAV=<wav> JORDAN_REF_TEXT=<text>
//!  JORDAN_TRIMMED_WAV=<wav> JORDAN_TRIMMED_TEXT=<text> cargo test -p metanoia-desktop --test
//!  whisper_real -- --ignored --nocapture`. Files are only read.

use std::path::PathBuf;

use metanoia_asr::verify::Verdict;
use metanoia_desktop::asr_verify::{
    check_voice, whisper_dir, AsrProvider, VoiceOutcome, VoiceToCheck, WhisperProvider,
};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

#[test]
#[ignore = "downloads the Whisper model (network, ~44 MB) and reads the founder's voice files"]
fn real_whisper_flags_the_original_jordan_and_accepts_the_trimmed_one() {
    let data_dir = PathBuf::from(env("WHISPER_DATA_DIR"));
    let provider = WhisperProvider::new(whisper_dir(&data_dir));
    let t = provider
        .acquire(&mut |s| {
            let l = s.label();
            if !l.is_empty() {
                eprintln!("{l}");
            }
        })
        .expect("model downloads and loads");

    let cases = [
        (
            "jordan_ref (original transcript)",
            "JORDAN_REF_WAV",
            "JORDAN_REF_TEXT",
        ),
        (
            "jordan (trimmed, founder transcript)",
            "JORDAN_TRIMMED_WAV",
            "JORDAN_TRIMMED_TEXT",
        ),
    ];
    let mut verdicts = Vec::new();
    for (label, wav, text) in cases {
        let started = std::time::Instant::now();
        let r = check_voice(
            t.as_ref(),
            &VoiceToCheck {
                id: label.into(),
                label: label.into(),
                audio: Some(PathBuf::from(env(wav))),
                text: Some(env(text)),
            },
        );
        eprintln!("{} [{:.1}s]", r.summary(), started.elapsed().as_secs_f32());
        if let VoiceOutcome::Verified { hints, .. } = &r.outcome {
            for h in hints {
                eprintln!("    hint: {h}");
            }
        }
        verdicts.push(r.verdict());
    }
    assert_eq!(
        verdicts[0],
        Some(Verdict::Mismatch),
        "original clip must be flagged"
    );
    assert_eq!(verdicts[1], Some(Verdict::Match), "trimmed clip must match");
}

/// Real-model sweep: verify every clone in a voices.json (read-only). Prints one line per
/// voice with its verdict and hints. Run with `WHISPER_DATA_DIR=<Application Support/Metanoia>`.
#[test]
#[ignore = "downloads the Whisper model and reads the founder's voice files"]
fn real_whisper_checks_every_registered_clone() {
    let data_dir = PathBuf::from(env("WHISPER_DATA_DIR"));
    let provider = WhisperProvider::new(whisper_dir(&data_dir));
    let t = provider.acquire(&mut |_| {}).expect("model loads");
    let raw = std::fs::read_to_string(data_dir.join("voices.json")).expect("voices.json");
    let voices: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&raw).expect("json");
    for (id, v) in voices {
        let audio = v["audio"].as_str().map(|a| data_dir.join(a));
        let text = v["text"].as_str().map(str::to_string);
        let r = check_voice(
            t.as_ref(),
            &VoiceToCheck {
                id: id.clone(),
                label: id.clone(),
                audio,
                text,
            },
        );
        eprintln!("{}", r.summary());
        if let VoiceOutcome::Verified { verdict, hints, .. } = &r.outcome {
            if std::env::var("WHISPER_SHOW_HEARD").is_ok() && *verdict != Verdict::Match {
                if let Some(p) = v["audio"].as_str().map(|a| data_dir.join(a)) {
                    if let Ok(clip) = metanoia_media::read_clip_samples(&p) {
                        let a16 = metanoia_asr::resample_24k_to_16k(&clip.samples);
                        if let Ok(words) = t.transcribe(&a16, Some("en")) {
                            let heard: Vec<&str> = words.iter().map(|w| w.word.as_str()).collect();
                            eprintln!("    heard: {}", heard.join(" "));
                        }
                    }
                }
            }
            for h in hints {
                eprintln!("    hint: {h}");
            }
        }
    }
}
