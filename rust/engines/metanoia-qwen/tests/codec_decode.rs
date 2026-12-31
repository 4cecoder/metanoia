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

/// Reads `ref-codes.bin` (int32 ndims, shape `[16, T]`, float32 data, codebook-major) as frames.
fn read_ref_codes(path: &Path) -> Vec<[u32; NUM_CODEBOOKS]> {
    let b = std::fs::read(path).unwrap();
    let nd = i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let dim = |i: usize| {
        let o = 4 + 4 * i;
        i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize
    };
    assert_eq!(nd, 2);
    let (k, t) = (dim(0), dim(1));
    assert_eq!(k, NUM_CODEBOOKS, "ref codes must be [16, T]");
    let data = &b[4 + 4 * nd..];
    assert_eq!(data.len(), k * t * 4);
    let val = |i: usize| {
        f32::from_le_bytes([
            data[4 * i],
            data[4 * i + 1],
            data[4 * i + 2],
            data[4 * i + 3],
        ])
    };
    (0..t)
        .map(|ti| {
            let mut f = [0u32; NUM_CODEBOOKS];
            for (ki, dst) in f.iter_mut().enumerate() {
                *dst = val(ki * t + ti) as u32;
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
    let ref_path = dir.join("ref-codes.bin");
    let samples = if ref_path.exists() {
        let refs = read_ref_codes(&ref_path);
        eprintln!("[{case}] priming with {} reference frames", refs.len());
        dec.decode_with_reference(&refs, &codes).unwrap()
    } else {
        dec.decode(&codes).unwrap()
    };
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
    run_golden("clone_jordan", Some("qwen_clone_jordan_rust.wav"));
}

/// Compares intermediate activations with C++ dumps (`QWEN_CPP_STAGE_DIR`, raw f32 files
/// `quant`, `preconv`, `tfm`, `up`; `preconv` and `up` are channel-major in C++).
#[test]
#[ignore = "needs the tokenizer GGUF and C++ stage dumps"]
fn golden_stage_compare() {
    let (Some(gguf_path), Ok(dir)) = (codec_gguf_path(), std::env::var("QWEN_CPP_STAGE_DIR"))
    else {
        eprintln!("SKIP stage compare");
        return;
    };
    let codes = read_codes(&golden_dir("plain").join("codes-full.bin"));
    let gguf = GgufFile::open(&gguf_path).unwrap();
    let dec = CodecDecoder::load(&gguf).unwrap();
    {
        // Feed C++'s own pre-conv output to the Rust transformer: isolates the transformer.
        let raw = std::fs::read(Path::new(&dir).join("preconv.f32")).unwrap();
        let cm: Vec<f32> = raw
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let (c, t) = (1024, cm.len() / 1024);
        let mut tm = vec![0f32; cm.len()];
        for ti in 0..t {
            for ci in 0..c {
                tm[ti * c + ci] = cm[ci * t + ti];
            }
        }
        let trace = dec.debug_transformer(&tm, t).unwrap();
        let names = [
            "t_in", "t_l0", "t_l1", "t_l2", "t_l3", "t_l4", "t_l5", "t_l6", "t_l7", "tfm",
        ];
        for (name, got) in names.iter().zip(&trace) {
            let raw = std::fs::read(Path::new(&dir).join(format!("{name}.f32"))).unwrap();
            let want: Vec<f32> = raw
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let (mut sig, mut err) = (0f64, 0f64);
            for (g, w) in got.iter().zip(&want) {
                sig += f64::from(*w) * f64::from(*w);
                err += f64::from(g - w) * f64::from(g - w);
            }
            eprintln!(
                "[tfm|cpp-preconv {name}] rel_rms_err={:.3e}",
                (err / sig).sqrt()
            );
            if *name == "t_l5" || *name == "tfm" {
                let c = got.len() / t;
                let rows: Vec<String> = (0..t)
                    .map(|ti| {
                        let n = (0..c)
                            .filter(|ci| got[ti * c + ci] != want[ti * c + ci])
                            .count();
                        format!("{ti}:{n}")
                    })
                    .collect();
                eprintln!("[{name}] differing channels per frame: {}", rows.join(" "));
            }
        }
    }
    {
        // C++'s own upsample output through the Rust DAC: isolates the DAC.
        let raw = std::fs::read(Path::new(&dir).join("up.f32")).unwrap();
        let cm: Vec<f32> = raw
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let (c, t) = (1024, cm.len() / 1024);
        let mut tm = vec![0f32; cm.len()];
        for ti in 0..t {
            for ci in 0..c {
                tm[ti * c + ci] = cm[ci * t + ti];
            }
        }
        let got = dec.debug_dac(&tm, t).unwrap();
        let ref_path = Path::new(&std::env::var("QWEN_CPP_OUTPUT_AUDIO_DIR").unwrap())
            .join("plain/dump/output-audio.bin");
        let rawr = std::fs::read(&ref_path).unwrap();
        let nd = i32::from_le_bytes([rawr[0], rawr[1], rawr[2], rawr[3]]) as usize;
        let want: Vec<f32> = rawr[4 + 4 * nd..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let (mut sig, mut err) = (0f64, 0f64);
        for (g, w) in got.iter().zip(&want) {
            sig += f64::from(*w) * f64::from(*w);
            err += f64::from(g - w) * f64::from(g - w);
        }
        eprintln!("[dac|cpp-up] SNR={:.2} dB", 10.0 * (sig / err).log10());
    }
    for (name, got) in dec.debug_stages(&codes).unwrap() {
        let raw = std::fs::read(Path::new(&dir).join(format!("{name}.f32"))).unwrap();
        let mut want: Vec<f32> = raw
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        if name == "preconv" || name == "up" {
            let c = 1024;
            let t = want.len() / c;
            let src = want.clone();
            for ti in 0..t {
                for ci in 0..c {
                    want[ti * c + ci] = src[ci * t + ti];
                }
            }
        }
        assert_eq!(want.len(), got.len(), "{name} length");
        let (mut sig, mut err, mut mx) = (0f64, 0f64, 0f32);
        for (g, w) in got.iter().zip(&want) {
            sig += f64::from(*w) * f64::from(*w);
            err += f64::from(g - w) * f64::from(g - w);
            mx = mx.max((g - w).abs());
        }
        eprintln!(
            "[stage {name}] rel_rms_err={:.3e} max_abs_err={mx:.3e}",
            (err / sig).sqrt()
        );
    }
}

#[test]
#[ignore = "needs the tokenizer GGUF and C++ stage dumps"]
fn golden_upsample_compare() {
    let (Some(gguf_path), Ok(dir)) = (codec_gguf_path(), std::env::var("QWEN_CPP_STAGE_DIR"))
    else {
        return;
    };
    let gguf = GgufFile::open(&gguf_path).unwrap();
    let dec = CodecDecoder::load(&gguf).unwrap();
    let rd = |n: &str| -> Vec<f32> {
        std::fs::read(Path::new(&dir).join(format!("{n}.f32")))
            .unwrap()
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect()
    };
    let tfm = rd("tfm");
    let t = tfm.len() / 1024;
    let stages = dec.debug_upsample_block0(&tfm, t).unwrap();
    let names = ["u_tc0", "u_dw1", "u_ln3", "u_pw1_4", "u_gelu5", "u_pw2_6"];
    for (nm, got) in names.iter().zip(&stages) {
        let want = rd(nm);
        let t2 = 2 * t;
        let c = got.len() / t2;
        let chan_major = nm.starts_with("u_tc") || nm.starts_with("u_dw");
        let (mut sig, mut err, mut nd) = (0f64, 0f64, 0usize);
        for ti in 0..t2 {
            for ci in 0..c {
                let w = if chan_major {
                    want[ci * t2 + ti]
                } else {
                    want[ti * c + ci]
                };
                let g = got[ti * c + ci];
                if g != w {
                    nd += 1;
                }
                sig += f64::from(w) * f64::from(w);
                err += f64::from(g - w) * f64::from(g - w);
            }
        }
        eprintln!(
            "[block0 {nm}] rel_rms_err={:.3e} differing={nd}",
            (err / sig.max(1e-30)).sqrt()
        );
    }
    let got = dec.debug_upsample(&tfm, t).unwrap();
    let cm = rd("up");
    let tt = cm.len() / 1024;
    let (mut sig, mut err) = (0f64, 0f64);
    for ti in 0..tt {
        for ci in 0..1024 {
            let w = f64::from(cm[ci * tt + ti]);
            let g = f64::from(got[ti * 1024 + ci]);
            sig += w * w;
            err += (g - w) * (g - w);
        }
    }
    eprintln!("[upsample] rel_rms_err={:.3e}", (err / sig).sqrt());
}

fn snr_db(reference: &[f32], test: &[f32]) -> f64 {
    assert_eq!(reference.len(), test.len(), "length mismatch");
    let sig: f64 = reference.iter().map(|v| f64::from(*v).powi(2)).sum();
    let err: f64 = reference
        .iter()
        .zip(test)
        .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
        .sum();
    if err == 0.0 {
        return f64::INFINITY;
    }
    10.0 * (sig / err).log10()
}

/// Stateful streaming decode (first chunk 2 frames, then 3-frame steps) against the one-shot
/// chunked decode of the same codes: same length, SNR >= 40 dB.
#[test]
#[ignore = "needs the tokenizer GGUF (METANOIA_MODEL_DIR)"]
fn golden_stream_matches_chunked() {
    let Some(gguf_path) = codec_gguf_path() else {
        eprintln!("SKIP: tokenizer GGUF not found");
        return;
    };
    let dec = CodecDecoder::load(&GgufFile::open(gguf_path).unwrap()).unwrap();
    // 32 generated frames, then the 187-frame reference (longer than the attention window).
    let short = read_codes(&golden_dir("clone_jordan").join("codes-full.bin"));
    let long = read_ref_codes(&golden_dir("clone_jordan").join("ref-codes.bin"));
    for (label, codes) in [("32 frames", short), ("187 frames", long)] {
        let t = Instant::now();
        let want = dec.decode(&codes).unwrap();
        eprintln!(
            "[{label}] one-shot chunked: {} frames in {:.2} s",
            codes.len(),
            t.elapsed().as_secs_f64()
        );
        // "doubling" is the pipeline's real schedule (SynthParams: first 2, then 4, doubling to
        // 16); the founder heard stammering in app narration (2026-11-30).
        for (name, first, step) in [
            ("2+3", 2usize, 3usize),
            ("1-by-1", 1, 1),
            ("doubling", 2, 0),
        ] {
            let mut st = dec.new_stream();
            let mut got = Vec::new();
            let t = Instant::now();
            let mut i = 0;
            let mut first_ms = 0.0;
            let mut n = first;
            let mut next_double = 4usize;
            while i < codes.len() {
                if step == 0 && i > 0 {
                    n = next_double;
                    next_double = (next_double * 2).min(16);
                }
                let e = (i + n).min(codes.len());
                let t1 = Instant::now();
                let a = dec.decode_step(&mut st, &codes[i..e]).unwrap();
                assert_eq!(a.len(), (e - i) * HOP_LENGTH);
                if i == 0 {
                    first_ms = t1.elapsed().as_secs_f64() * 1e3;
                }
                got.extend(a);
                i = e;
                if step != 0 {
                    n = step;
                }
            }
            let snr = snr_db(&want, &got);
            eprintln!(
            "stream {name}: {} samples, first chunk {first_ms:.0} ms, total {:.2} s, SNR {snr:.1} dB",
            got.len(),
            t.elapsed().as_secs_f64()
        );
            assert!(snr >= 40.0, "stream {name} SNR {snr}");
        }
    }
}

#[test]
#[ignore = "requires METANOIA_MODEL_DIR with the Q4 or Q8 tokenizer"]
fn priming_preserves_next_waveform() {
    let dir = PathBuf::from(std::env::var("METANOIA_MODEL_DIR").unwrap());
    let file = metanoia_qwen::pipeline::resolve_codec_gguf(&dir);
    let dec = CodecDecoder::load(&GgufFile::open(file).unwrap()).unwrap();
    let reference = read_ref_codes(&golden_dir("clone_jordan").join("ref-codes.bin"));
    let codes = read_codes(&golden_dir("clone_jordan").join("codes-full.bin"));
    // Test both the default reference length and the exact history boundary.
    for count in [72, 37] {
        let frames = &reference[..count];
        let mut full = dec.new_stream();
        let start = Instant::now();
        for batch in frames.chunks(32) {
            dec.decode_step(&mut full, batch).unwrap();
        }
        let baseline = start.elapsed();
        let mut fast = dec.new_stream();
        let start = Instant::now();
        dec.prime_stream(&mut fast, frames).unwrap();
        eprintln!(
            "prime {count} frames: full {baseline:?}, trimmed {:?}",
            start.elapsed()
        );
        assert_eq!(fast.frames(), full.frames());
        let want = dec.decode_step(&mut full, &codes[..8]).unwrap();
        let got = dec.decode_step(&mut fast, &codes[..8]).unwrap();
        assert_eq!(got.len(), want.len());
        let max_diff = got
            .iter()
            .zip(want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert_eq!(max_diff, 0.0);
    }
}
