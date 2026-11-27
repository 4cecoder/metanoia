#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Diagnostics (ignored, real models): speaker x-vector vs the oracle's, and the streaming
//! decoder's left-context trade-off (SNR vs one-shot decode, and time).

use std::path::PathBuf;
use std::time::Instant;

use metanoia_qwen::audio::read_mono;
use metanoia_qwen::codec::decode::{CodecDecoder, HOP_LENGTH};
use metanoia_qwen::pipeline::{read_ref_codes_bin, Frame};
use metanoia_qwen::speaker::{SpeakerEncoder, SPEAKER_SAMPLE_RATE};
use metanoia_qwen::GgufFile;

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model_dir() -> PathBuf {
    if let Ok(d) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(d);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join("Library/Application Support/Metanoia/models/qwen3")
}

fn read_bin_f32(path: PathBuf) -> Vec<f32> {
    let b = std::fs::read(path).unwrap();
    let nd = i32::from_le_bytes(b[0..4].try_into().unwrap()) as usize;
    b[4 + 4 * nd..]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
#[ignore = "needs the real GGUF models"]
fn speaker_embedding_vs_oracle() {
    let g = GgufFile::open(model_dir().join("qwen-talker-0.6b-base-Q8_0.gguf")).unwrap();
    let enc = SpeakerEncoder::load(&g).unwrap().unwrap();
    let audio = read_mono(
        manifest().join("../../../data/jordan_ref.wav"),
        SPEAKER_SAMPLE_RATE,
    )
    .unwrap();
    let got = enc.embed(&audio).unwrap();
    let want = read_bin_f32(manifest().join("tests/golden/clone_jordan/spk-emb.bin"));
    let err = got
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    eprintln!("[spk] len {} max_abs_err {err:.3e}", got.len());
}

fn snr(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    let sig: f64 = a[..n].iter().map(|x| f64::from(*x).powi(2)).sum();
    let noise: f64 = a[..n]
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(x - y).powi(2))
        .sum();
    10.0 * (sig / noise.max(1e-30)).log10()
}

#[test]
#[ignore = "needs the real GGUF models"]
fn stream_left_context_sweep() {
    let g = GgufFile::open(model_dir().join("qwen-tokenizer-12hz-Q8_0.gguf")).unwrap();
    let dec = CodecDecoder::load(&g).unwrap();
    // Long-ish code stream: the reference frames followed by themselves again.
    let r =
        read_ref_codes_bin(&manifest().join("tests/golden/clone_jordan/ref-codes.bin")).unwrap();
    let mut codes: Vec<Frame> = r.clone();
    codes.extend_from_slice(&r);
    let full = dec.decode(&codes).unwrap();
    eprintln!("[sweep] {} frames", codes.len());
    for ctx in [72usize, 144] {
        let t0 = Instant::now();
        let (mut out, mut done, mut next) = (Vec::new(), 0usize, 4usize);
        while done < codes.len() {
            let end = next.min(codes.len());
            let start = done.saturating_sub(ctx);
            let w = dec.decode_chunked(&codes[start..end], 300, ctx).unwrap();
            out.extend_from_slice(&w[(done - start) * HOP_LENGTH..]);
            done = end;
            next = end + 12;
        }
        eprintln!(
            "[sweep] ctx {ctx:3}: SNR vs one-shot {:.1} dB, decode time {:.2}s for {:.1}s audio",
            snr(&full, &out),
            t0.elapsed().as_secs_f64(),
            codes.len() as f64 / 12.5
        );
    }
}
