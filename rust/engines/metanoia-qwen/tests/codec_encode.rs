#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Codec encoder golden tests (need the tokenizer GGUF; run in release with `--ignored`).

use std::path::{Path, PathBuf};
use std::time::Instant;

use metanoia_qwen::audio::read_mono;
use metanoia_qwen::codec::decode::NUM_CODEBOOKS;
use metanoia_qwen::codec::encode::{CodecEncoder, Precision};
use metanoia_qwen::pipeline::read_ref_codes_bin;
use metanoia_qwen::GgufFile;

fn codec_gguf_path() -> Option<PathBuf> {
    let dir = match std::env::var("METANOIA_MODEL_DIR") {
        Ok(d) => PathBuf::from(d),
        Err(_) => PathBuf::from(std::env::var("HOME").ok()?)
            .join("Library/Application Support/Metanoia/models/qwen3"),
    };
    let p = dir.join("qwen-tokenizer-12hz-Q8_0.gguf");
    p.exists().then_some(p)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

#[test]
#[ignore = "lists encoder tensors; needs the tokenizer GGUF"]
fn list_tensors() {
    let g = GgufFile::open(codec_gguf_path().unwrap()).unwrap();
    for t in g.tensors() {
        if t.name.starts_with("tok_enc") {
            eprintln!("{} {:?} {:?}", t.name, t.shape, t.dtype);
        }
    }
}

fn run(precision: Precision, min_group0: f64, min_overall: f64) {
    let Some(p) = codec_gguf_path() else {
        eprintln!("SKIP: tokenizer GGUF not found");
        return;
    };
    let gguf = GgufFile::open(p).unwrap();
    let t0 = Instant::now();
    let enc = CodecEncoder::load(&gguf, precision).unwrap();
    eprintln!("load {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);
    let audio = read_mono(repo_root().join("data/jordan_ref.wav"), 24_000).unwrap();
    let want = read_ref_codes_bin(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/clone_jordan/ref-codes.bin"),
    )
    .unwrap();
    let t1 = Instant::now();
    let got = enc.encode(&audio).unwrap();
    eprintln!(
        "{precision:?}: {} frames in {:.1} s",
        got.len(),
        t1.elapsed().as_secs_f64()
    );
    assert_eq!(got.len(), want.len(), "frame count");
    let mut agree = [0usize; NUM_CODEBOOKS];
    for (g, w) in got.iter().zip(&want) {
        for k in 0..NUM_CODEBOOKS {
            agree[k] += usize::from(g[k] == w[k]);
        }
    }
    let n = want.len() as f64;
    let total: usize = agree.iter().sum();
    for (k, a) in agree.iter().enumerate() {
        eprintln!(
            "group {k:2}: {:.2}% ({a}/{})",
            100.0 * *a as f64 / n,
            want.len()
        );
    }
    let overall = total as f64 / (n * NUM_CODEBOOKS as f64);
    eprintln!("overall {:.3}%", overall * 100.0);
    let g0 = agree[0] as f64 / n;
    assert!(g0 >= min_group0, "group 0 agreement {g0} < {min_group0}");
    assert!(
        overall >= min_overall,
        "overall agreement {overall} < {min_overall}"
    );
}

#[test]
#[ignore = "needs the tokenizer GGUF; slow"]
fn golden_encode_jordan_exact() {
    run(Precision::Exact, 1.0, 0.985);
}

#[test]
#[ignore = "needs the tokenizer GGUF"]
fn golden_encode_jordan_fast() {
    run(Precision::Fast, 0.99, 0.85);
}

/// Reads an oracle dumper file (int32 ndims, int32 shape, f32 data).
fn read_dump(path: &Path) -> (Vec<usize>, Vec<f32>) {
    let b = std::fs::read(path).unwrap();
    let i = |o: usize| i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let nd = i(0) as usize;
    let shape: Vec<usize> = (0..nd).map(|k| i(4 + 4 * k) as usize).collect();
    let data = b[4 + 4 * nd..]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    (shape, data)
}

fn cmp(name: &str, got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{name} length");
    let (mut max, mut sum, mut exact) = (0f32, 0f64, 0usize);
    let mut l2 = 0f64;
    for (g, w) in got.iter().zip(want) {
        let d = (g - w).abs();
        max = max.max(d);
        sum += f64::from(d);
        exact += usize::from(g.to_bits() == w.to_bits());
        l2 += f64::from(*w).powi(2);
    }
    eprintln!(
        "{name:>12}: max_abs {max:.3e} mean_abs {:.3e} rms_ref {:.3e} identical {:.2}%",
        sum / got.len() as f64,
        (l2 / got.len() as f64).sqrt(),
        100.0 * exact as f64 / got.len() as f64
    );
}

/// Compares every encoder stage with the oracle's dump dir (`QWEN_ENC_DUMP`).
#[test]
#[ignore = "needs the tokenizer GGUF and oracle stage dumps (QWEN_ENC_DUMP)"]
fn stage_compare() {
    let (Some(p), Ok(dump)) = (codec_gguf_path(), std::env::var("QWEN_ENC_DUMP")) else {
        eprintln!("SKIP");
        return;
    };
    let dump = PathBuf::from(dump);
    let precision = if std::env::var("QWEN_ENC_FAST").is_ok() {
        Precision::Fast
    } else {
        Precision::Exact
    };
    let enc = CodecEncoder::load(&GgufFile::open(p).unwrap(), precision).unwrap();
    let (_, want_audio) = read_dump(&dump.join("audio-input.bin"));
    let audio = read_mono(repo_root().join("data/jordan_ref.wav"), 24_000).unwrap();
    let n = want_audio.len();
    cmp("audio-input", &audio[..n], &want_audio);
    for (name, got) in enc.debug_seanet(&want_audio).unwrap() {
        let (_, want) = read_dump(&dump.join(format!("seanet-{name}.bin")));
        cmp(&format!("seanet-{name}"), &got, &want);
    }
    let (codes, tr) = enc.encode_traced(&want_audio).unwrap();
    for (name, got, file) in [
        ("seanet-out", &tr.seanet, "seanet-out.bin"),
        ("enc-tfm", &tr.transformer, "enc-transformer-out.bin"),
        ("pre-fsq", &tr.hidden, "codec-pre-fsq.bin"),
    ] {
        let (_, want) = read_dump(&dump.join(file));
        cmp(name, got, &want);
    }
    let want = read_ref_codes_bin(&dump.join("ref-codes.bin")).unwrap();
    let same = codes.iter().zip(&want).filter(|(a, b)| a == b).count();
    eprintln!("frames identical: {same}/{}", want.len());
}

/// Per-op transformer comparison against the scratch oracle build's `enctap-*` dumps, fed with
/// the oracle's own SEANet output so only the transformer is under test.
#[test]
#[ignore = "needs the tokenizer GGUF and scratch oracle tap dumps (QWEN_ENC_DUMP)"]
fn transformer_taps() {
    let (Some(p), Ok(dump)) = (codec_gguf_path(), std::env::var("QWEN_ENC_DUMP")) else {
        eprintln!("SKIP");
        return;
    };
    let dump = PathBuf::from(dump);
    let enc = CodecEncoder::load(&GgufFile::open(p).unwrap(), Precision::Fast).unwrap();
    let (shape, x) = read_dump(&dump.join("seanet-out.bin"));
    for (name, got) in enc.debug_transformer(&x, shape[0]).unwrap() {
        let path = dump.join(format!("{name}.bin"));
        if !path.exists() {
            continue;
        }
        let (_, want) = read_dump(&path);
        cmp(&name, &got, &want);
    }
}
