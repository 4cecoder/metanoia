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
//! Parity is split in two (see `rust/tools/qwen-oracle/README.md`, \"Code predictor dumps\"):
//! `*_cp_oracle_hidden` / `*_cp_stage_bisect` feed the predictor the oracle's own talker hidden
//! (env `QWEN_CP_DUMP_PLAIN` / `QWEN_CP_DUMP_CLONE`) and must be bit-exact; the `*_code_predictor_tf`
//! tests feed it the Rust talker hidden and are limited by the talker's own float drift.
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

/// Talker hidden vs the oracle dump (`QWEN_CP_DUMP_PLAIN` / `QWEN_CP_DUMP_CLONE`, when set):
/// reports the bit-exact step count and the worst relative L2 error, and asserts < 1e-5.
fn talker_hidden_gate(case: &str, steps: &[StepRecord]) {
    let env = if case == "plain" {
        "QWEN_CP_DUMP_PLAIN"
    } else {
        "QWEN_CP_DUMP_CLONE"
    };
    let Ok(dir) = std::env::var(env) else {
        eprintln!("[{case}] {env} not set; talker hidden gate skipped");
        return;
    };
    let dir = PathBuf::from(dir);
    let pre = read_bin_at(&dir.join("talker-hidden-prefill-final.bin"));
    let (mut exact, mut worst) = (0usize, 0f64);
    for rec in steps {
        let want = if rec.step == 0 {
            pre[pre.len() - rec.hidden.len()..].to_vec()
        } else {
            read_bin_at(&dir.join(format!("talker-hidden-step{}.bin", rec.step)))
        };
        let (mut num, mut den) = (0f64, 0f64);
        for (a, b) in rec.hidden.iter().zip(&want) {
            num += f64::from(a - b).powi(2);
            den += f64::from(*b).powi(2);
        }
        let rel = (num / den).sqrt();
        if rel == 0.0 {
            exact += 1;
        }
        worst = worst.max(rel);
    }
    eprintln!(
        "[{case}] talker hidden vs oracle: {exact}/{} steps bit-exact, worst rel L2 {worst:.3e}",
        steps.len()
    );
    assert!(worst < 1e-5, "{case}: talker hidden rel L2 {worst:.3e}");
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

    talker_hidden_gate(case, &out.steps);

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

/// Diagnostic against a C++ per-group logits dump (`QWEN_CP_DUMP_DIR`, see qwen-oracle README).
fn logits_trace(case: &str, dump_env: &str, l: &mut Loaded, prefill: PrefillEmbeds) {
    let Ok(dir) = std::env::var(dump_env) else {
        eprintln!("[{case}] {dump_env} not set; skipping logits trace");
        return;
    };
    let golden = golden_frames(case);
    let cfg = RunConfig {
        seed: SEED,
        params: talker_params(),
        codec: l.codec,
    };
    let out = TeacherForcedRun::new(&mut l.talker, cfg)
        .run(&prefill, &golden)
        .expect("talker run");
    let vocab = 2048usize;
    {
        let (_, oh) = read_bin(case, "talker-hidden-step1.bin");
        let rh = &out.steps[1].hidden;
        let herr = oh
            .iter()
            .zip(rh)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        let hmax = oh.iter().map(|a| a.abs()).fold(0f32, f32::max);
        eprintln!(
            "[{case}] step-1 hidden max_abs_err {herr:.5} (max |h| {hmax:.2}, len {})",
            oh.len()
        );
        let bytes = std::fs::read(format!("{dir}/cp-logits-f001.bin")).expect("cp dump");
        let f1 = golden[1];
        let forced1: [u32; ACOUSTIC_GROUPS] = f1[1..].try_into().expect("15");
        let (_, tr) =
            l.cp.predict_frame_trace(
                &oh,
                f1[0],
                &sub_params(),
                SEED,
                c0_subseq(1, FRAME_CODES),
                Some(&forced1),
            )
            .expect("trace");
        for g in [0usize, 1, 7, 14] {
            let e = (0..vocab)
                .map(|i| {
                    (f32::from_le_bytes(
                        bytes[g * vocab * 4 + 4 * i..g * vocab * 4 + 4 * i + 4]
                            .try_into()
                            .unwrap(),
                    ) - tr[g][i])
                        .abs()
                })
                .fold(0f32, f32::max);
            let lmax = tr[g].iter().map(|a| a.abs()).fold(0f32, f32::max);
            eprintln!(
                "[{case}] oracle-hidden frame1 g{}: logit err {e:.3} (max |logit| {lmax:.1})",
                g + 1
            );
        }
    }
    for (t, frame) in golden.iter().enumerate() {
        let bytes = std::fs::read(format!("{dir}/cp-logits-f{t:03}.bin")).expect("cp dump");
        let forced: [u32; ACOUSTIC_GROUPS] = frame[1..].try_into().expect("15");
        let (pred, trace) =
            l.cp.predict_frame_trace(
                &out.steps[t].hidden,
                frame[0],
                &sub_params(),
                SEED,
                c0_subseq(t, FRAME_CODES),
                Some(&forced),
            )
            .expect("trace");
        let mut line = format!("[{case}] f{t:02}:");
        for g in 0..ACOUSTIC_GROUPS {
            let off = g * vocab * 4;
            let cpp: Vec<f32> = (0..vocab)
                .map(|i| {
                    f32::from_le_bytes(bytes[off + 4 * i..off + 4 * i + 4].try_into().unwrap())
                })
                .collect();
            let maxerr = cpp
                .iter()
                .zip(&trace[g])
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            let am = |v: &[f32]| {
                v.iter()
                    .enumerate()
                    .fold((0, f32::MIN), |b, (i, &x)| if x > b.1 { (i, x) } else { b })
                    .0
            };
            let cpp_draw = metanoia_qwen::sampling::sample_sub(
                &cpp,
                &sub_params(),
                SEED,
                metanoia_qwen::code_predictor::acoustic_subseq(c0_subseq(t, FRAME_CODES), g + 1),
            ) as u32;
            let mut top50: Vec<usize> = (0..vocab).collect();
            top50.sort_by(|&a, &b| cpp[b].total_cmp(&cpp[a]));
            let top_err = top50[..50]
                .iter()
                .map(|&i| (cpp[i] - trace[g][i]).abs())
                .fold(0f32, f32::max);
            line.push_str(&format!(
                " c{}t{:.2}",
                u8::from(cpp_draw == forced[g]),
                top_err
            ));
            line.push_str(&format!(
                " g{}:{}{}e{:.2}",
                g + 1,
                if pred[g] == forced[g] { "ok" } else { "XX" },
                if am(&cpp) == am(&trace[g]) { "=" } else { "!" },
                maxerr
            ));
        }
        eprintln!("{line}");
    }
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn plain_cp_logits_trace() {
    let mut l = load();
    let prefill = plain_prefill(&l);
    logits_trace("plain", "QWEN_CP_DUMP_PLAIN", &mut l, prefill);
}

/// Reads a dumper `.bin` from an arbitrary directory (same layout as `read_bin`).
fn read_bin_at(path: &std::path::Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("read dump bin");
    let ndims = i32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let start = 4 + 4 * ndims;
    bytes[start..]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

/// Splits predictor parity from talker-hidden accuracy: runs the predictor teacher-forced with
/// (a) the Rust talker hidden and (b) the oracle's own per-step talker hidden
/// (`talker-hidden-step{t}.bin`, `t >= 1`, and the last row of `talker-hidden-prefill-final.bin`
/// for `t = 0`; both dumped by the patched oracle into `QWEN_CP_DUMP_DIR`).
fn oracle_hidden_case(case: &str, dump_env: &str, l: &mut Loaded, prefill: PrefillEmbeds) {
    let Ok(dir) = std::env::var(dump_env) else {
        eprintln!("[{case}] {dump_env} not set; skipping oracle-hidden check");
        return;
    };
    let dir = PathBuf::from(dir);
    let golden = golden_frames(case);
    let cfg = RunConfig {
        seed: SEED,
        params: talker_params(),
        codec: l.codec,
    };
    let out = TeacherForcedRun::new(&mut l.talker, cfg)
        .run(&prefill, &golden)
        .expect("talker run");
    let mut oracle: Vec<Vec<f32>> = Vec::new();
    let pre = read_bin_at(&dir.join("talker-hidden-prefill-final.bin"));
    let hs = pre.len() / (pre.len() / 1024).max(1);
    oracle.push(pre[pre.len() - hs..].to_vec());
    for t in 1..golden.len() {
        oracle.push(read_bin_at(&dir.join(format!("talker-hidden-step{t}.bin"))));
    }
    let mut oracle_steps = out.steps.clone();
    let mut herr_sum = 0f64;
    for (t, st) in oracle_steps.iter_mut().enumerate() {
        let (mut num, mut den) = (0f64, 0f64);
        for (a, b) in oracle[t].iter().zip(&st.hidden) {
            num += f64::from(a - b).powi(2);
            den += f64::from(*a).powi(2);
        }
        herr_sum += (num / den).sqrt();
        st.hidden = oracle[t].clone();
    }
    // Per-group logits error with the oracle hidden, averaged over frames.
    let mut gerr = [0f64; ACOUSTIC_GROUPS];
    for (t, frame) in golden.iter().enumerate() {
        let bytes = std::fs::read(dir.join(format!("cp-logits-f{t:03}.bin"))).expect("cp dump");
        let forced: [u32; ACOUSTIC_GROUPS] = frame[1..].try_into().expect("15");
        let (_, tr) =
            l.cp.predict_frame_trace(
                &oracle_steps[t].hidden,
                frame[0],
                &sub_params(),
                SEED,
                c0_subseq(t, FRAME_CODES),
                Some(&forced),
            )
            .expect("trace");
        for g in 0..ACOUSTIC_GROUPS {
            let off = g * 2048 * 4;
            let e = (0..2048)
                .map(|i| {
                    let c =
                        f32::from_le_bytes(bytes[off + 4 * i..off + 4 * i + 4].try_into().unwrap());
                    f64::from((c - tr[g][i]).abs())
                })
                .fold(0f64, f64::max);
            gerr[g] += e / golden.len() as f64;
            if t < 8 {
                eprint!(" {e:.1e}");
            }
        }
        if t < 8 {
            eprintln!(" <- frame {t}");
        }
    }
    eprint!("[{case}] mean max-abs logits err per group (oracle hidden):");
    for (g, e) in gerr.iter().enumerate() {
        eprint!(" {}:{e:.4}", g + 1);
    }
    eprintln!();
    let rep = predictor_tf(&mut l.cp, &oracle_steps, &golden);
    let total = golden.len() * ACOUSTIC_GROUPS;
    let matched: usize = rep.per_group.iter().sum();
    eprintln!(
        "[{case}] talker hidden rel L2 err vs oracle (mean over steps): {:.4}",
        herr_sum / golden.len() as f64
    );
    eprintln!(
        "[{case}] predictor with ORACLE hidden: {matched}/{total} = {:.2}%",
        matched as f64 / total as f64 * 100.0
    );
    eprint!("[{case}] per-group (oracle hidden):");
    for (g, n) in rep.per_group.iter().enumerate() {
        eprint!(" {}:{:.1}", g + 1, *n as f64 / golden.len() as f64 * 100.0);
    }
    eprintln!();
    let mean_ms = rep.frame_ms.iter().sum::<f64>() / golden.len() as f64;
    eprintln!("[{case}] predictor mean {mean_ms:.2} ms/frame");
    assert!(
        matched as f64 / total as f64 >= MIN_AGREEMENT,
        "{case}: predictor with oracle hidden below {:.0}%",
        MIN_AGREEMENT * 100.0
    );
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn plain_cp_oracle_hidden() {
    let mut l = load();
    let prefill = plain_prefill(&l);
    oracle_hidden_case("plain", "QWEN_CP_DUMP_PLAIN", &mut l, prefill);
}

/// Layer-by-layer comparison of the predictor against the oracle's per-layer dump
/// (`cp-layers-f{t}.bin`, every pass x layer output, `[T, 1024]`), oracle hidden as input.
/// Prints the first (pass, layer) whose output differs from the oracle, per frame.
fn layer_bisect(case: &str, dump_env: &str, l: &mut Loaded, frames: usize) {
    let Ok(dir) = std::env::var(dump_env) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let golden = golden_frames(case);
    let pre = read_bin_at(&dir.join("talker-hidden-prefill-final.bin"));
    let hs = 1024usize;
    for (t, frame) in golden.iter().enumerate().take(frames) {
        let h = if t == 0 {
            pre[pre.len() - hs..].to_vec()
        } else {
            read_bin_at(&dir.join(format!("talker-hidden-step{t}.bin")))
        };
        let bytes = std::fs::read(dir.join(format!("cp-layers-f{t:03}.bin"))).expect("layers dump");
        let cpp: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let forced: [u32; ACOUSTIC_GROUPS] = frame[1..].try_into().expect("15");
        l.cp.layer_taps = Some(Vec::new());
        l.cp.predict_frame(
            &h,
            frame[0],
            &sub_params(),
            SEED,
            c0_subseq(t, FRAME_CODES),
            Some(&forced),
        )
        .expect("predict");
        let taps = l.cp.layer_taps.take().unwrap_or_default();
        let mut off = 0usize;
        let mut first = None;
        for (i, tap) in taps.iter().enumerate() {
            let n = tap.len();
            let c = &cpp[off..off + n];
            off += n;
            let (mut maxe, mut at) = (0f32, 0usize);
            for (j, (a, b)) in c.iter().zip(tap).enumerate() {
                let e = (a - b).abs();
                if e > maxe {
                    maxe = e;
                    at = j;
                }
            }
            if maxe > 0.0 && first.is_none() {
                first = Some((i / 5, i % 5, maxe, at, c[at], tap[at]));
            }
        }
        eprintln!(
            "[{case}] frame {t}: first differing (pass, layer, maxerr, idx, cpp, rust) = {first:?}"
        );
    }
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn plain_cp_layer_bisect() {
    let mut l = load();
    layer_bisect("plain", "QWEN_CP_DUMP_PLAIN", &mut l, 8);
}

/// Intra-layer bisect (`cp-stages-f{t}.bin`): first differing stage of the first differing pass.
fn stage_bisect(case: &str, dump_env: &str, l: &mut Loaded, frames: usize) {
    const NAMES: [&str; 10] = [
        "norm1", "q_proj", "k_proj", "v_proj", "q_rope", "k_rope", "attn", "x_attn", "norm2",
        "ffn_gu",
    ];
    let Ok(dir) = std::env::var(dump_env) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let golden = golden_frames(case);
    let pre = read_bin_at(&dir.join("talker-hidden-prefill-final.bin"));
    for (t, frame) in golden.iter().enumerate().take(frames) {
        let h = if t == 0 {
            pre[pre.len() - 1024..].to_vec()
        } else {
            read_bin_at(&dir.join(format!("talker-hidden-step{t}.bin")))
        };
        let bytes = std::fs::read(dir.join(format!("cp-stages-f{t:03}.bin"))).expect("stages dump");
        let cpp: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let forced: [u32; ACOUSTIC_GROUPS] = frame[1..].try_into().expect("15");
        l.cp.stage_taps = Some(Vec::new());
        l.cp.predict_frame(
            &h,
            frame[0],
            &sub_params(),
            SEED,
            c0_subseq(t, FRAME_CODES),
            Some(&forced),
        )
        .expect("predict");
        let taps = l.cp.stage_taps.take().unwrap_or_default();
        let mut off = 0usize;
        let mut found = None;
        for (i, tap) in taps.iter().enumerate() {
            let n = tap.len();
            let c = &cpp[off..off + n];
            off += n;
            let bad = c.iter().zip(tap).position(|(a, b)| a != b);
            if let Some(j) = bad {
                found = Some((i / 10 / 5, i / 10 % 5, NAMES[i % 10], j, c[j], tap[j]));
                break;
            }
        }
        eprintln!(
            "[{case}] frame {t}: first differing (pass, layer, stage, idx, cpp, rust) = {found:?}"
        );
        assert!(
            found.is_none(),
            "{case}: frame {t} predictor stage not bit-exact: {found:?}"
        );
    }
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn plain_cp_stage_bisect() {
    let mut l = load();
    stage_bisect("plain", "QWEN_CP_DUMP_PLAIN", &mut l, 8);
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn clone_jordan_cp_oracle_hidden() {
    let mut l = load();
    let prefill = clone_prefill(&l);
    oracle_hidden_case("clone_jordan", "QWEN_CP_DUMP_CLONE", &mut l, prefill);
}

#[test]
#[ignore = "needs the talker GGUF and a C++ dump dir"]
fn clone_jordan_cp_stage_bisect() {
    let mut l = load();
    stage_bisect("clone_jordan", "QWEN_CP_DUMP_CLONE", &mut l, 8);
}

// ---- Talker intra-layer stage bisect (`QWEN_TK_DUMP_DIR` taps, see qwen-oracle README) ----

const TK_STAGE_NAMES: [&str; 19] = [
    "attn_norm",
    "q_proj",
    "k_proj",
    "v_proj",
    "q_norm",
    "k_norm",
    "q_rope",
    "k_rope",
    "scores",
    "probs",
    "attn",
    "o_proj",
    "x_attn",
    "ffn_norm",
    "gate",
    "up",
    "silu_up",
    "down",
    "x_out",
];

/// Reads an oracle stage file: repeated `[ne0, ne1, ne2, ne3: i32][f32 data]` records.
fn read_tk_stages(path: &std::path::Path) -> Vec<([usize; 4], Vec<f32>)> {
    let bytes = std::fs::read(path).expect("talker stage dump");
    let mut off = 0;
    let mut out = Vec::new();
    while off < bytes.len() {
        let mut ne = [0usize; 4];
        for (i, n) in ne.iter_mut().enumerate() {
            *n = i32::from_le_bytes(bytes[off + 4 * i..off + 4 * i + 4].try_into().unwrap())
                as usize;
        }
        off += 16;
        let n: usize = ne.iter().product();
        let data: Vec<f32> = bytes[off..off + 4 * n]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        off += 4 * n;
        out.push((ne, data));
    }
    out
}

/// Compares Rust stage taps against the oracle's. Scores/probs are compared on the causal
/// window only (oracle layout `[n_pad, T, nq]`, Rust `[nq, T, S]`). Returns the first
/// differing `(layer, stage)` in tap order and prints a per-stage summary of the first layers.
fn compare_stages(
    label: &str,
    rust: &[Vec<f32>],
    cpp: &[([usize; 4], Vec<f32>)],
    start: usize,
) -> Option<(usize, usize)> {
    assert_eq!(rust.len(), cpp.len(), "{label}: stage count");
    let mut first = None;
    let mut shown = 0;
    for (idx, (r, (ne, c))) in rust.iter().zip(cpp).enumerate() {
        let (layer, stage) = (idx / 19, idx % 19);
        let (mut diffs, mut maxe, mut total) = (0usize, 0f32, 0usize);
        if stage == 8 || stage == 9 {
            let (n_pad, tt, nq) = (ne[0], ne[1], ne[2]);
            let s = r.len() / (nq * tt);
            for h in 0..nq {
                for i in 0..tt {
                    for key in 0..=(start + i) {
                        let a = r[(h * tt + i) * s + key];
                        let b = c[(h * tt + i) * n_pad + key];
                        total += 1;
                        if a.to_bits() != b.to_bits() {
                            diffs += 1;
                            maxe = maxe.max((a - b).abs());
                        }
                    }
                }
            }
        } else {
            assert_eq!(
                r.len(),
                c.len(),
                "{label}: layer {layer} {}",
                TK_STAGE_NAMES[stage]
            );
            total = r.len();
            for (a, b) in r.iter().zip(c) {
                if a.to_bits() != b.to_bits() {
                    diffs += 1;
                    maxe = maxe.max((a - b).abs());
                }
            }
        }
        if diffs > 0 {
            if first.is_none() {
                first = Some((layer, stage));
            }
            if shown < 6 {
                shown += 1;
                eprintln!(
                    "[{label}] layer {layer:2} {:9}: {diffs}/{total} differ, max_abs {maxe:.3e}",
                    TK_STAGE_NAMES[stage]
                );
            }
        }
    }
    eprintln!("[{label}] first differing (layer, stage) = {first:?}");
    first
}

fn talker_stage_bisect(case: &str, dump_env: &str, l: &mut Loaded, prefill: PrefillEmbeds) {
    use metanoia_qwen::generate::{next_input_embedding, OverlayCtx};
    use metanoia_qwen::kv_cache::KvCache;
    let Ok(dir) = std::env::var(dump_env) else {
        eprintln!("[{case}] {dump_env} not set; skipping talker stage bisect");
        return;
    };
    let dir = PathBuf::from(dir);
    let golden = golden_frames(case);
    let cfg = l.talker.config().clone();
    let t_ctx = prefill.input_embed.dim(0).unwrap();
    let steps: usize = std::env::var("QWEN_TK_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);
    let mut cache = KvCache::new(
        cfg.num_hidden_layers as usize,
        cfg.num_key_value_heads as usize,
        cfg.head_dim as usize,
        t_ctx + steps + 2,
        &Device::Cpu,
    )
    .unwrap();
    let positions: Vec<[u32; 3]> = (0..t_ctx as u32).map(|p| [p, p, p]).collect();
    let t0 = Instant::now();
    let (_, st) = l
        .talker
        .forward_staged(&prefill.input_embed, &positions, &mut cache)
        .unwrap();
    eprintln!(
        "[{case}] prefill staged: {:.0} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let cpp = read_tk_stages(&dir.join("tk-stages-prefill.bin"));
    let first = compare_stages(&format!("{case} prefill"), &st, &cpp, 0);
    assert_eq!(first, None, "{case}: prefill stages must be bit-exact");
    for step in 1..=steps {
        let ctx = OverlayCtx::from_prefill(&l.talker, &prefill);
        let embed = next_input_embedding(&golden[step - 1], step - 1, &ctx).unwrap();
        let p = cache.len() as u32;
        let t0 = Instant::now();
        let (_, st) = l
            .talker
            .forward_staged(&embed, &[[p, p, p]], &mut cache)
            .unwrap();
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        let cpp = read_tk_stages(&dir.join(format!("tk-stages-step{step}.bin")));
        eprintln!("[{case}] decode {step}: {ms:.0} ms");
        let first = compare_stages(&format!("{case} step {step}"), &st, &cpp, p as usize);
        assert_eq!(
            first, None,
            "{case}: decode step {step} stages must be bit-exact"
        );
    }
}

#[test]
#[ignore = "needs the talker GGUF and a QWEN_TK_DUMP dir"]
fn plain_talker_stage_bisect() {
    let mut l = load();
    let prefill = plain_prefill(&l);
    talker_stage_bisect("plain", "QWEN_TK_DUMP_PLAIN", &mut l, prefill);
}

#[test]
#[ignore = "needs the talker GGUF and a QWEN_TK_DUMP dir"]
fn clone_jordan_talker_stage_bisect() {
    let mut l = load();
    let prefill = clone_prefill(&l);
    talker_stage_bisect("clone_jordan", "QWEN_TK_DUMP_CLONE", &mut l, prefill);
}

/// Micro-benchmark: wall time of one code-predictor frame (15 sequential passes), best and
/// median of 30. Compare `RAYON_NUM_THREADS=1` with the default pool to see threading overhead.
#[test]
#[ignore = "benchmark; needs the real GGUF models"]
fn bench_predictor_frame() {
    let mut l = load();
    let case = "plain";
    let golden = golden_frames(case);
    let (_, h1) = read_bin(case, "talker-hidden-step1.bin");
    let f1 = golden[1];
    let mut times = Vec::new();
    let iters: usize = std::env::var("BENCH_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    for _ in 0..iters {
        let t = Instant::now();
        let _ =
            l.cp.predict_frame(
                &h1,
                f1[0],
                &sub_params(),
                SEED,
                c0_subseq(1, FRAME_CODES),
                None,
            )
            .expect("predict");
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "[bench] predictor frame: best {:.1} ms, median {:.1} ms (threads {})",
        times[0],
        times[times.len() / 2],
        std::env::var("RAYON_NUM_THREADS").unwrap_or_else(|_| "default".into())
    );
}

/// The host-slice fast path must be bit-identical to the tensor path: same frame, all 15
/// heads' logits compared exactly (taps force the tensor path).
#[test]
#[ignore = "needs the real GGUF models"]
fn fast_path_logits_match_tensor_path_exactly() {
    let mut l = load();
    let case = "plain";
    let golden = golden_frames(case);
    let (_, h1) = read_bin(case, "talker-hidden-step1.bin");
    let f1 = golden[1];
    let forced: [u32; ACOUSTIC_GROUPS] = f1[1..].try_into().expect("15 codes");
    let run = |cp: &mut CodePredictor| {
        cp.predict_frame_trace(
            &h1,
            f1[0],
            &sub_params(),
            SEED,
            c0_subseq(1, FRAME_CODES),
            Some(&forced),
        )
        .expect("predict")
    };
    let (fast_codes, fast_logits) = run(&mut l.cp);
    l.cp.layer_taps = Some(Vec::new());
    let (slow_codes, slow_logits) = run(&mut l.cp);
    l.cp.layer_taps = None;
    assert_eq!(fast_codes, slow_codes);
    for (g, (a, b)) in fast_logits.iter().zip(&slow_logits).enumerate() {
        let same = a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits());
        assert!(same, "head {g}: fast and tensor logits differ");
    }
}
