#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Talker forward against the qwen-oracle `plain` goldens (qwentts.cpp, CPU, Q8_0).
//! Ignored by default (needs the 947 MB talker GGUF via `METANOIA_MODEL_DIR`); run with
//! `cargo test --release -p metanoia-qwen -- --ignored talker --nocapture`.
//!
//! Golden `.bin` layout: int32 ndims, int32 shape[ndims], float32 data (LE).
//! `tensors.json` only keeps stats for the layer taps and the input embed
//! (first 8 values of row 0, first 8 of the last row, L2 of the whole tensor).

use std::path::PathBuf;
use std::time::Instant;

use candle_core::{Device, Tensor};
use metanoia_qwen::kv_cache::KvCache;
use metanoia_qwen::rope::Position;
use metanoia_qwen::talker::{
    codec_specials_from_gguf, language_id, Talker, TalkerWeights, TextSpecials,
};
use metanoia_qwen::{GgufFile, TalkerConfig};

const TALKER: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
const MAX_SEQ: usize = 256;
const LANG: &str = "English";

fn golden_dir() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "golden", "plain"]
        .iter()
        .collect()
}

fn model_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

fn read_json(name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(golden_dir().join(name)).expect("read golden json");
    serde_json::from_str(&text).expect("parse golden json")
}

/// Reads a golden `.bin`: returns (shape, data).
fn read_bin(name: &str) -> (Vec<usize>, Vec<f32>) {
    let bytes = std::fs::read(golden_dir().join(name)).expect("read golden bin");
    let i32_at = |off: usize| i32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
    let ndims = i32_at(0) as usize;
    let shape: Vec<usize> = (0..ndims).map(|i| i32_at(4 + 4 * i) as usize).collect();
    let start = 4 + 4 * ndims;
    let n: usize = shape.iter().product();
    let data = (0..n)
        .map(|i| {
            let o = start + 4 * i;
            f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap())
        })
        .collect();
    (shape, data)
}

fn f32s(v: &serde_json::Value) -> Vec<f32> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_f64().expect("number") as f32)
        .collect()
}

fn stat<'a>(tensors: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    &tensors[name]
}

fn max_abs_err(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "length mismatch");
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn argmax(v: &[f32]) -> usize {
    v.iter()
        .enumerate()
        .fold((0, f32::NEG_INFINITY), |best, (i, &x)| {
            if x > best.1 {
                (i, x)
            } else {
                best
            }
        })
        .0
}

fn l2(v: &[f32]) -> f64 {
    v.iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt()
}

/// Rows `r` of a `[T, H]` tensor as a Vec (copies to host).
fn row(t: &Tensor, r: usize) -> Vec<f32> {
    t.narrow(0, r, 1)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap()
}

fn flat(t: &Tensor) -> Vec<f32> {
    t.flatten_all().unwrap().to_vec1().unwrap()
}

struct Loaded {
    talker: Talker,
    gguf: GgufFile,
    cfg: TalkerConfig,
}

fn load() -> Loaded {
    let t0 = Instant::now();
    let gguf = GgufFile::open(model_dir().join(TALKER)).expect("open talker gguf");
    let cfg = TalkerConfig::from_gguf(&gguf).expect("talker config");
    let weights = TalkerWeights::load(&gguf, &cfg, &Device::Cpu).expect("load weights");
    let talker = Talker::new(weights).expect("talker");
    eprintln!(
        "[talker] weights loaded in {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    Loaded { talker, gguf, cfg }
}

/// Builds the plain prefill embeddings from the golden prompt ids.
fn prefill_embeds(l: &Loaded) -> (metanoia_qwen::talker::PrefillEmbeds, Vec<u32>) {
    let ids_json = read_json("prompt-ids.json");
    let ids: Vec<u32> = ids_json["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap() as u32)
        .collect();
    let codec = codec_specials_from_gguf(&l.gguf).expect("codec specials");
    let text = TextSpecials::from_gguf(&l.gguf).expect("text specials");
    let lang = language_id(&l.gguf, LANG).expect("language");
    assert!(lang.is_some(), "English must resolve to a language id");
    let embeds = l
        .talker
        .build_prefill(&ids, lang, &codec, &text)
        .expect("build prefill");
    (embeds, ids)
}

fn positions(range: std::ops::Range<usize>) -> Vec<Position> {
    range.map(|p| [p as u32, p as u32, p as u32]).collect()
}

fn report(name: &str, got: &[f32], want: &[f32]) -> f32 {
    let err = max_abs_err(got, want);
    eprintln!("[golden] {name}: max_abs_err={err:.6}");
    err
}

#[test]
#[ignore = "needs the real GGUF models"]
fn talker_prefill_matches_goldens() {
    let mut l = load();
    let tensors = read_json("tensors.json");
    let (embeds, ids) = prefill_embeds(&l);
    assert_eq!(ids.len(), 19);
    let t_ctx = embeds.input_embed.dim(0).unwrap();
    assert_eq!(t_ctx, 21, "plain prefill length");
    eprintln!("[talker] prefill T_ctx={t_ctx}");

    // Input-side goldens.
    let (_, tts_pad) = read_bin("tts-pad-embed.bin");
    report("tts-pad-embed", &flat(&embeds.tts_pad_embed), &tts_pad);
    let (_, trailing) = read_bin("trailing-text-hidden.bin");
    report(
        "trailing-text-hidden",
        &flat(&embeds.trailing_text_hidden),
        &trailing,
    );
    let input_first8 = f32s(&stat(&tensors, "talker-input-embed")["first8"]);
    let input_last8 = f32s(&stat(&tensors, "talker-input-embed")["last_row_first8"]);
    report(
        "talker-input-embed row0[..8]",
        &row(&embeds.input_embed, 0)[..8],
        &input_first8,
    );
    report(
        "talker-input-embed row20[..8]",
        &row(&embeds.input_embed, t_ctx - 1)[..8],
        &input_last8,
    );

    // Prefill with the layer-0 tap.
    let mut cache = KvCache::new(
        l.cfg.num_hidden_layers as usize,
        l.cfg.num_key_value_heads as usize,
        l.cfg.head_dim as usize,
        MAX_SEQ,
        &Device::Cpu,
    )
    .unwrap();
    cache.reset();
    let t0 = Instant::now();
    let ((hidden, logits), taps) = l
        .talker
        .forward_traced(&embeds.input_embed, &positions(0..t_ctx), &mut cache, &[0])
        .unwrap();
    eprintln!(
        "[talker] prefill {t_ctx} rows: {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(cache.len(), t_ctx);

    // Layer-0 hidden (tap) against the golden stats.
    let l0 = &taps[0];
    let l0_stats = stat(&tensors, "talker-hidden-prefill-l0");
    report(
        "talker-hidden-prefill-l0 row0[..8]",
        &row(l0, 0)[..8],
        &f32s(&l0_stats["first8"]),
    );
    report(
        "talker-hidden-prefill-l0 row20[..8]",
        &row(l0, t_ctx - 1)[..8],
        &f32s(&l0_stats["last_row_first8"]),
    );
    eprintln!(
        "[golden] talker-hidden-prefill-l0 l2: got={:.4} want={:.4}",
        l2(&flat(l0)),
        l0_stats["l2"].as_f64().unwrap()
    );

    // Final hidden (post final norm), all rows' stats plus last row.
    let fin_stats = stat(&tensors, "talker-hidden-prefill-final");
    report(
        "talker-hidden-prefill-final row0[..8]",
        &row(&hidden, 0)[..8],
        &f32s(&fin_stats["first8"]),
    );
    report(
        "talker-hidden-prefill-final row20[..8]",
        &row(&hidden, t_ctx - 1)[..8],
        &f32s(&fin_stats["last_row_first8"]),
    );
    eprintln!(
        "[golden] talker-hidden-prefill-final l2: got={:.4} want={:.4}",
        l2(&flat(&hidden)),
        fin_stats["l2"].as_f64().unwrap()
    );

    // Logits, the main parity check.
    let (shape, want_logits) = read_bin("talker-logits-prefill.bin");
    assert_eq!(shape, [3072]);
    let got_logits = flat(&logits);
    let err = report("talker-logits-prefill", &got_logits, &want_logits);
    let (a_got, a_want) = (argmax(&got_logits), argmax(&want_logits));
    eprintln!("[golden] talker-logits-prefill argmax: got={a_got} want={a_want}");
    assert_eq!(a_got, a_want, "argmax mismatch");
    assert!(err < 2e-2, "logits max_abs_err {err} >= 2e-2");
}

#[test]
#[ignore = "needs the real GGUF models"]
fn talker_decode_step_matches_golden() {
    let mut l = load();
    let (embeds, _) = prefill_embeds(&l);
    let t_ctx = embeds.input_embed.dim(0).unwrap();
    let mut cache = KvCache::new(
        l.cfg.num_hidden_layers as usize,
        l.cfg.num_key_value_heads as usize,
        l.cfg.head_dim as usize,
        MAX_SEQ,
        &Device::Cpu,
    )
    .unwrap();
    let _ = l
        .talker
        .prefill(&embeds.input_embed, &mut cache)
        .expect("prefill");
    assert_eq!(cache.len(), t_ctx);

    // Step input: codec embedding of step-0 codes plus overlay (golden next-emb-step0).
    let (shape, next_emb) = read_bin("next-emb-step0.bin");
    assert_eq!(shape, [1024]);
    let step_in = Tensor::from_vec(next_emb, (1, 1024), &Device::Cpu).unwrap();
    let t0 = Instant::now();
    let (hidden, _logits) = l.talker.decode_step(&step_in, &mut cache).expect("decode");
    eprintln!(
        "[talker] decode step (1 row, cache {t_ctx}->{}): {:.1} ms",
        t_ctx + 1,
        t0.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(cache.len(), t_ctx + 1);

    let (shape, want) = read_bin("talker-hidden-step1.bin");
    assert_eq!(shape, [1024]);
    let got = flat(&hidden);
    let err = report("talker-hidden-step1", &got, &want);
    eprintln!(
        "[golden] talker-hidden-step1 l2: got={:.4} want={:.4}",
        l2(&got),
        l2(&want)
    );
    assert!(err < 2e-2, "decode hidden max_abs_err {err} >= 2e-2");
}

/// Bisect helper: per-layer error of the last row and row 0 against the l7/l14/l21/l27 taps.
#[test]
#[ignore = "needs the real GGUF models"]
fn talker_bisect_layers() {
    let mut l = load();
    let tensors = read_json("tensors.json");
    let (embeds, _) = prefill_embeds(&l);
    let t_ctx = embeds.input_embed.dim(0).unwrap();
    let n = l.cfg.num_hidden_layers as usize;
    let mut cache = KvCache::new(
        n,
        l.cfg.num_key_value_heads as usize,
        l.cfg.head_dim as usize,
        MAX_SEQ,
        &Device::Cpu,
    )
    .unwrap();
    let taps: Vec<usize> = (0..n).collect();
    let (_, outs) = l
        .talker
        .forward_traced(&embeds.input_embed, &positions(0..t_ctx), &mut cache, &taps)
        .unwrap();
    for (i, t) in outs.iter().enumerate() {
        let name = format!("talker-hidden-prefill-l{i}");
        if !matches!(i, 7 | 14 | 21 | 27) {
            continue;
        }
        let s = stat(&tensors, &name);
        let err_last = max_abs_err(&row(t, t_ctx - 1)[..8], &f32s(&s["last_row_first8"]));
        let err_row0 = max_abs_err(&row(t, 0)[..8], &f32s(&s["first8"]));
        eprintln!(
            "[bisect] layer {i:2}: last-row first8 max_abs_err={err_last:.6} row0 first8 max_abs_err={err_row0:.6}"
        );
    }
}

/// Per-layer, all-rows comparison against the C++ oracle dump
/// (`talker-layer-prefill-l{l}.bin`, written with QWEN_DUMP_DIR). Set
/// `QWEN_LAYER_DUMP_DIR` to the dump directory. Prints max_abs_err per layer and the worst row.
#[test]
#[ignore = "needs the real GGUF models and a QWEN_LAYER_DUMP_DIR from the oracle"]
fn talker_layers_vs_cpp_dump() {
    let dir = PathBuf::from(std::env::var("QWEN_LAYER_DUMP_DIR").expect("QWEN_LAYER_DUMP_DIR"));
    let mut l = load();
    let (embeds, _) = prefill_embeds(&l);
    let t_ctx = embeds.input_embed.dim(0).unwrap();
    let n = l.cfg.num_hidden_layers as usize;
    let mut cache = KvCache::new(
        n,
        l.cfg.num_key_value_heads as usize,
        l.cfg.head_dim as usize,
        MAX_SEQ,
        &Device::Cpu,
    )
    .unwrap();
    // Input embeddings, all rows, against the oracle dump.
    let emb_bytes = std::fs::read(dir.join("talker-input-embed.bin")).expect("input embed dump");
    let emb_want: Vec<f32> = emb_bytes[4 + 4 * 2..]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let emb_got = flat(&embeds.input_embed);
    let hidden0 = l.cfg.hidden_size as usize;
    for r in 0..t_ctx {
        let e = max_abs_err(
            &emb_got[r * hidden0..(r + 1) * hidden0],
            &emb_want[r * hidden0..(r + 1) * hidden0],
        );
        if e > 0.0 {
            eprintln!("[input] row {r}: max_abs_err={e:.3e}");
        }
    }
    let taps: Vec<usize> = (0..n).collect();
    let t0 = Instant::now();
    let (_, outs) = l
        .talker
        .forward_traced(&embeds.input_embed, &positions(0..t_ctx), &mut cache, &taps)
        .unwrap();
    eprintln!(
        "[layers] prefill with taps: {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let hidden = l.cfg.hidden_size as usize;
    for (i, t) in outs.iter().enumerate() {
        let bytes =
            std::fs::read(dir.join(format!("talker-layer-prefill-l{i}.bin"))).expect("dump");
        let i32_at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let nd = i32_at(0) as usize;
        let shape: Vec<usize> = (0..nd).map(|k| i32_at(4 + 4 * k) as usize).collect();
        assert_eq!(shape, [t_ctx, hidden]);
        let want: Vec<f32> = bytes[4 + 4 * nd..]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let got = flat(t);
        let mut worst = (0usize, 0f32);
        let mut row_err = vec![0f32; t_ctx];
        for r in 0..t_ctx {
            for c in 0..hidden {
                let e = (got[r * hidden + c] - want[r * hidden + c]).abs();
                row_err[r] = row_err[r].max(e);
                if e > worst.1 {
                    worst = (r, e);
                }
            }
        }
        if i == 0 {
            let per_row: Vec<String> = row_err
                .iter()
                .enumerate()
                .map(|(r, e)| format!("{r}:{e:.1e}"))
                .collect();
            eprintln!("[layers] l0 per-row max_abs_err: {}", per_row.join(" "));
        }
        let first_bad = row_err.iter().position(|e| *e > 1e-3);
        eprintln!(
            "[layers] l{i:2}: max_abs_err={:.6} worst_row={} first_row_over_1e-3={:?} row_errs[0,1,last]={:.2e},{:.2e},{:.2e}",
            worst.1, worst.0, first_bad, row_err[0], row_err[1], row_err[t_ctx - 1]
        );
    }
}
