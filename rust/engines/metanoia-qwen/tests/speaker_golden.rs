//! Speaker-encoder goldens: WAV parsing, resampling, mel front end, and the
//! ECAPA forward against the qwentts.cpp oracle (`tests/golden/clone_jordan`).
//!
//! Non-ignored tests need no model. The `#[ignore]` tests need the talker GGUF
//! from `METANOIA_MODEL_DIR` (default: the Application Support models/qwen3 dir)
//! and run with `cargo test --release -p metanoia-qwen --test speaker_golden -- --ignored`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use metanoia_qwen::audio::{parse_wav, read_mono, read_wav, resample, to_mono_at};
use metanoia_qwen::mel::{
    hann_periodic, mel_filterbank, reflect_pad_1d, MelConstants, SPEAKER_MEL,
};
use metanoia_qwen::speaker::{SpeakerEncoder, SPEAKER_SAMPLE_RATE};
use metanoia_qwen::GgufFile;

const TALKER: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
const REF_SAMPLES: usize = 360_000;
/// The oracle's audio-input dump is truncated to a multiple of the 12 Hz codec hop (1920).
const AUDIO_INPUT_SAMPLES: usize = 359_040;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn golden(name: &str) -> PathBuf {
    manifest().join("tests/golden/clone_jordan").join(name)
}

fn jordan_wav() -> PathBuf {
    manifest().join("../../../data/jordan_ref.wav")
}

fn model_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

/// Reads a golden `.bin`: int32 ndims, int32 shape[ndims], float32 data (LE).
fn read_bin(path: &Path) -> (Vec<usize>, Vec<f32>) {
    let b = std::fs::read(path).unwrap();
    let i32_at = |p: usize| i32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
    let nd = i32_at(0) as usize;
    let shape: Vec<usize> = (0..nd).map(|i| i32_at(4 + 4 * i) as usize).collect();
    let off = 4 + 4 * nd;
    let n: usize = shape.iter().product();
    let data = (0..n)
        .map(|i| {
            let p = off + 4 * i;
            f32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
        })
        .collect();
    (shape, data)
}

fn tensors_json() -> serde_json::Value {
    let text = std::fs::read_to_string(golden("tensors.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn json_f64s(v: &serde_json::Value, key: &str) -> Vec<f32> {
    v[key]["first8"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap() as f32)
        .collect()
}

fn json_l2(v: &serde_json::Value, key: &str) -> f64 {
    v[key]["l2"].as_f64().unwrap()
}

fn max_abs_err(got: &[f32], want: &[f32]) -> f32 {
    assert_eq!(got.len(), want.len(), "length mismatch");
    got.iter()
        .zip(want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

fn l2(v: &[f32]) -> f64 {
    v.iter()
        .map(|&x| (x as f64) * (x as f64))
        .sum::<f64>()
        .sqrt()
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (*x as f64) * (*y as f64))
        .sum();
    dot / (l2(a) * l2(b))
}

#[test]
fn wav_parser_reads_jordan_reference() {
    let wav = read_wav(jordan_wav()).unwrap();
    assert_eq!(wav.sample_rate, 24_000);
    assert_eq!(wav.channels.len(), 1);
    assert_eq!(wav.channels[0].len(), REF_SAMPLES);
    // PCM16 scale is x / 32768, so every sample is a multiple of 2^-15.
    assert!(wav.channels[0].iter().all(|s| (s * 32768.0).fract() == 0.0));
    // Matches the oracle's audio-input golden (resampled mono, already 24 kHz).
    let v = tensors_json();
    let mono = to_mono_at(&wav, SPEAKER_SAMPLE_RATE).unwrap();
    assert_eq!(mono.len(), REF_SAMPLES);
    let first8 = json_f64s(&v, "audio-input");
    assert!(max_abs_err(&mono[..8], &first8) < 1e-9);
    let rel_l2 = l2(&mono[..AUDIO_INPUT_SAMPLES]);
    let rel = (rel_l2 - json_l2(&v, "audio-input")).abs() / json_l2(&v, "audio-input");
    assert!(rel < 1e-6, "audio-input l2 relative error {rel}");
}

#[test]
fn wav_parser_handles_float_stereo_and_rejects_garbage() {
    // Hand-built 2-frame stereo float32 WAV: L = [0.5, -1.0], R = [0.25, 1.0].
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36u32 + 16).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&8000u32.to_le_bytes());
    b.extend_from_slice(&64000u32.to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&16u32.to_le_bytes());
    for s in [0.5f32, 0.25, -1.0, 1.0] {
        // interleaved L, R per frame: frame0 = (0.5, 0.25), frame1 = (-1.0, 1.0)
        b.extend_from_slice(&s.to_le_bytes());
    }
    let w = parse_wav(&b).unwrap();
    assert_eq!(w.sample_rate, 8000);
    assert_eq!(w.channels, vec![vec![0.5, -1.0], vec![0.25, 1.0]]);
    let mono = to_mono_at(&w, 8000).unwrap();
    assert_eq!(mono, vec![0.375, 0.0]);

    assert!(parse_wav(b"not a wav at all").is_err());
}

#[test]
fn wav_read_mono_reports_missing_file() {
    assert!(read_mono(manifest().join("does-not-exist.wav"), 24_000).is_err());
}

#[test]
fn resample_passthrough_and_length() {
    let x = [0.1f32, -0.2, 0.3];
    assert_eq!(resample(&x, 24_000, 24_000).unwrap(), x.to_vec());
    // 8 kHz -> 24 kHz: ceil(24000 * n / 8000) samples.
    let up = resample(&[0.0f32; 5], 8_000, 24_000).unwrap();
    assert_eq!(up.len(), 15);
    // 44.1 kHz -> 24 kHz: ceil(24000 * 10 / 44100) = 6 samples.
    assert_eq!(resample(&[0.0f32; 10], 44_100, 24_000).unwrap().len(), 6);
    assert!(resample(&[], 8_000, 24_000).is_err());
}

#[test]
fn resample_impulse_matches_hand_values() {
    // 48 kHz -> 24 kHz: gcd 24000, orig 2, new 1, base 0.99, width 13, K 28.
    // Impulse at 0: out[0] = kernel[13] = (base / orig) * hann-sinc(0) = 0.495.
    // out[1] = kernel[11] (t = -0.99) = sinc(0.99 pi) * cos^2(0.99 pi / 12) * 0.495.
    let mut x = vec![0f32; 8];
    x[0] = 1.0;
    let y = resample(&x, 48_000, 24_000).unwrap();
    assert_eq!(y.len(), 4);
    assert!((y[0] - 0.495).abs() < 1e-6, "out[0] = {}", y[0]);
    assert!((y[1] - 0.004_670_81).abs() < 1e-6, "out[1] = {}", y[1]);
}

#[test]
fn resample_preserves_dc_in_the_interior() {
    let x = vec![1.0f32; 400];
    let y = resample(&x, 16_000, 24_000).unwrap();
    assert_eq!(y.len(), 600);
    for &v in &y[60..540] {
        assert!((v - 1.0).abs() < 1e-3, "interior sample {v}");
    }
}

#[test]
fn reflect_pad_matches_torch_reflect() {
    let p = reflect_pad_1d(&[1.0, 2.0, 3.0, 4.0], 2).unwrap();
    assert_eq!(p, vec![3.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 2.0]);
    assert!(reflect_pad_1d(&[1.0, 2.0], 2).is_err());
}

#[test]
fn hann_window_values() {
    let h = hann_periodic(1024);
    assert_eq!(h.len(), 1024);
    assert_eq!(h[0], 0.0);
    assert!((h[256] - 0.5).abs() < 1e-7);
    assert!((h[512] - 1.0).abs() < 1e-7);
    // Periodic: the window does not return to zero at index N.
    assert!((h[1] - 0.5 * (1.0 - (2.0 * std::f64::consts::PI / 1024.0).cos() as f32)).abs() < 1e-7);
    // Matches the oracle's mel-hann golden.
    let (shape, want) = read_bin(&golden("mel-hann.bin"));
    assert_eq!(shape, vec![1024]);
    assert!(
        max_abs_err(&h, &want) < 1e-7,
        "hann err {}",
        max_abs_err(&h, &want)
    );
}

#[test]
fn mel_filterbank_shape_and_properties() {
    let cfg = SPEAKER_MEL;
    let fb = mel_filterbank(&cfg);
    assert_eq!(fb.len(), 128 * 513);
    assert!(fb.iter().all(|&w| w >= 0.0 && w.is_finite()));
    // Each filter is non-empty and has a bounded peak after Slaney area normalization.
    for m in 0..128 {
        let row = &fb[m * 513..(m + 1) * 513];
        let sum: f32 = row.iter().sum();
        assert!(sum > 0.0, "filter {m} is empty");
    }
    // Filters with a 0 Hz lower edge start at bin 0 only through the zero point.
    assert_eq!(fb[0], 0.0);
    // The oracle dumps the basis as well; its l2 and first values must match.
    let v = tensors_json();
    let l2_fb = l2(&fb);
    let rel = (l2_fb - json_l2(&v, "mel-basis")).abs() / json_l2(&v, "mel-basis");
    assert!(rel < 1e-5, "mel-basis l2 relative error {rel}");
    assert!(max_abs_err(&fb[..8], &json_f64s(&v, "mel-basis")) < 1e-6);
}

#[test]
fn log_mel_constants_have_expected_sizes() {
    let c = MelConstants::new(SPEAKER_MEL);
    assert_eq!(c.dft_real.len(), 513 * 1024);
    assert_eq!(c.dft_imag.len(), 513 * 1024);
    // DC row of the cosine matrix is all ones; of the sine matrix all zeros.
    assert!(c.dft_real[..1024].iter().all(|&v| v == 1.0));
    assert!(c.dft_imag[..1024].iter().all(|&v| v == 0.0));
    // Silence has magnitude sqrt(1e-9) per bin, so the log-mel is finite and
    // identical across frames.
    let mel = c.log_mel(&vec![0.0f32; 1024 + 256]).unwrap();
    assert_eq!(mel.len(), 2 * 128);
    assert!(mel.iter().all(|v| v.is_finite()));
    assert!(mel[..128] == mel[128..]);
}

#[test]
#[ignore = "needs the real talker GGUF (METANOIA_MODEL_DIR)"]
fn speaker_forward_matches_oracle_goldens() {
    let t0 = std::time::Instant::now();
    let g = GgufFile::open(model_dir().join(TALKER)).expect("open talker gguf");
    let enc = SpeakerEncoder::load(&g)
        .expect("load speaker encoder")
        .expect("Base checkpoint has spk_enc");
    let load_ms = t0.elapsed().as_millis();
    assert_eq!(enc.embedding_dim(), 1024);

    let audio = read_mono(jordan_wav(), SPEAKER_SAMPLE_RATE).unwrap();
    assert_eq!(audio.len(), REF_SAMPLES);
    let t1 = std::time::Instant::now();
    let trace = enc.trace(&audio).expect("speaker forward");
    let fwd_ms = t1.elapsed().as_millis();
    let v = tensors_json();

    // Mel: no full mel golden is stored, so check the oracle's first frame and l2.
    assert_eq!(trace.n_frames, 1406);
    let mel_err = max_abs_err(&trace.mel[..8], &json_f64s(&v, "mel-spk"));
    let mel_rel = (l2(&trace.mel) - json_l2(&v, "mel-spk")).abs() / json_l2(&v, "mel-spk");
    println!("mel-spk: first8 max_abs_err {mel_err:.3e}, l2 relative err {mel_rel:.3e}");
    assert!(mel_err < 1e-6, "mel first8 err {mel_err}");
    assert!(mel_rel < 1e-6, "mel l2 relative err {mel_rel}");

    // Bisection checkpoints: frontend, block3, mfa (first8 and l2).
    for (key, data) in [
        ("spk-frontend", &trace.frontend),
        ("spk-block3", &trace.block3),
        ("spk-mfa", &trace.mfa),
    ] {
        let rel = (l2(data) - json_l2(&v, key)).abs() / json_l2(&v, key);
        let err = max_abs_err(&data[..8], &json_f64s(&v, key));
        println!("{key}: first8 max_abs_err {err:.3e}, l2 relative err {rel:.3e}");
        assert!(err < 1e-6, "{key} first8 err {err}");
        assert!(rel < 1e-6, "{key} l2 relative err {rel}");
    }

    // Attentive statistics pooling against the golden dump.
    let (asp_shape, asp_want) = read_bin(&golden("spk-asp.bin"));
    assert_eq!(asp_shape, vec![1, 3072]);
    let asp_err = max_abs_err(&trace.asp, &asp_want);
    println!("spk-asp: max_abs_err {asp_err:.3e}");

    // Final embedding.
    let (emb_shape, emb_want) = read_bin(&golden("spk-emb.bin"));
    assert_eq!(emb_shape, vec![1024]);
    let emb_err = max_abs_err(&trace.embedding, &emb_want);
    let cos = cosine(&trace.embedding, &emb_want);
    println!(
        "spk-emb: max_abs_err {emb_err:.3e}, cosine {cos:.9}; load {load_ms} ms, forward {fwd_ms} ms"
    );
    assert!(cos > 0.999_999_99, "embedding cosine {cos}");
    assert!(emb_err < 1e-6, "embedding max_abs_err {emb_err}");
    assert!(asp_err < 1e-6, "asp max_abs_err {asp_err}");
}

#[test]
#[ignore = "needs the real GGUF models (METANOIA_MODEL_DIR)"]
fn clone_codes_match_oracle_with_rust_speaker_encoder() {
    use metanoia_qwen::pipeline::{
        read_ref_codes_bin, Frame, LoadOptions, QwenTts, SynthParams, Voice,
    };

    const TEXT: &str = "In the beginning God created the heavens and the earth.";
    const REF_TEXT: &str = "Look around and see what bugs you in your room.  Do I like this room?  No, it bugs me.  Why?  It's dusty there and the carpet's dirty  and that corner's kind of ugly  and the light there isn't very good.";

    let mut tts = QwenTts::load(&model_dir(), &LoadOptions::default()).expect("load QwenTts");
    let ref_codes = read_ref_codes_bin(&golden("ref-codes.bin")).expect("read ref-codes");
    let voice = Voice::Clone {
        ref_wav: jordan_wav(),
        ref_text: Some(REF_TEXT.into()),
        ref_codes: Some(ref_codes),
        ref_speaker: None,
    };
    let params = SynthParams {
        max_new: 512,
        language: "English".into(),
        ..SynthParams::default()
    };
    let stats = tts
        .synthesize(TEXT, &voice, &params, |_| true)
        .expect("clone synthesize");

    let (_, raw_codes) = read_bin(&golden("codes-full.bin"));
    let want: Vec<Frame> = raw_codes
        .chunks_exact(16)
        .map(|c| {
            let mut f = [0u32; 16];
            for (dst, &v) in f.iter_mut().zip(c) {
                *dst = v as u32;
            }
            f
        })
        .collect();

    let prefix = stats
        .codes
        .iter()
        .zip(&want)
        .take_while(|(a, b)| a == b)
        .count();
    println!(
        "clone codes: rust {} frames vs oracle {} frames, identical leading frames {prefix}/{}",
        stats.codes.len(),
        want.len(),
        want.len()
    );
    assert_eq!(stats.codes, want, "clone codes drifted from oracle");
}
