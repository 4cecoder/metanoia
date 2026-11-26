#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Teacher-forced parity of the code predictor (MTP sub-talker) against the qwen-oracle goldens.
//!
//! For every golden frame `t`: the talker runs teacher-forced (`TeacherForcedRun`), which gives
//! the post-norm talker hidden state of that step. The predictor then gets that hidden state and
//! the golden c0, and is fed the golden acoustic codes as it predicts codes 1..15 (pass `k`
//! embeds golden code `k-1`). The sampled code `k` is compared with golden code `k`. The
//! Philox subsequence of acoustic code `k` is `16t + k`, using the sub-talker params of the
//! oracle run.
//!
//! Model-free: `acoustic_draws_follow_c0_of_their_frame` is in `src/code_predictor.rs`.
//! Model: `plain_code_predictor_tf` and `clone_jordan_code_predictor_tf` (ignored; needs the
//! talker GGUF via `METANOIA_MODEL_DIR`). Run with:
//! `cargo test --release -p metanoia-qwen --test code_predictor_tf -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use candle_core::Device;
use metanoia_qwen::code_predictor::{CodePredictor, CodePredictorWeights, ACOUSTIC_GROUPS};
use metanoia_qwen::generate::{c0_subseq, RunConfig, StepRecord, TeacherForcedRun, FRAME_CODES};
use metanoia_qwen::prompt::CodecSpecials;
use metanoia_qwen::sampling::{SubParams, TalkerParams};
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

/// Talker sampler (`--temp 0.9 --top-k 50 --top-p 1.0 --rep-pen 1.05`).
fn talker_params() -> TalkerParams {
    TalkerParams {
        temperature: 0.9,
        top_k: 50,
        top_p: 1.0,
        repetition_penalty: 1.05,
    }
}

/// Sub-talker sampler (`--sub-temp 0.9 --sub-top-k 50 --sub-top-p 1.0`).
fn sub_params() -> SubParams {
    SubParams {
        temperature: 0.9,
        top_k: 50,
        top_p: 1.0,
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

/// Golden semantic+acoustic codes, `[frames, 16]`, cross-checked against `codes.json`.
fn golden_frames(case: &str) -> Vec<[u32; FRAME_CODES]> {
    let (shape, data) = read_bin(case, "codes-full.bin");
    assert_eq!(shape.len(), 2, "codes-full shape");
    assert_eq!(shape[1], FRAME_CODES, "codes-full must be frames x 16");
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
    flat.chunks(FRAME_CODES)
        .map(|c| <[u32; FRAME_CODES]>::try_from(c).expect("16 codes"))
        .collect()
}

struct Loaded {
    talker: Talker,
    cp: CodePredictor,
    codec: CodecSpecials,
    text: TextSpecials,
    lang: Option<u32>,
}

fn load() -> Loaded {
    let dir = model_dir();
    let gguf = GgufFile::open(dir.join(TALKER)).expect("open talker gguf");
    let cfg = TalkerConfig::from_gguf(&gguf).expect("talker config");
    let t0 = Instant::now();
    let weights = TalkerWeights::load(&gguf, &cfg, &Device::Cpu).expect("load talker weights");
    let talker = Talker::new(weights).expect("talker");
    let cp_weights =
        CodePredictorWeights::load(&gguf, &cfg, &Device::Cpu).expect("load code predictor");
    let cp = CodePredictor::new(cp_weights).expect("code predictor");
    eprintln!(
        "[load] talker + code predictor in {:.2} s (mtp_proj {}, {} layers, hidden {})",
        t0.elapsed().as_secs_f64(),
        if cp.weights().config().hidden_size == cp.weights().talker_hidden_size() as u32 {
            "absent (identity)"
        } else {
            "present"
        },
        cp.weights().config().num_hidden_layers,
        cp.weights().config().hidden_size,
    );
    Loaded {
        talker,
        cp,
        codec: codec_specials_from_gguf(&gguf).expect("codec specials"),
        text: TextSpecials::from_gguf(&gguf).expect("text specials"),
        lang: language_id(&gguf, LANG).expect("language id"),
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
    assert_eq!(shape[0], FRAME_CODES, "ref-codes must be [16, frames]");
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

/// Per-group and per-frame tallies of the predictor run.
struct Report {
    per_group: [usize; ACOUSTIC_GROUPS],
    frame_matches: Vec<usize>,
    frame_ms: Vec<f64>,
}

/// Teacher-forced predictor over every golden frame, using the talker hidden of each step.
fn predictor_tf(
    cp: &mut CodePredictor,
    steps: &[StepRecord],
    golden: &[[u32; FRAME_CODES]],
) -> Report {
    let mut per_group = [0usize; ACOUSTIC_GROUPS];
    let mut frame_matches = Vec::with_capacity(golden.len());
    let mut frame_ms = Vec::with_capacity(golden.len());
    let params = sub_params();
    for (t, frame) in golden.iter().enumerate() {
        let forced: [u32; ACOUSTIC_GROUPS] = frame[1..].try_into().expect("15 acoustic codes");
        let started = Instant::now();
        let pred = cp
            .predict_frame(
                &steps[t].hidden,
                frame[0],
                &params,
                SEED,
                c0_subseq(t, FRAME_CODES),
                Some(&forced),
            )
            .expect("predict_frame");
        frame_ms.push(started.elapsed().as_secs_f64() * 1e3);
        let mut matches = 0;
        for g in 0..ACOUSTIC_GROUPS {
            if pred[g] == forced[g] {
                per_group[g] += 1;
                matches += 1;
            }
        }
        frame_matches.push(matches);
    }
    Report {
        per_group,
        frame_matches,
        frame_ms,
    }
}

fn run_case(case: &str, l: &mut Loaded, prefill: PrefillEmbeds, golden: &[[u32; FRAME_CODES]]) {
    let cfg = RunConfig {
        seed: SEED,
        params: talker_params(),
        codec: l.codec,
    };
    let t0 = Instant::now();
    let out = TeacherForcedRun::new(&mut l.talker, cfg)
        .run(&prefill, golden)
        .expect("teacher-forced talker run");
    eprintln!(
        "[{case}] talker teacher-forced run: {} steps in {:.2} s",
        out.steps.len(),
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(out.steps.len(), golden.len(), "{case}: step count");

    let rep = predictor_tf(&mut l.cp, &out.steps, golden);
    let frames = golden.len();
    let total = frames * ACOUSTIC_GROUPS;
    let matched: usize = rep.per_group.iter().sum();
    let agreement = matched as f64 / total as f64;

    eprintln!("[{case}] code predictor teacher-forced, {frames} frames x {ACOUSTIC_GROUPS} groups");
    eprintln!(
        "[{case}] agreement {matched}/{total} = {:.2}% (threshold {:.0}%)",
        agreement * 100.0,
        MIN_AGREEMENT * 100.0
    );
    eprint!("[{case}] per-group agreement (group: %):");
    for (g, n) in rep.per_group.iter().enumerate() {
        eprint!(" {}:{:.1}", g + 1, *n as f64 / frames as f64 * 100.0);
    }
    eprintln!();

    let mut worst: Vec<(usize, usize)> = rep.frame_matches.iter().copied().enumerate().collect();
    worst.sort_by_key(|&(t, m)| (m, t));
    eprint!("[{case}] worst frames (frame: matches/15):");
    for (t, m) in worst.iter().take(5) {
        eprint!(" {t}:{m}");
    }
    eprintln!();

    let mean_ms = rep.frame_ms.iter().sum::<f64>() / frames as f64;
    let max_ms = rep.frame_ms.iter().copied().fold(0.0, f64::max);
    let audio_s = frames as f64 / FRAME_RATE_HZ;
    eprintln!(
        "[{case}] predictor per frame: mean {mean_ms:.2} ms, max {max_ms:.2} ms; total {:.2} s for {audio_s:.2} s audio (RTF {:.3}x of predictor alone)",
        rep.frame_ms.iter().sum::<f64>() / 1e3,
        (rep.frame_ms.iter().sum::<f64>() / 1e3) / audio_s,
    );

    // Free-running frame 0: the predictor feeds its own samples. Reported always; when the
    // teacher-forced frame 0 is perfect, the free run must reproduce golden frame 0 exactly.
    let frame0 = golden[0];
    let free =
        l.cp.predict_frame(
            &out.steps[0].hidden,
            frame0[0],
            &sub_params(),
            SEED,
            c0_subseq(0, FRAME_CODES),
            None,
        )
        .expect("free-running predict_frame");
    let free_matches = (0..ACOUSTIC_GROUPS)
        .filter(|&g| free[g] == frame0[g + 1])
        .count();
    eprintln!("[{case}] free-running frame 0: {free_matches}/15 match golden, codes {free:?}");

    // Diagnostic: frame 1 from the Rust talker hidden vs the oracle's own step-1 hidden dump.
    if golden.len() > 1 {
        let (_, oracle_h1) = read_bin(case, "talker-hidden-step1.bin");
        let f1 = golden[1];
        let forced1: [u32; ACOUSTIC_GROUPS] = f1[1..].try_into().expect("15 codes");
        let mut run = |h: &[f32]| {
            l.cp.predict_frame(
                h,
                f1[0],
                &sub_params(),
                SEED,
                c0_subseq(1, FRAME_CODES),
                Some(&forced1),
            )
            .expect("frame 1 predict")
        };
        let with_rust = run(&out.steps[1].hidden);
        let with_oracle = run(&oracle_h1);
        let count = |p: &[u32; ACOUSTIC_GROUPS]| {
            (0..ACOUSTIC_GROUPS).filter(|&g| p[g] == forced1[g]).count()
        };
        eprintln!(
            "[{case}] diagnostic frame 1: {}/15 with Rust hidden, {}/15 with oracle step-1 hidden",
            count(&with_rust),
            count(&with_oracle)
        );
    }
    let tf0_perfect = rep.frame_matches[0] == ACOUSTIC_GROUPS;
    if tf0_perfect {
        assert_eq!(
            &free[..],
            &frame0[1..],
            "{case}: free-running frame 0 vs golden"
        );
    } else {
        eprintln!("[{case}] teacher-forced frame 0 not perfect; free-run equality not asserted");
    }

    assert!(
        agreement >= MIN_AGREEMENT,
        "{case}: code predictor agreement {:.2}% below {:.0}%",
        agreement * 100.0,
        MIN_AGREEMENT * 100.0
    );
}

#[test]
#[ignore = "needs the talker GGUF via METANOIA_MODEL_DIR"]
fn plain_code_predictor_tf() {
    let mut l = load();
    let golden = golden_frames("plain");
    let prefill = plain_prefill(&l);
    run_case("plain", &mut l, prefill, &golden);
}

#[test]
#[ignore = "needs the talker GGUF via METANOIA_MODEL_DIR"]
fn clone_jordan_code_predictor_tf() {
    let mut l = load();
    let golden = golden_frames("clone_jordan");
    let prefill = clone_prefill(&l);
    run_case("clone_jordan", &mut l, prefill, &golden);
}
