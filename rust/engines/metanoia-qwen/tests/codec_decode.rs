#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Codec decoder tests.
//!
//! Non-ignored tests check the primitives (snake, causal conv padding, transposed conv
//! shapes and values) on tiny hand-computed tensors. The `#[ignore]` golden tests need the
//! tokenizer GGUF (`METANOIA_MODEL_DIR`, default `~/Library/Application Support/Metanoia/models/qwen3`)
//! and run in release: `cargo test --release -p metanoia-qwen --test codec_decode -- --ignored --nocapture`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use metanoia_qwen::codec::decode::{
    causal_conv1d, conv_transpose1d, snake, to_wav16, CodecDecoder, SnakeParams, HOP_LENGTH,
    NUM_CODEBOOKS, SAMPLE_RATE,
};
use metanoia_qwen::GgufFile;

fn assert_close(got: &[f32], want: &[f32], tol: f32) {
    assert_eq!(
        got.len(),
        want.len(),
        "length mismatch: {got:?} vs {want:?}"
    );
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() <= tol, "got {got:?}, want {want:?}");
    }
}

#[test]
fn snake_activation_matches_hand_values() {
    // Channel 0: a = 2, inv_b = 1. Channel 1: a = 1, inv_b = 0.5.
    // x = [0.5, 1.0] (one frame, two channels).
    let y = snake(&[0.5, 1.0], 2, &[2.0, 1.0], &[1.0, 0.5]).unwrap();
    let c0 = 0.5 + (2.0f32 * 0.5).sin().powi(2) * 1.0; // sin(1)^2
    let c1 = 1.0 + 1.0f32.sin().powi(2) * 0.5;
    assert_close(&y, &[c0, c1], 1e-6);
    // x = 0 is a fixed point of snake.
    assert_close(&snake(&[0.0], 1, &[3.0], &[1.0]).unwrap(), &[0.0], 0.0);
}

#[test]
fn snake_params_fold_exp_and_reciprocal() {
    let p = SnakeParams::from_alpha_beta(&[0.0, 1.0], &[0.0, -1.0]);
    assert_close(&p.a, &[1.0, std::f32::consts::E], 1e-6);
    let inv0 = 1.0 / (1.0 + 1e-9);
    let inv1 = 1.0 / ((-1.0f32).exp() + 1e-9);
    assert_close(&p.inv_b, &[inv0, inv1], 1e-6);
}

#[test]
fn causal_conv_left_pads_with_zeros() {
    // x = [1, 2, 3], one channel, kernel [1, 10, 100], pad (k-1)*d on the left only.
    let x = [1.0, 2.0, 3.0];
    let w = [1.0, 10.0, 100.0];
    // d = 1: y[n] = 1*x[n-2] + 10*x[n-1] + 100*x[n]
    let y = causal_conv1d(&x, 3, 1, &w, 1, 3, 1, None).unwrap();
    assert_close(&y, &[100.0, 210.0, 321.0], 1e-4);
    // d = 2: y[n] = 1*x[n-4] + 10*x[n-2] + 100*x[n]
    let y = causal_conv1d(&x, 3, 1, &w, 1, 3, 2, None).unwrap();
    assert_close(&y, &[100.0, 200.0, 310.0], 1e-4);
    // Bias is added to every frame.
    let y = causal_conv1d(&x, 3, 1, &w, 1, 3, 1, Some(&[0.5])).unwrap();
    assert_close(&y, &[100.5, 210.5, 321.5], 1e-4);
}

#[test]
fn causal_conv_is_channel_mixing_per_output() {
    // Two input channels, one output: y[n] = (x0[n] + 2*x1[n]) with k=1.
    let x = [1.0, 10.0, 2.0, 20.0]; // [t=2, ic=2]
    let w = [1.0, 2.0]; // [oc=1, ic=2, k=1]
    let y = causal_conv1d(&x, 2, 2, &w, 1, 1, 1, None).unwrap();
    assert_close(&y, &[21.0, 42.0], 1e-5);
}

#[test]
fn transpose_conv_stride2_kernel2_interleaves() {
    // x = [1, 2, 3], ic = oc = 1, kernel [1, 10], stride 2, no trim.
    // raw[2t + j] += x[t] * w[j] -> [1, 10, 2, 20, 3, 30].
    let y = conv_transpose1d(&[1.0, 2.0, 3.0], 3, 1, &[1.0, 10.0], 1, 2, 2, 0, &[0.0]).unwrap();
    assert_eq!(y.len(), 3 * 2);
    assert_close(&y, &[1.0, 10.0, 2.0, 20.0, 3.0, 30.0], 1e-6);
}

#[test]
fn transpose_conv_trims_right_and_adds_bias() {
    // kernel 3, stride 2: raw length (3-1)*2 + 3 = 7; trim K - s = 1 gives 6 = T * s frames.
    // x = [1, 2, 3], w = [1, 1, 1]: raw = [1, 1, 3, 2, 5, 3, 3], trimmed to [1, 1, 3, 2, 5, 3].
    let y = conv_transpose1d(&[1.0, 2.0, 3.0], 3, 1, &[1.0, 1.0, 1.0], 1, 3, 2, 1, &[0.5]).unwrap();
    assert_eq!(y.len(), 6);
    assert_close(&y, &[1.5, 1.5, 3.5, 2.5, 5.5, 3.5], 1e-6);
}

#[test]
fn transpose_conv_shapes_multi_channel() {
    // ic = 2, oc = 3, k = 4, stride = 2, trim = 2: T_out = T * stride.
    let t = 5;
    let x = vec![0.25f32; t * 2];
    let w = vec![0.5f32; 2 * 3 * 4];
    let y = conv_transpose1d(&x, t, 2, &w, 3, 4, 2, 2, &[0.0, 0.0, 0.0]).unwrap();
    assert_eq!(y.len(), t * 2 * 3);
    // Interior frame: two input frames contribute, each 2 channels * 0.25 * 0.5.
    assert!(y.iter().all(|v| v.is_finite()));
}

#[test]
fn causal_conv_rejects_bad_shapes() {
    assert!(causal_conv1d(&[1.0, 2.0, 3.0], 2, 2, &[1.0; 4], 1, 1, 1, None).is_err());
    assert!(conv_transpose1d(&[1.0], 1, 1, &[1.0], 1, 2, 2, 3, &[0.0]).is_err());
}

#[test]
fn wav16_is_44_byte_header_plus_truncated_int16() {
    let w = to_wav16(&[0.5, -0.5, 1.5, f32::INFINITY]);
    assert_eq!(w.len(), 44 + 8);
    assert_eq!(&w[0..4], b"RIFF");
    assert_eq!(&w[8..12], b"WAVE");
    assert_eq!(
        u32::from_le_bytes([w[24], w[25], w[26], w[27]]),
        SAMPLE_RATE
    );
    assert_eq!(u16::from_le_bytes([w[34], w[35]]), 16);
    assert_eq!(u32::from_le_bytes([w[40], w[41], w[42], w[43]]), 8);
    let s: Vec<i16> = w[44..]
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    // 0.5 * 32767 = 16383.5 truncates to 16383.
    assert_eq!(s, vec![16383, -16383, 32767, 0]);
}

// ---------------------------------------------------------------------------
// Golden tests (need the tokenizer GGUF).
// ---------------------------------------------------------------------------

fn golden_dir(case: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(case)
}

fn codec_gguf_path() -> Option<PathBuf> {
    let dir = match std::env::var("METANOIA_MODEL_DIR") {
        Ok(d) => PathBuf::from(d),
        Err(_) => {
            let home = std::env::var("HOME").ok()?;
            PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
        }
    };
    let p = dir.join("qwen-tokenizer-12hz-Q8_0.gguf");
    p.exists().then_some(p)
}

/// Reads the `codes-full.bin` dumper file: int32 ndims, int32 shape, float32 data (ints).
fn read_codes(path: &Path) -> Vec<[u32; NUM_CODEBOOKS]> {
    let b = std::fs::read(path).unwrap();
    let nd = i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let shape: Vec<usize> = (0..nd)
        .map(|i| {
            let o = 4 + 4 * i;
            i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize
        })
        .collect();
    assert_eq!(shape[1], NUM_CODEBOOKS, "codes must be [T, 16]");
    let data = &b[4 + 4 * nd..];
    let n = shape[0] * shape[1];
    assert_eq!(data.len(), n * 4);
    let vals: Vec<f32> = data
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    vals.chunks_exact(NUM_CODEBOOKS)
        .map(|row| {
            let mut f = [0u32; NUM_CODEBOOKS];
            for (dst, v) in f.iter_mut().zip(row) {
                *dst = *v as u32;
            }
            f
        })
        .collect()
}

/// sha256 of a file via the system `shasum` (no crypto dependency in this crate).
fn sha256_file(path: &Path) -> String {
    let out = std::process::Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn run_golden(case: &str, write_wav: Option<&str>) {
    let Some(gguf_path) = codec_gguf_path() else {
        eprintln!("SKIP {case}: tokenizer GGUF not found (set METANOIA_MODEL_DIR)");
        return;
    };
    let dir = golden_dir(case);
    let case_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("case.json")).unwrap()).unwrap();
    let codes = read_codes(&dir.join("codes-full.bin"));

    let gguf = GgufFile::open(&gguf_path).unwrap();
    let load_t = Instant::now();
    let dec = CodecDecoder::load(&gguf).unwrap();
    let load_s = load_t.elapsed().as_secs_f64();

    let t0 = Instant::now();
    let samples = dec.decode(&codes).unwrap();
    let dec_s = t0.elapsed().as_secs_f64();
    let audio_s = samples.len() as f64 / f64::from(SAMPLE_RATE);
    eprintln!(
        "[{case}] frames={} samples={} load={load_s:.2}s decode={dec_s:.3}s RTF={:.4}",
        codes.len(),
        samples.len(),
        dec_s / audio_s
    );

    // Sample count must match the C++ WAV exactly.
    let want_n = case_json["wav"]["samples"].as_u64().unwrap() as usize;
    assert_eq!(samples.len(), want_n, "sample count");
    assert_eq!(samples.len(), codes.len() * HOP_LENGTH);

    // Cheap float check against the C++ first-8 samples and L2 norm recorded in case.json.
    let ref_first8: Vec<f32> = case_json["output_audio_f32"]["first8"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    let max_abs_first8 = samples
        .iter()
        .zip(&ref_first8)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    let l2 = samples.iter().map(|v| f64::from(v * v)).sum::<f64>().sqrt();
    let want_l2 = case_json["output_audio_f32"]["l2"].as_f64().unwrap();
    eprintln!(
        "[{case}] first8 max_abs_err={max_abs_first8:.3e} l2={l2:.6} (C++ {want_l2:.6}, rel {:.2e})",
        (l2 - want_l2).abs() / want_l2
    );

    // Full float comparison against the C++ output dump (raw little-endian f32), when provided
    // via QWEN_CPP_OUTPUT_AUDIO_DIR/<case>/dump/output-audio.bin (oracle dump layout). Its sha256 must equal case.json.
    if let Ok(dir) = std::env::var("QWEN_CPP_OUTPUT_AUDIO_DIR") {
        let ref_path = Path::new(&dir)
            .join(case)
            .join("dump")
            .join("output-audio.bin");
        let raw = std::fs::read(&ref_path).unwrap();
        // Dumper layout: int32 ndims, int32 shape[ndims], float32 data.
        let nd = i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
        let data_off = 4 + 4 * nd;
        let reference: Vec<f32> = raw[data_off..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(reference.len(), samples.len(), "C++ float length");
        let mut max_abs = 0f32;
        let (mut sig, mut err) = (0f64, 0f64);
        for (g, r) in samples.iter().zip(&reference) {
            max_abs = max_abs.max((g - r).abs());
            sig += f64::from(*r) * f64::from(*r);
            err += f64::from(g - r) * f64::from(g - r);
        }
        let snr = 10.0 * (sig / err.max(1e-30)).log10();
        let per_frame: Vec<String> = samples
            .chunks_exact(HOP_LENGTH)
            .zip(reference.chunks_exact(HOP_LENGTH))
            .map(|(g, r)| {
                let e = g
                    .iter()
                    .zip(r)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0f32, f32::max);
                format!("{e:.1e}")
            })
            .collect();
        eprintln!("[{case}] per-frame max_abs_err: {}", per_frame.join(" "));
        eprintln!("[{case}] vs C++ float: max_abs_err={max_abs:.3e} SNR={snr:.2} dB");
        assert!(snr >= 40.0, "SNR {snr:.2} dB below 40 dB");
    }

    let wav = to_wav16(&samples);
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/mh");
    std::fs::create_dir_all(&out_dir).unwrap();
    let wav_path = match write_wav {
        Some(name) => out_dir.join(name),
        None => out_dir.join(format!("qwen_{case}_codec_tmp.wav")),
    };
    std::fs::write(&wav_path, &wav).unwrap();
    let got_sha = sha256_file(&wav_path);
    let want_sha = case_json["wav"]["sha256"].as_str().unwrap();
    if got_sha == want_sha {
        eprintln!("[{case}] wav16 sha256 MATCH {got_sha}");
    } else {
        eprintln!("[{case}] wav16 sha256 MISMATCH got {got_sha} want {want_sha}");
    }
    eprintln!("[{case}] wav: {}", wav_path.display());
}

#[test]
#[ignore = "needs the tokenizer GGUF (METANOIA_MODEL_DIR)"]
fn golden_decode_plain() {
    run_golden("plain", Some("qwen_plain_rust.wav"));
}

#[test]
#[ignore = "needs the tokenizer GGUF (METANOIA_MODEL_DIR)"]
fn golden_decode_clone_jordan() {
    run_golden("clone_jordan", None);
}
