#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Teacher-forced parity against the qwen-oracle goldens (`plain`, `clone_jordan`).
//!
//! The oracle's golden codes are fed step by step through the Rust talker: each step's
//! logits come from the golden previous frame, the semantic code is sampled with the golden
//! seed and params (Philox subsequence `16 t`), and the golden frame (not the sampled one)
//! drives the next step. Acceptance (docs/RUST_MIGRATION.md, "Qwen parity acceptance"):
//! sampled-code agreement >= 98% of steps, top-5 overlap >= 4/5 per step, with logits trends
//! reported.
//!
//! Only step 0 has oracle logits (`talker-logits-prefill.bin`); the oracle does not dump the
//! per-step logits. So the top-5 overlap is checked on step 0 only. For later steps the
//! output reports whether the golden code is in the Rust top-5 as a proxy, and does not
//! assert on it.
//!
//! Model-free: `philox_schedule_matches_golden` (runs by default).
//! Model: `plain_teacher_forced` and `clone_jordan_teacher_forced` (ignored; needs the
//! talker GGUF via `METANOIA_MODEL_DIR`). Run with:
//! `cargo test --release -p metanoia-qwen --test teacher_forced -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use candle_core::Device;
use metanoia_qwen::generate::{
    next_input_embedding, OverlayCtx, RunConfig, StepRecord, TeacherForcedOutput, TeacherForcedRun,
};
use metanoia_qwen::philox;
use metanoia_qwen::prompt::CodecSpecials;
use metanoia_qwen::sampling::{apply_suppress, TalkerParams};
use metanoia_qwen::talker::{
    codec_specials_from_gguf, language_id, IclReference, PrefillEmbeds, Talker, TalkerWeights,
    TextSpecials,
};
use metanoia_qwen::{GgufFile, TalkerConfig};

const TALKER: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
const SEED: i64 = 42;
const LANG: &str = "English";
const FRAME_RATE_HZ: f64 = 12.5;
const MIN_AGREEMENT: f64 = 0.98;
const MIN_TOP5_OVERLAP: usize = 4;

fn params() -> TalkerParams {
    TalkerParams {
        temperature: 0.9,
        top_k: 50,
        top_p: 1.0,
        repetition_penalty: 1.05,
    }
}

fn golden_dir(case: &str) -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "golden", case]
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

fn read_json(case: &str, name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(golden_dir(case).join(name)).expect("read golden json");
    serde_json::from_str(&text).expect("parse golden json")
}

/// Reads a golden `.bin` (int32 ndims, int32 shape, float32 data LE) as (shape, data).
fn read_bin(case: &str, name: &str) -> (Vec<usize>, Vec<f32>) {
    let bytes = std::fs::read(golden_dir(case).join(name)).expect("read golden bin");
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

fn to_u32(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.round() as u32).collect()
}

fn json_ints(v: &serde_json::Value) -> Vec<u64> {
    match v {
        serde_json::Value::Array(items) => items.iter().flat_map(json_ints).collect(),
        serde_json::Value::Number(n) => vec![n.as_u64().expect("unsigned int")],
        _ => panic!("unexpected json in codes"),
    }
}

fn json_ids(v: &serde_json::Value) -> Vec<u32> {
    v["ids"]
        .as_array()
        .expect("ids array")
        .iter()
        .map(|x| x.as_u64().expect("id") as u32)
        .collect()
}

/// Golden semantic+acoustic codes, `[frames, 16]`. Cross-checked against `codes.json`.
fn golden_frames(case: &str) -> Vec<[u32; 16]> {
    let (shape, data) = read_bin(case, "codes-full.bin");
    assert_eq!(shape.len(), 2, "codes-full shape");
    assert_eq!(shape[1], 16, "codes-full must be frames x 16");
    let flat = to_u32(&data);
    let json = read_json(case, "codes.json");
    let want: Vec<u64> = json_ints(&json["codes"]);
    assert_eq!(
        want.len(),
        flat.len(),
        "codes.json vs codes-full.bin length"
    );
    for (a, b) in want.iter().zip(&flat) {
        assert_eq!(*a, u64::from(*b), "codes.json vs codes-full.bin");
    }
    flat.chunks(16)
        .map(|c| <[u32; 16]>::try_from(c).expect("16 codes"))
        .collect()
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(*x) * f64::from(*y))
        .sum();
    let na: f64 = a
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    let nb: f64 = b
        .iter()
        .map(|x| f64::from(*x) * f64::from(*x))
        .sum::<f64>()
        .sqrt();
    dot / (na * nb)
}

/// Entries where both logit vectors are finite (suppressed entries are `-inf` on both sides).
fn finite_pairs(a: &[f32], b: &[f32]) -> Vec<(f32, f32)> {
    a.iter()
        .zip(b)
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .map(|(x, y)| (*x, *y))
        .collect()
}

fn finite_a(a: &[f32], b: &[f32]) -> Vec<f32> {
    finite_pairs(a, b).into_iter().map(|p| p.0).collect()
}

fn finite_b(a: &[f32], b: &[f32]) -> Vec<f32> {
    finite_pairs(a, b).into_iter().map(|p| p.1).collect()
}

fn max_abs_err(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "length mismatch");
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

/// Philox words for the talker c0 schedule `16 t` match the oracle's dump (subsequences
/// 0..63, counter `(0, 0, k, 0)`, seed 42). Runs without the model.
#[test]
fn philox_schedule_matches_golden() {
    let json = read_json("plain", "philox-seed42.json");
    assert_eq!(json["seed"].as_i64().unwrap(), SEED);
    let words = json["u32_xyzw"].as_array().expect("u32_xyzw");
    assert_eq!(words.len(), 64);
    for t in 0..4usize {
        let subseq = metanoia_qwen::generate::c0_subseq(t, 16);
        let r = philox::block(SEED, subseq, 0);
        let want: Vec<u64> = words[subseq as usize]
            .as_array()
            .expect("word quad")
            .iter()
            .map(|x| x.as_u64().unwrap())
            .collect();
        assert_eq!(
            vec![
                u64::from(r.x),
                u64::from(r.y),
                u64::from(r.z),
                u64::from(r.w)
            ],
            want,
            "philox words at subsequence {subseq} (frame {t})"
        );
    }
    assert_eq!(metanoia_qwen::generate::c0_subseq(3, 16), 48);
}

struct Loaded {
    talker: Talker,
    codec: CodecSpecials,
    text: TextSpecials,
    lang: Option<u32>,
}

fn load() -> Loaded {
    let dir = model_dir();
    let gguf = GgufFile::open(dir.join(TALKER)).expect("open talker gguf");
    let cfg = TalkerConfig::from_gguf(&gguf).expect("talker config");
    let t0 = Instant::now();
    let weights = TalkerWeights::load(&gguf, &cfg, &Device::Cpu).expect("load weights");
    let talker = Talker::new(weights).expect("talker");
    eprintln!(
        "[load] talker weights in {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    Loaded {
        talker,
        codec: codec_specials_from_gguf(&gguf).expect("codec specials"),
        text: TextSpecials::from_gguf(&gguf).expect("text specials"),
        lang: language_id(&gguf, LANG).expect("language id"),
    }
}

/// Oracle step-0 logits with the same suppression the Rust run applies.
fn oracle_step0_logits(case: &str, eos: u32) -> Vec<f32> {
    let (_, mut raw) = read_bin(case, "talker-logits-prefill.bin");
    let vocab = raw.len();
    apply_suppress(
        &mut raw,
        vocab.saturating_sub(1024) as i64,
        vocab as i64,
        Some(eos as usize),
    );
    raw
}

fn top5_overlap(a: &[usize; 5], b: &[usize; 5]) -> usize {
    a.iter().filter(|x| b.contains(x)).count()
}

fn expected_ctx(case: &str) -> usize {
    let t = read_json(case, "tensors.json");
    t["talker-hidden-prefill-l0"]["shape"][0].as_u64().unwrap() as usize
}

/// Structural checks: next-frame embedding vs `next-emb-step0.bin`, step-1 hidden vs
/// `talker-hidden-step1.bin`, and the oracle step-0 logits.
fn check_step1_and_next_embed(
    case: &str,
    l: &Loaded,
    prefill: &PrefillEmbeds,
    out: &TeacherForcedOutput,
    golden: &[[u32; 16]],
) {
    let ctx = OverlayCtx::from_prefill(&l.talker, prefill);
    let embed = next_input_embedding(&golden[0], 0, &ctx).expect("next embed");
    let got: Vec<f32> = embed.flatten_all().unwrap().to_vec1().unwrap();
    let (_, want_emb) = read_bin(case, "next-emb-step0.bin");
    let err_emb = max_abs_err(&got, &want_emb);
    let cos_emb = cosine(&got, &want_emb);
    eprintln!("[{case}] next-emb-step0: max_abs_err {err_emb:.3e} cos {cos_emb:.9}");

    let (_, want_h1) = read_bin(case, "talker-hidden-step1.bin");
    let h1 = &out.steps[1].hidden;
    let err_h = max_abs_err(h1, &want_h1);
    let cos_h = cosine(h1, &want_h1);
    eprintln!("[{case}] talker-hidden-step1: max_abs_err {err_h:.3e} cos {cos_h:.9}");

    let eos = l.codec.eos_id;
    let want_l0 = oracle_step0_logits(case, eos);
    let got_l0 = &out.steps[0].logits;
    eprintln!(
        "[{case}] step0 logits vs oracle (finite, unsuppressed entries): max_abs_err {:.3e} cos {:.9}",
        max_abs_err(&finite_a(got_l0, &want_l0), &finite_b(got_l0, &want_l0)),
        cosine(&finite_a(got_l0, &want_l0), &finite_b(got_l0, &want_l0))
    );
}

fn run_case(case: &str, l: &mut Loaded, prefill: PrefillEmbeds, golden: &[[u32; 16]]) {
    let t_ctx = prefill.input_embed.dim(0).unwrap();
    assert_eq!(
        t_ctx,
        expected_ctx(case),
        "{case}: prefill length vs oracle"
    );
    let cfg = RunConfig {
        seed: SEED,
        params: params(),
        codec: l.codec,
    };
    let t0 = Instant::now();
    let out = TeacherForcedRun::new(&mut l.talker, cfg)
        .run(&prefill, golden)
        .expect("teacher-forced run");
    let wall = t0.elapsed();
    check_step1_and_next_embed(case, l, &prefill, &out, golden);

    let eos = l.codec.eos_id;
    let oracle_top5 = top5_of(&oracle_step0_logits(case, eos));
    let steps = &out.steps;
    let matches = steps.iter().filter(|s| s.sampled == s.golden).count();
    let agreement = matches as f64 / steps.len() as f64;
    let step0_overlap = top5_overlap(&steps[0].top5, &oracle_top5);
    let golden_in_top5 = steps
        .iter()
        .filter(|s| s.top5.contains(&(s.golden as usize)))
        .count();

    print_table(case, steps);
    let compute: f64 = steps.iter().map(|s| s.elapsed.as_secs_f64()).sum();
    let audio_s = steps.len() as f64 / FRAME_RATE_HZ;
    eprintln!("[{case}] frames {} (T_ctx {t_ctx})", steps.len());
    eprintln!(
        "[{case}] agreement {}/{} = {:.2}% (threshold {:.0}%)",
        matches,
        steps.len(),
        agreement * 100.0,
        MIN_AGREEMENT * 100.0
    );
    eprintln!(
        "[{case}] top-5 vs oracle: step 0 overlap {step0_overlap}/5 (threshold {MIN_TOP5_OVERLAP}); steps 1.. not measured (no oracle logits). Proxy golden code in Rust top-5: {golden_in_top5}/{}",
        steps.len()
    );
    eprintln!(
        "[{case}] prefill {:.1} ms, steps total {:.1} ms, mean {:.2} ms/step, wall {:.2} s",
        out.prefill_elapsed.as_secs_f64() * 1e3,
        compute * 1e3,
        compute * 1e3 / steps.len() as f64,
        wall.as_secs_f64()
    );
    eprintln!(
        "[{case}] talker RTF {:.2}x real time (audio {:.2} s, talker prefill+steps {:.2} s, code predictor and codec not included)",
        audio_s / (compute + out.prefill_elapsed.as_secs_f64()),
        audio_s,
        compute + out.prefill_elapsed.as_secs_f64()
    );
    eprintln!(
        "[{case}] terminal sampled code {} (codec eos {}): {}",
        out.terminal_sampled,
        eos,
        if out.terminal_sampled == eos {
            "stop reproduced"
        } else {
            "no stop at this step"
        }
    );

    assert!(
        agreement >= MIN_AGREEMENT,
        "{case}: sampled-code agreement {:.2}% below {:.0}%",
        agreement * 100.0,
        MIN_AGREEMENT * 100.0
    );
    assert!(
        step0_overlap >= MIN_TOP5_OVERLAP,
        "{case}: step-0 top-5 overlap {step0_overlap}/5 below {MIN_TOP5_OVERLAP}"
    );
}

fn top5_of(logits: &[f32]) -> [usize; 5] {
    metanoia_qwen::generate::top_k_indices(logits)
}

/// First 10 steps and the worst 5 (mismatches first, then lowest golden rank).
fn print_table(case: &str, steps: &[StepRecord]) {
    let row = |s: &StepRecord| {
        format!(
            "{:>5} {:>6} {:>7} {:>5} {:>5} {:>9.2}",
            s.step,
            s.golden,
            s.sampled,
            if s.sampled == s.golden { "yes" } else { "NO" },
            s.golden_rank,
            s.elapsed.as_secs_f64() * 1e3
        )
    };
    let head = format!(
        "{:>5} {:>6} {:>7} {:>5} {:>5} {:>9}",
        "step", "golden", "sampled", "match", "rank", "ms"
    );
    eprintln!("[{case}] first 10 steps");
    eprintln!("{head}");
    for s in steps.iter().take(10) {
        eprintln!("{}", row(s));
    }
    let mut worst: Vec<&StepRecord> = steps.iter().collect();
    worst.sort_by(|a, b| {
        let ka = (a.sampled != a.golden, a.golden_rank);
        let kb = (b.sampled != b.golden, b.golden_rank);
        kb.cmp(&ka)
    });
    eprintln!("[{case}] worst 5 steps");
    eprintln!("{head}");
    for s in worst.iter().take(5) {
        eprintln!("{}", row(s));
    }
}

fn plain_prefill(l: &Loaded) -> PrefillEmbeds {
    let ids = json_ids(&read_json("plain", "prompt-ids.json"));
    l.talker
        .build_prefill(&ids, l.lang, &l.codec, &l.text)
        .expect("plain prefill")
}

fn clone_prefill(l: &Loaded) -> PrefillEmbeds {
    let case = "clone_jordan";
    let ids = json_ids(&read_json(case, "prompt-ids.json"));
    let ref_wrapped = json_ids(&read_json(case, "prompt-ref-ids.json"));
    let (shape, codes) = read_bin(case, "ref-codes.bin");
    assert_eq!(shape[0], 16, "ref-codes must be [16, frames]");
    let frames = shape[1];
    let codes_u32 = to_u32(&codes);
    let (_, speaker) = read_bin(case, "spk-emb.bin");
    let reference = IclReference {
        wrapped_ids: &ref_wrapped,
        codes: &codes_u32,
        frames,
        speaker: &speaker,
    };
    l.talker
        .build_icl_prefill(&ids, &reference, l.lang, &l.codec, &l.text)
        .expect("ICL prefill")
}

#[test]
#[ignore = "needs the talker GGUF via METANOIA_MODEL_DIR"]
fn plain_teacher_forced() {
    let mut l = load();
    let golden = golden_frames("plain");
    let prefill = plain_prefill(&l);
    run_case("plain", &mut l, prefill, &golden);
}

#[test]
#[ignore = "needs the talker GGUF via METANOIA_MODEL_DIR"]
fn clone_jordan_teacher_forced() {
    let mut l = load();
    let golden = golden_frames("clone_jordan");
    let prefill = clone_prefill(&l);
    run_case("clone_jordan", &mut l, prefill, &golden);
}
