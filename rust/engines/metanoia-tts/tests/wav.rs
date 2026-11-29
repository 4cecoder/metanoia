#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::wav;
use std::path::Path;

const TOMMY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/tommy.wav");
const SHAPIRO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/shapiro.wav");

#[test]
fn pcm16_roundtrip_preserves_length_rate_and_values() {
    let input: Vec<f32> = (0..240).map(|i| ((i as f32) / 120.0) - 1.0).collect();
    let bytes = wav::encode_pcm16(&input, 24_000).unwrap();
    assert_eq!(bytes.len(), 44 + input.len() * 2);
    assert_eq!(&bytes[0..4], b"RIFF");
    let (out, rate) = wav::decode_bytes(&bytes).unwrap();
    assert_eq!(rate, 24_000);
    assert_eq!(out.len(), input.len());
    for (a, b) in input.iter().zip(out.iter()) {
        assert!((a - b).abs() < 1.0 / 16_000.0, "{a} vs {b}");
    }
}

#[test]
fn encode_clamps_out_of_range_samples() {
    let bytes = wav::encode_pcm16(&[2.0, -2.0], 24_000).unwrap();
    let (out, _) = wav::decode_bytes(&bytes).unwrap();
    assert!((out[0] - 1.0).abs() < 1e-3);
    assert!((out[1] + 1.0).abs() < 1e-3);
}

#[test]
fn resample_identity_when_rates_match() {
    let input = vec![0.1, 0.2, 0.3];
    assert_eq!(wav::resample_linear(&input, 24_000, 24_000), input);
}

#[test]
fn resample_doubles_length_when_rate_doubles() {
    let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
    let out = wav::resample_linear(&input, 12_000, 24_000);
    assert_eq!(out.len(), 200);
    // Linear interpolation: midpoints land between neighbours.
    assert!((out[1] - 0.5).abs() < 1e-4);
    assert!((out[2] - 1.0).abs() < 1e-4);
}

#[test]
fn resample_handles_empty_input() {
    assert!(wav::resample_linear(&[], 8_000, 24_000).is_empty());
}

#[test]
fn real_stereo_8k_reference_becomes_mono_24k() {
    let (mono24, rate) = wav::load_mono_24k(Path::new(SHAPIRO)).unwrap();
    assert_eq!(rate, wav::OUTPUT_SAMPLE_RATE);
    // shapiro.wav: 0x0007_5324 data bytes, stereo 16-bit => 0x75300 / 4 frames at 8 kHz.
    let frames_8k = 0x0007_5300usize / 4;
    let expected = (frames_8k as f64 * 24_000.0 / 8_000.0).round() as usize;
    assert!(
        mono24.len().abs_diff(expected) <= 1,
        "{} vs {}",
        mono24.len(),
        expected
    );
    assert!(mono24.iter().all(|s| (-1.0..=1.0).contains(s)));
}

#[test]
fn real_mono_24k_reference_reads_without_resampling() {
    let (samples, rate) = wav::read_mono_f32(Path::new(TOMMY)).unwrap();
    assert_eq!(rate, 24_000);
    assert!(!samples.is_empty());
    assert!(samples.iter().any(|s| s.abs() > 0.0));
}

#[test]
fn read_rejects_garbage_bytes() {
    assert!(wav::decode_bytes(b"definitely not riff").is_err());
}
