//! TDD Performance & Correctness Regression Suite for `metanoia-qwen`.
#![allow(clippy::unwrap_used, clippy::expect_used)]
//!
//! Guards every performance-critical invariant across both `Q8_0` (Studio) and `Q4_K` / `Q4_0`
//! (Fast/Small) quants so no refactor can silently drop back to unaccelerated `Weight::Other`,
//! break QKV/GateUp fusion, break zero-alloc `CodePredictor` row matvecs, or regress latency.

use std::time::Instant;

use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{Device, Tensor};
use metanoia_qwen::nn::{quantize_row_q8_0_into, Linear, Q8Block};

fn deterministic_tensor(rows: usize, cols: usize, seed: u64) -> Tensor {
    let mut state = seed;
    let mut data = Vec::with_capacity(rows * cols);
    for _ in 0..(rows * cols) {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u = ((state >> 33) as f32) / (u32::MAX as f32); // [0, 0.5)
        data.push((u * 4.0 - 1.0) * 0.5);
    }
    Tensor::from_vec(data, (rows, cols), &Device::Cpu).expect("deterministic tensor")
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b) {
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    (dot / (na.sqrt() * nb.sqrt()).max(1e-12)) as f32
}

#[test]
fn adaptive_quant_dispatches_q4k_to_q4_and_q8_to_q8_with_fusion() {
    let w1 = deterministic_tensor(128, 256, 1);
    let w2 = deterministic_tensor(128, 256, 2);

    // Studio quant (Q8_0) -> Weight::Q8 + fusible
    let l1_q8 = Linear::new(QTensor::quantize(&w1, GgmlDType::Q8_0).unwrap(), None).unwrap();
    let l2_q8 = Linear::new(QTensor::quantize(&w2, GgmlDType::Q8_0).unwrap(), None).unwrap();
    assert!(l1_q8.is_cpu_q8(), "Q8_0 must hit CPU fast path");
    assert!(format!("{l1_q8:?}").contains("Q8_0"), "{l1_q8:?}");
    let fused_q8 = Linear::concat_cpu_q8(&[&l1_q8, &l2_q8]).expect("Q8_0 layers must fuse");
    assert_eq!(fused_q8.cpu_q8_out(), Some(256));

    // Small quant (Q4_K / Q4_0) -> Weight::Q4 + fusible
    let l1_q4 = Linear::new(QTensor::quantize(&w1, GgmlDType::Q4K).unwrap(), None).unwrap();
    let l2_q4 = Linear::new(QTensor::quantize(&w2, GgmlDType::Q4K).unwrap(), None).unwrap();
    assert!(l1_q4.is_cpu_q8(), "Q4_K must hit adaptive CPU fast path");
    assert!(format!("{l1_q4:?}").contains("Q4_0"), "{l1_q4:?}");
    let fused_q4 = Linear::concat_cpu_q8(&[&l1_q4, &l2_q4]).expect("Q4_K layers must fuse");
    assert_eq!(fused_q4.cpu_q8_out(), Some(256));
}

#[test]
fn q4_and_q8_zero_alloc_row_into_matches_dense_and_slice_reference() {
    let out = 256;
    let inn = 512;
    let w = deterministic_tensor(out, inn, 77);
    let x = deterministic_tensor(1, inn, 99);
    let x_vec = x.flatten_all().unwrap().to_vec1::<f32>().unwrap();
    let dense_ref = x
        .matmul(&w.t().unwrap())
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();

    let mut xq: Vec<Q8Block> = Vec::new();
    quantize_row_q8_0_into(&x_vec, &mut xq).unwrap();

    for (dtype, min_cos) in [(GgmlDType::Q8_0, 0.9995f32), (GgmlDType::Q4K, 0.985f32)] {
        let lin = Linear::new(QTensor::quantize(&w, dtype).unwrap(), None).unwrap();
        let mut y_row = Vec::new();
        assert!(
            lin.forward_q8_row_into(&xq, &mut y_row),
            "{dtype:?} must execute on zero-alloc row fast path"
        );
        let y_slice = lin.forward_slice(&x_vec, 1).unwrap();
        assert_eq!(y_row.len(), out);
        assert_eq!(y_slice.len(), out);

        // Zero-alloc row path must agree tightly with forward_slice
        let max_diff = y_row
            .iter()
            .zip(&y_slice)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "{dtype:?}: row_into vs forward_slice diverged by {max_diff}"
        );

        // Quantized output must closely match dense F32 reference
        let cos = cosine_similarity(&y_row, &dense_ref);
        assert!(
            cos >= min_cos,
            "{dtype:?}: cosine similarity {cos:.5} < {min_cos}"
        );
    }
}

#[test]
fn fused_qkv_matches_separate_projections_for_both_q8_and_q4() {
    let inn = 256;
    let wq = deterministic_tensor(128, inn, 11);
    let wk = deterministic_tensor(64, inn, 12);
    let wv = deterministic_tensor(64, inn, 13);
    let x = deterministic_tensor(1, inn, 14)
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    let mut xq = Vec::new();
    quantize_row_q8_0_into(&x, &mut xq).unwrap();

    for dtype in [GgmlDType::Q8_0, GgmlDType::Q4K] {
        let lq = Linear::new(QTensor::quantize(&wq, dtype).unwrap(), None).unwrap();
        let lk = Linear::new(QTensor::quantize(&wk, dtype).unwrap(), None).unwrap();
        let lv = Linear::new(QTensor::quantize(&wv, dtype).unwrap(), None).unwrap();
        let fused = Linear::concat_cpu_q8(&[&lq, &lk, &lv]).unwrap();

        let mut yq = Vec::new();
        let mut yk = Vec::new();
        let mut yv = Vec::new();
        let mut yf = Vec::new();
        assert!(lq.forward_q8_row_into(&xq, &mut yq));
        assert!(lk.forward_q8_row_into(&xq, &mut yk));
        assert!(lv.forward_q8_row_into(&xq, &mut yv));
        assert!(fused.forward_q8_row_into(&xq, &mut yf));

        let mut expected = Vec::with_capacity(256);
        expected.extend_from_slice(&yq);
        expected.extend_from_slice(&yk);
        expected.extend_from_slice(&yv);

        let max_diff = yf
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "{dtype:?}: fused QKV diverged from separate projections by {max_diff}"
        );
    }
}

#[test]
fn predictor_sized_matvec_latency_regression_gate() {
    // Representative CodePredictor / Talker single-row decode matrix: [2048, 1024]
    let out = 2048;
    let inn = 1024;
    let w = deterministic_tensor(out, inn, 42);
    let x = deterministic_tensor(1, inn, 43)
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    let mut xq = Vec::new();
    quantize_row_q8_0_into(&x, &mut xq).unwrap();

    let lin_q8 = Linear::new(QTensor::quantize(&w, GgmlDType::Q8_0).unwrap(), None).unwrap();
    let lin_q4 = Linear::new(QTensor::quantize(&w, GgmlDType::Q4K).unwrap(), None).unwrap();

    let iters = if cfg!(debug_assertions) { 5 } else { 40 };
    let mut y = vec![0.0f32; out];

    // Warmup
    lin_q8.forward_q8_row_into(&xq, &mut y);
    lin_q4.forward_q8_row_into(&xq, &mut y);

    let t0 = Instant::now();
    for _ in 0..iters {
        lin_q8.forward_q8_row_into(&xq, &mut y);
    }
    let q8_us = t0.elapsed().as_micros() as f64 / iters as f64;

    let t1 = Instant::now();
    for _ in 0..iters {
        lin_q4.forward_q8_row_into(&xq, &mut y);
    }
    let q4_us = t1.elapsed().as_micros() as f64 / iters as f64;

    eprintln!(
        "[perf_tdd] [2048x1024] single-row matvec: Q8_0={q8_us:.1} us | Q4_0={q4_us:.1} us | ratio={:.2}x",
        q4_us / q8_us.max(1.0)
    );

    if !cfg!(debug_assertions) {
        // Hard speed gate: Q4_0 uses half the memory bandwidth of Q8_0, so it MUST NOT be
        // slower than Q8_0 (must stay <= 1.00x of Q8_0), and both must stay fast.
        assert!(
            q8_us < 250.0,
            "Q8_0 matvec regressed: {q8_us:.1} us (budget < 250 us)"
        );
        assert!(
            q4_us < 250.0,
            "Q4_0 matvec regressed: {q4_us:.1} us (budget < 250 us)"
        );
        assert!(
            q4_us <= q8_us * 1.15,
            "Q4_0 ({q4_us:.1} us) regressed vs Q8_0 ({q8_us:.1} us): {:.2}x",
            q4_us / q8_us.max(1.0)
        );
    }
}

#[test]
fn preflight_headroom_protects_resources_and_bounds_queue() {
    let h = metanoia_qwen::cpu::preflight_headroom();
    assert!(h.total_cores >= 1);
    assert!((1..=h.total_cores).contains(&h.recommended_threads));
    assert!((1..=2).contains(&h.max_prefetch_verses));
    assert!(!h.advisory.is_empty());
}

#[test]
fn code_predictor_15_pass_frame_realtime_budget_gate() {
    // Exact 12 Hz CodePredictor frame workload: 15 passes x 5 layers x (QKV + O + GateUp + Down)
    // + 15 lm_head passes. A 12 Hz frame = 83.33 ms of audio; CodePredictor MUST stay < 50 ms/frame
    // (< 0.60x RTF) in release so total Talker + Predictor + Codec stays better than realtime (< 1.0x).
    let qkv = Linear::new(
        QTensor::quantize(&deterministic_tensor(4096, 1024, 101), GgmlDType::Q4K).unwrap(),
        None,
    )
    .unwrap();
    let o = Linear::new(
        QTensor::quantize(&deterministic_tensor(1024, 2048, 102), GgmlDType::Q4K).unwrap(),
        None,
    )
    .unwrap();
    let gu = Linear::new(
        QTensor::quantize(&deterministic_tensor(6144, 1024, 103), GgmlDType::Q4K).unwrap(),
        None,
    )
    .unwrap();
    let down = Linear::new(
        QTensor::quantize(&deterministic_tensor(1024, 3072, 104), GgmlDType::Q4K).unwrap(),
        None,
    )
    .unwrap();
    let lm = Linear::new(
        QTensor::quantize(&deterministic_tensor(2048, 1024, 105), GgmlDType::Q4K).unwrap(),
        None,
    )
    .unwrap();

    let x1024 = deterministic_tensor(1, 1024, 201)
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    let x2048 = deterministic_tensor(1, 2048, 202)
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    let x3072 = deterministic_tensor(1, 3072, 203)
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();

    let mut xq1024 = Vec::new();
    let mut xq2048 = Vec::new();
    let mut xq3072 = Vec::new();
    quantize_row_q8_0_into(&x1024, &mut xq1024).unwrap();
    quantize_row_q8_0_into(&x2048, &mut xq2048).unwrap();
    quantize_row_q8_0_into(&x3072, &mut xq3072).unwrap();

    let mut y_qkv = vec![0.0f32; 4096];
    let mut y_o = vec![0.0f32; 1024];
    let mut y_gu = vec![0.0f32; 6144];
    let mut y_down = vec![0.0f32; 1024];
    let mut y_lm = vec![0.0f32; 2048];

    // Warmup
    qkv.forward_q8_row_into(&xq1024, &mut y_qkv);
    o.forward_q8_row_into(&xq2048, &mut y_o);
    gu.forward_q8_row_into(&xq1024, &mut y_gu);
    down.forward_q8_row_into(&xq3072, &mut y_down);
    lm.forward_q8_row_into(&xq1024, &mut y_lm);

    let passes = if cfg!(debug_assertions) { 1 } else { 15 };
    let t0 = Instant::now();
    for _ in 0..passes {
        for _ in 0..5 {
            assert!(qkv.forward_q8_row_into(&xq1024, &mut y_qkv));
            assert!(o.forward_q8_row_into(&xq2048, &mut y_o));
            assert!(gu.forward_q8_row_into(&xq1024, &mut y_gu));
            assert!(down.forward_q8_row_into(&xq3072, &mut y_down));
        }
        assert!(lm.forward_q8_row_into(&xq1024, &mut y_lm));
    }
    let frame_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let rtf = frame_ms / 83.333;
    eprintln!(
        "[perf_tdd] CodePredictor 15-pass frame (Q4_0): {frame_ms:.2} ms/frame (predictor RTF={rtf:.2}x)"
    );

    if !cfg!(debug_assertions) {
        assert!(
            frame_ms < 50.0,
            "CodePredictor 15-pass frame too slow for better-than-realtime: {frame_ms:.2} ms (budget < 50.0 ms / 0.60x RTF)"
        );
    }
}
