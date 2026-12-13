#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use metanoia_jni::qwen_tts::{
    hardware_info_json, inspect_status, normalize_for_speech, register_voice, PcmSink, QwenSynth,
};
use metanoia_state::Verse;

const ESTHER_8_9: &str = "Then were the king's scribes called at that time in the third month, that is, the month Sivan, on the three and twentieth day thereof; and it was written according to all that Mordecai commanded unto the Jews, and to the lieutenants, and the deputies and rulers of the provinces which are from India unto Ethiopia, an hundred twenty and seven provinces, unto every province according to the writing thereof, and unto every people after their language, and to the Jews according to their writing, and according to their language.";

const HABAKKUK_1_1_TO_6: &[&str] = &[
    "The burden which Habakkuk the prophet did see.[a]",
    "O LORD, how long shall I cry, and thou wilt not hear! even cry out unto thee of violence, and thou wilt not save!",
    "Why dost thou shew me iniquity, and cause me to behold grievance?* for spoiling and violence are before me: and there are that raise up strife and contention.",
    "Therefore the law is slacked, and judgment doth never go forth: for the wicked doth compass about the righteous; therefore wrong judgment proceedeth.",
    "Behold ye among the heathen, and regard, and wonder marvellously: for I will work a work in your days, which ye will not believe, though it be told you.",
    "For, lo, I raise up the Chaldeans, that bitter and hasty nation, which shall march through the breadth of the land, to possess the dwellingplaces that are not theirs.",
];

#[derive(Debug, Default)]
struct MockPcmSink {
    opens: AtomicUsize,
    writes: AtomicUsize,
    drains: AtomicUsize,
    pauses: AtomicUsize,
    resumes: AtomicUsize,
    stops: AtomicUsize,
}

impl PcmSink for MockPcmSink {
    fn open(&self, _sample_rate: u32) {
        self.opens.fetch_add(1, Ordering::SeqCst);
    }

    fn write(&self, _samples: &[i16]) {
        self.writes.fetch_add(1, Ordering::SeqCst);
    }

    fn drain(&self) {
        self.drains.fetch_add(1, Ordering::SeqCst);
    }

    fn pause(&self) {
        self.pauses.fetch_add(1, Ordering::SeqCst);
    }

    fn resume(&self) {
        self.resumes.fetch_add(1, Ordering::SeqCst);
    }

    fn stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
    }
}

fn write_valid_24khz_mono_wav(path: &Path) {
    let num_samples: u32 = 2400; // 0.1 s at 24 kHz
    let data_size = num_samples * 2;
    let mut out = Vec::with_capacity(44 + data_size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_size).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&24_000u32.to_le_bytes());
    out.extend_from_slice(&48_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_size.to_le_bytes());
    for i in 0..num_samples {
        let sample = ((i % 64) as i16).wrapping_mul(128);
        out.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn android_rayon_pcore_pool_initializes_cleanly_and_is_idempotent() {
    let first = metanoia_qwen::cpu::init_performance_rayon_pool();
    let second = metanoia_qwen::cpu::init_performance_rayon_pool();

    assert_eq!(first, second, "P-core rayon pool init must be idempotent");
    assert!(first.total_cores >= 1);
    assert!(
        first.recommended_threads >= 1 && first.recommended_threads <= first.total_cores,
        "recommended_threads={} out of 1..={}",
        first.recommended_threads,
        first.total_cores
    );
    assert!(
        (1..=2).contains(&first.max_prefetch_verses),
        "max_prefetch_verses={} must be in 1..=2",
        first.max_prefetch_verses
    );

    let hw: serde_json::Value = serde_json::from_str(&hardware_info_json()).unwrap();
    assert!(hw["total_cores"].as_u64().unwrap() >= 1);
    assert!(hw["perf_cores"].as_u64().unwrap() >= 1);
}

#[test]
fn android_qwen_synth_stop_and_barge_in_under_20ms() {
    let synth = QwenSynth::default();
    let sink = Arc::new(MockPcmSink::default());
    synth.set_pcm_sink(Some(sink.clone()));

    let verses = vec![Verse {
        number: 1,
        text: "In the beginning was the Word, and the Word was with God.".to_owned(),
    }];
    let emit: metanoia_runtime::Emitter = Arc::new(|_action| {});
    synth.synthesize(verses, "scourby".to_owned(), emit);

    synth.pause();
    synth.resume();

    let t0 = Instant::now();
    synth.stop();
    let elapsed = t0.elapsed();

    assert!(
        elapsed < Duration::from_millis(20),
        "QwenSynth::stop() barge-in took {:?}, expected < 20ms",
        elapsed
    );

    let progress: serde_json::Value = serde_json::from_str(&synth.progress_json()).unwrap();
    assert_eq!(progress["stage"].as_str(), Some("Idle"));
    assert_eq!(progress["active"].as_bool(), Some(false));

    assert!(sink.pauses.load(Ordering::SeqCst) >= 1);
    assert!(sink.resumes.load(Ordering::SeqCst) >= 1);
    assert!(sink.stops.load(Ordering::SeqCst) >= 1);
}

#[test]
fn android_long_passage_esther_and_habakkuk_normalization_and_bounds() {
    assert!(
        ESTHER_8_9.chars().count() >= 520,
        "Esther 8:9 fixture should be the full longest verse"
    );

    let esther_norm = normalize_for_speech(ESTHER_8_9);
    let esther_units = metanoia_tts::chunk::split_units(&esther_norm, 220);
    assert!(
        esther_units.len() >= 3,
        "Esther 8:9 ({} chars) should split into >= 3 bounded units, got {}",
        esther_norm.chars().count(),
        esther_units.len()
    );
    for unit in &esther_units {
        assert!(!unit.is_empty(), "unit must be non-empty");
        assert_eq!(
            unit,
            unit.trim(),
            "unit must have no leading/trailing space"
        );
        assert!(
            unit.chars().count() <= 220,
            "unit exceeded 220 chars ({}): {unit}",
            unit.chars().count()
        );
    }
    let expected_esther_words: Vec<&str> = esther_norm.split_whitespace().collect();
    let actual_esther_words: Vec<&str> = esther_units
        .iter()
        .flat_map(|u| u.split_whitespace())
        .collect();
    assert_eq!(
        actual_esther_words, expected_esther_words,
        "Esther 8:9 chunking must never split mid-word and must preserve all words"
    );

    let habakkuk_joined = HABAKKUK_1_1_TO_6
        .iter()
        .map(|v| normalize_for_speech(v))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(!habakkuk_joined.contains("[a]"));
    assert!(!habakkuk_joined.contains('*'));

    let habakkuk_units = metanoia_tts::chunk::split_units(&habakkuk_joined, 220);
    assert!(habakkuk_units.len() >= 4);
    for unit in &habakkuk_units {
        assert!(!unit.is_empty(), "unit must be non-empty");
        assert_eq!(
            unit,
            unit.trim(),
            "unit must have no leading/trailing space"
        );
        assert!(
            unit.chars().count() <= 220,
            "Habakkuk unit exceeded 220 chars ({}): {unit}",
            unit.chars().count()
        );
    }
    let expected_hab_words: Vec<&str> = habakkuk_joined.split_whitespace().collect();
    let actual_hab_words: Vec<&str> = habakkuk_units
        .iter()
        .flat_map(|u| u.split_whitespace())
        .collect();
    assert_eq!(
        actual_hab_words, expected_hab_words,
        "Habakkuk 1:1-6 chunking must never split mid-word and must preserve all words"
    );
}

#[test]
fn android_voice_clone_staging_rejects_corrupt_wav_without_breaking_existing_voice() {
    let dir = tempfile::tempdir().unwrap();
    let models_dir = dir.path().join("models");
    let voices_dir = dir.path().join("voices");
    let valid_wav = dir.path().join("valid.wav");
    let corrupt_wav = dir.path().join("corrupt.wav");

    write_valid_24khz_mono_wav(&valid_wav);
    std::fs::write(&corrupt_wav, b"NOT_A_VALID_RIFF_WAV_FILE").unwrap();

    let name = register_voice(
        &voices_dir,
        "Scourby",
        &valid_wav,
        Some("In the beginning God created the heaven and the earth."),
    )
    .unwrap();
    assert_eq!(name, "scourby");

    let installed_wav_path = voices_dir.join("scourby.wav");
    let voices_json_path = voices_dir.join("voices.json");
    let original_wav_bytes = std::fs::read(&installed_wav_path).unwrap();
    let original_voices_json = std::fs::read_to_string(&voices_json_path).unwrap();

    let err = register_voice(
        &voices_dir,
        "Scourby",
        &corrupt_wav,
        Some("Corrupt overwrite attempt"),
    )
    .unwrap_err();
    assert!(
        err.contains("invalid WAV"),
        "expected invalid WAV error, got: {err}"
    );

    assert_eq!(
        std::fs::read(&installed_wav_path).unwrap(),
        original_wav_bytes,
        "existing valid voice WAV must remain intact after rejected overwrite"
    );
    assert_eq!(
        std::fs::read_to_string(&voices_json_path).unwrap(),
        original_voices_json,
        "voices.json must remain intact after rejected overwrite"
    );
    assert!(
        !voices_dir.join(".scourby.staging.wav").exists(),
        "staging WAV file must be cleaned up on rejection"
    );

    let status = inspect_status(&models_dir, &voices_dir);
    assert_eq!(status.voices.len(), 1);
    assert_eq!(status.voices[0].name, "scourby");
    assert!(status.voices[0].has_transcript);
}
