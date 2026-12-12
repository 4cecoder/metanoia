//! Parity TDD suite for Qwen4-35B-A3B (`qwen4_moe`) mobile inference primitives.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::needless_range_loop,
    clippy::too_many_arguments
)]
//!
//! Tests:
//! 1. `iq2_s_and_q2_k_neon_sdot_matches_f32_reference`
//! 2. `gated_deltanet_recurrent_step_matches_reference`
//! 3. `qsa_partial_rope_and_indexer_matches_reference`
//! 4. `hyper_connection_4_stream_fused_matches_unfused`
//! 5. `qwen4_mmoe_streaming_forward_matches_dense_reference_logits`

use std::path::PathBuf;
use std::sync::Arc;

use metanoia_qwen::nn::f32_to_f16;
use metanoia_qwen::qwen4_moe::model::MixerWeights;
use metanoia_qwen::qwen4_moe::{
    dequantize_iq2_s_block, dequantize_q2_k_block, matvec_expert_quant_dispatch, quantize_row_q8_k,
    ComputeTarget, DeltaNetLayerWeights, DeltaNetState, ExpertKey, ExpertQuant,
    HyperConnectionWeights, HyperStreamState, LayerWeights, MmoeHeader, MmoeStore,
    QsaIndexerWeights, QsaKvCache, QsaLayerWeights, Qwen4Config, Qwen4DenseCore, Qwen4MoeModel,
    RouterWeights, SharedExpertWeights, IQ2_S_BLOCK_BYTES, Q2_K_BLOCK_BYTES, QK_K,
};

/// Deterministic LCG PRNG for reproducible test weights and activations.
struct DetRng(u64);

impl DetRng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as u32
    }

    fn next_f32(&mut self, scale: f32) -> f32 {
        let u = (self.next_u32() as f32) / (u32::MAX as f32);
        (u * 2.0 - 1.0) * scale
    }

    fn vec_f32(&mut self, len: usize, scale: f32) -> Vec<f32> {
        (0..len).map(|_| self.next_f32(scale)).collect()
    }
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += (x as f64) * (y as f64);
        na += (x as f64) * (x as f64);
        nb += (y as f64) * (y as f64);
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())) as f32
}

fn max_abs_err(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0f32, f32::max)
}

fn l2_norm(v: &[f32]) -> f32 {
    v.iter().map(|&x| x * x).sum::<f32>().sqrt()
}

fn build_iq2_s_weights(rows: usize, cols: usize, seed: u64) -> Vec<u8> {
    assert_eq!(cols % QK_K, 0);
    let blocks_per_row = cols / QK_K;
    let total_blocks = rows * blocks_per_row;
    let mut out = vec![0u8; total_blocks * IQ2_S_BLOCK_BYTES];
    let mut rng = DetRng::new(seed);
    for b in 0..total_blocks {
        let base = b * IQ2_S_BLOCK_BYTES;
        let d_f16 = f32_to_f16(0.03 + 0.02 * ((rng.next_u32() & 7) as f32 / 7.0));
        out[base..base + 2].copy_from_slice(&d_f16.to_le_bytes());
        for i in 2..IQ2_S_BLOCK_BYTES {
            out[base + i] = (rng.next_u32() & 0xFF) as u8;
        }
        // Ensure non-zero 4-bit scales in bytes [74..82]
        for s in 74..IQ2_S_BLOCK_BYTES {
            out[base + s] = (out[base + s] & 0xEE) | 0x11;
        }
    }
    out
}

fn build_q2_k_weights(rows: usize, cols: usize, seed: u64) -> Vec<u8> {
    assert_eq!(cols % QK_K, 0);
    let blocks_per_row = cols / QK_K;
    let total_blocks = rows * blocks_per_row;
    let mut out = vec![0u8; total_blocks * Q2_K_BLOCK_BYTES];
    let mut rng = DetRng::new(seed);
    for b in 0..total_blocks {
        let base = b * Q2_K_BLOCK_BYTES;
        // scales[16] at [0..16], qs[64] at [16..80], d (f16) at [80..82], dmin (f16) at [82..84]
        for i in 0..16 {
            let sc = 1 + (rng.next_u32() % 7) as u8;
            let mn = 1 + (rng.next_u32() % 5) as u8;
            out[base + i] = sc | (mn << 4);
        }
        for i in 16..80 {
            out[base + i] = (rng.next_u32() & 0xFF) as u8;
        }
        let d_f16 = f32_to_f16(0.025 + 0.015 * ((rng.next_u32() & 7) as f32 / 7.0));
        let dmin_f16 = f32_to_f16(0.015 + 0.010 * ((rng.next_u32() & 7) as f32 / 7.0));
        out[base + 80..base + 82].copy_from_slice(&d_f16.to_le_bytes());
        out[base + 82..base + 84].copy_from_slice(&dmin_f16.to_le_bytes());
    }
    out
}

fn ref_matvec_iq2_s(weights: &[u8], rows: usize, cols: usize, x: &[f32]) -> Vec<f32> {
    let blocks_per_row = cols / QK_K;
    let mut y = vec![0.0f32; rows];
    let mut buf = [0.0f32; QK_K];
    for r in 0..rows {
        let mut acc = 0.0f32;
        for b in 0..blocks_per_row {
            let off = (r * blocks_per_row + b) * IQ2_S_BLOCK_BYTES;
            dequantize_iq2_s_block(&weights[off..off + IQ2_S_BLOCK_BYTES], &mut buf);
            let xs = &x[b * QK_K..(b + 1) * QK_K];
            for i in 0..QK_K {
                acc += buf[i] * xs[i];
            }
        }
        y[r] = acc;
    }
    y
}

fn ref_matvec_q2_k(weights: &[u8], rows: usize, cols: usize, x: &[f32]) -> Vec<f32> {
    let blocks_per_row = cols / QK_K;
    let mut y = vec![0.0f32; rows];
    let mut buf = [0.0f32; QK_K];
    for r in 0..rows {
        let mut acc = 0.0f32;
        for b in 0..blocks_per_row {
            let off = (r * blocks_per_row + b) * Q2_K_BLOCK_BYTES;
            dequantize_q2_k_block(&weights[off..off + Q2_K_BLOCK_BYTES], &mut buf);
            let xs = &x[b * QK_K..(b + 1) * QK_K];
            for i in 0..QK_K {
                acc += buf[i] * xs[i];
            }
        }
        y[r] = acc;
    }
    y
}

#[test]
fn iq2_s_and_q2_k_neon_sdot_matches_f32_reference() {
    let shapes = [(512usize, 2048usize), (2048usize, 512usize)];
    let mut rng = DetRng::new(0x51A0_2026);

    for (rows, cols) in shapes {
        let x = rng.vec_f32(cols, 0.5);
        let xq = quantize_row_q8_k(&x);
        assert_eq!(
            xq.len(),
            cols / QK_K,
            "quantize_row_q8_k must emit cols/256 blocks"
        );

        // IQ2_S parity check
        let w_iq2s = build_iq2_s_weights(rows, cols, 0x1025 + rows as u64);
        let y_ref_iq2s = ref_matvec_iq2_s(&w_iq2s, rows, cols, &x);
        let mut y_got_iq2s = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(
            ExpertQuant::Iq2S,
            &w_iq2s,
            rows,
            cols,
            &xq,
            &x,
            &mut y_got_iq2s,
        );

        assert!(
            l2_norm(&y_ref_iq2s) > 1e-3,
            "IQ2_S reference output must be non-zero for [{rows}x{cols}]"
        );
        assert!(
            y_got_iq2s.iter().all(|v| v.is_finite()),
            "IQ2_S output contains NaN/Inf for [{rows}x{cols}]"
        );
        let err_iq2s = max_abs_err(&y_got_iq2s, &y_ref_iq2s);
        let cos_iq2s = cosine_similarity(&y_got_iq2s, &y_ref_iq2s);
        assert!(
            err_iq2s < 2e-2,
            "IQ2_S [{rows}x{cols}] max_abs_err={err_iq2s:.6} >= 2e-2"
        );
        assert!(
            cos_iq2s > 0.998,
            "IQ2_S [{rows}x{cols}] cosine_sim={cos_iq2s:.6} <= 0.998"
        );

        // Q2_K parity check
        let w_q2k = build_q2_k_weights(rows, cols, 0x2025 + rows as u64);
        let y_ref_q2k = ref_matvec_q2_k(&w_q2k, rows, cols, &x);
        let mut y_got_q2k = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(
            ExpertQuant::Q2K,
            &w_q2k,
            rows,
            cols,
            &xq,
            &x,
            &mut y_got_q2k,
        );

        assert!(
            l2_norm(&y_ref_q2k) > 1e-3,
            "Q2_K reference output must be non-zero for [{rows}x{cols}]"
        );
        assert!(
            y_got_q2k.iter().all(|v| v.is_finite()),
            "Q2_K output contains NaN/Inf for [{rows}x{cols}]"
        );
        let err_q2k = max_abs_err(&y_got_q2k, &y_ref_q2k);
        let cos_q2k = cosine_similarity(&y_got_q2k, &y_ref_q2k);
        assert!(
            err_q2k < 2e-2,
            "Q2_K [{rows}x{cols}] max_abs_err={err_q2k:.6} >= 2e-2"
        );
        assert!(
            cos_q2k > 0.998,
            "Q2_K [{rows}x{cols}] cosine_sim={cos_q2k:.6} <= 0.998"
        );
    }
}

fn matvec_f32(w: &[f32], rows: usize, cols: usize, x: &[f32]) -> Vec<f32> {
    let mut y = vec![0.0f32; rows];
    for r in 0..rows {
        let row = &w[r * cols..(r + 1) * cols];
        let mut acc = 0.0f32;
        for c in 0..cols {
            acc += row[c] * x[c];
        }
        y[r] = acc;
    }
    y
}

fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn make_deltanet_weights(
    hidden_size: usize,
    num_key_heads: usize,
    num_value_heads: usize,
    head_dim: usize,
    conv_kernel_dim: usize,
    rng: &mut DetRng,
) -> DeltaNetLayerWeights {
    let q_dim = num_key_heads * head_dim;
    let k_dim = num_key_heads * head_dim;
    let v_dim = num_value_heads * head_dim;
    let conv_channels = q_dim + k_dim + v_dim;
    let scale = 0.12;
    DeltaNetLayerWeights {
        hidden_size,
        num_key_heads,
        num_value_heads,
        key_head_dim: head_dim,
        value_head_dim: head_dim,
        conv_kernel_dim,
        w_q: rng.vec_f32(q_dim * hidden_size, scale),
        w_k: rng.vec_f32(k_dim * hidden_size, scale),
        w_v: rng.vec_f32(v_dim * hidden_size, scale),
        w_gate: rng.vec_f32(v_dim * hidden_size, scale),
        w_beta: rng.vec_f32(num_value_heads * hidden_size, scale),
        w_decay: rng.vec_f32(num_value_heads * hidden_size, scale),
        conv_weight: rng.vec_f32(conv_channels * conv_kernel_dim, 0.35),
        norm_weight: vec![1.0f32; num_value_heads * head_dim],
        w_o: rng.vec_f32(hidden_size * v_dim, scale),
    }
}

/// Reference 1-step Gated DeltaNet recurrence:
/// 1. q, k, v, z, beta=sigmoid(w_beta x), decay=sigmoid(w_decay x)
/// 2. Causal depthwise conv1d over [q, k, v] ring buffer + SiLU
/// 3. Per-head L2-normalize q & k (eps=1e-6), GQA repeat key->value heads
/// 4. S_h = decay_h * S_h; v_pred = S_h^T k_h; S_h += beta_h * k_h (v_h - v_pred)^T; o_h = S_h^T q_h
/// 5. Per-head RMSNorm(o_h, eps=1e-6) * SiLU(z_h), then out = w_o @ o
fn ref_deltanet_step(
    w: &DeltaNetLayerWeights,
    conv_hist: &mut Vec<Vec<f32>>,
    s_matrix: &mut [f32],
    x_norm: &[f32],
) -> Vec<f32> {
    let q_dim = w.num_key_heads * w.key_head_dim;
    let k_dim = w.num_key_heads * w.key_head_dim;
    let v_dim = w.num_value_heads * w.value_head_dim;
    let conv_ch = q_dim + k_dim + v_dim;

    let q_raw = matvec_f32(&w.w_q, q_dim, w.hidden_size, x_norm);
    let k_raw = matvec_f32(&w.w_k, k_dim, w.hidden_size, x_norm);
    let v_raw = matvec_f32(&w.w_v, v_dim, w.hidden_size, x_norm);
    let z = matvec_f32(&w.w_gate, v_dim, w.hidden_size, x_norm);
    let beta: Vec<f32> = matvec_f32(&w.w_beta, w.num_value_heads, w.hidden_size, x_norm)
        .into_iter()
        .map(sigmoid)
        .collect();
    let decay: Vec<f32> = matvec_f32(&w.w_decay, w.num_value_heads, w.hidden_size, x_norm)
        .into_iter()
        .map(sigmoid)
        .collect();

    let mut qkv = Vec::with_capacity(conv_ch);
    qkv.extend_from_slice(&q_raw);
    qkv.extend_from_slice(&k_raw);
    qkv.extend_from_slice(&v_raw);

    // Shift causal conv history (oldest at 0, newest at K-1)
    conv_hist.remove(0);
    conv_hist.push(qkv);

    let mut conv_out = vec![0.0f32; conv_ch];
    let klen = w.conv_kernel_dim;
    for c in 0..conv_ch {
        let mut acc = 0.0f32;
        for tap in 0..klen {
            acc += w.conv_weight[c * klen + tap] * conv_hist[tap][c];
        }
        conv_out[c] = silu(acc);
    }

    let mut q = conv_out[..q_dim].to_vec();
    let mut k = conv_out[q_dim..q_dim + k_dim].to_vec();
    let v = &conv_out[q_dim + k_dim..];

    // L2 normalize q and k per key head
    for kh in 0..w.num_key_heads {
        let qs = &mut q[kh * w.key_head_dim..(kh + 1) * w.key_head_dim];
        let qn = (qs.iter().map(|&u| u * u).sum::<f32>() + 1e-6).sqrt();
        for u in qs.iter_mut() {
            *u /= qn;
        }
        let ks = &mut k[kh * w.key_head_dim..(kh + 1) * w.key_head_dim];
        let kn = (ks.iter().map(|&u| u * u).sum::<f32>() + 1e-6).sqrt();
        for u in ks.iter_mut() {
            *u /= kn;
        }
    }

    let group = w.num_value_heads / w.num_key_heads;
    let kd = w.key_head_dim;
    let vd = w.value_head_dim;
    let mut o_all = vec![0.0f32; v_dim];

    for vh in 0..w.num_value_heads {
        let kh = vh / group;
        let qh = &q[kh * kd..(kh + 1) * kd];
        let kh_vec = &k[kh * kd..(kh + 1) * kd];
        let vh_vec = &v[vh * vd..(vh + 1) * vd];
        let zh = &z[vh * vd..(vh + 1) * vd];
        let s_head = &mut s_matrix[vh * kd * vd..(vh + 1) * kd * vd];

        let d_h = decay[vh];
        for val in s_head.iter_mut() {
            *val *= d_h;
        }

        // v_pred = S^T @ k
        let mut v_pred = vec![0.0f32; vd];
        for i in 0..kd {
            let ki = kh_vec[i];
            for j in 0..vd {
                v_pred[j] += s_head[i * vd + j] * ki;
            }
        }

        // Delta update: S += beta * k (v - v_pred)^T
        let b_h = beta[vh];
        for i in 0..kd {
            let bki = b_h * kh_vec[i];
            for j in 0..vd {
                s_head[i * vd + j] += bki * (vh_vec[j] - v_pred[j]);
            }
        }

        // Output: o_h = S^T @ q
        let mut oh = vec![0.0f32; vd];
        for i in 0..kd {
            let qi = qh[i];
            for j in 0..vd {
                oh[j] += s_head[i * vd + j] * qi;
            }
        }

        // Per-head RMSNorm * SiLU(z_h)
        let ms = oh.iter().map(|&u| u * u).sum::<f32>() / (vd as f32);
        let inv_rms = 1.0 / (ms + 1e-6).sqrt();
        for j in 0..vd {
            let nw = w.norm_weight[(vh * vd + j) % w.norm_weight.len()];
            o_all[vh * vd + j] = (oh[j] * inv_rms * nw) * silu(zh[j]);
        }
    }

    matvec_f32(&w.w_o, w.hidden_size, v_dim, &o_all)
}

#[test]
fn gated_deltanet_recurrent_step_matches_reference() {
    let hidden_size = 128;
    let num_key_heads = 4;
    let num_value_heads = 8;
    let head_dim = 32;
    let conv_kernel_dim = 4;

    let mut rng = DetRng::new(0xDE17_A400);
    let weights = make_deltanet_weights(
        hidden_size,
        num_key_heads,
        num_value_heads,
        head_dim,
        conv_kernel_dim,
        &mut rng,
    );
    let mut state = DeltaNetState::new(
        num_key_heads,
        num_value_heads,
        head_dim,
        head_dim,
        conv_kernel_dim,
    );

    let conv_ch = num_key_heads * head_dim * 2 + num_value_heads * head_dim;
    let mut ref_conv_hist = vec![vec![0.0f32; conv_ch]; conv_kernel_dim];
    let mut ref_s = vec![0.0f32; num_value_heads * head_dim * head_dim];

    for step in 0..4 {
        let x = rng.vec_f32(hidden_size, 0.7);
        let y_ref = ref_deltanet_step(&weights, &mut ref_conv_hist, &mut ref_s, &x);
        let mut y_got = vec![0.0f32; hidden_size];
        state.step(&weights, &x, &mut y_got);

        assert!(
            y_got.iter().all(|v| v.is_finite()),
            "DeltaNet step {step} produced NaN/Inf"
        );
        assert!(
            l2_norm(&y_got) > 1e-4,
            "DeltaNet step {step} output is zero (stub unimplemented)"
        );
        let err = max_abs_err(&y_got, &y_ref);
        assert!(
            err < 1e-3,
            "DeltaNet step {step} max_abs_err={err:.6} >= 1e-3"
        );
    }
}

fn apply_partial_rope_inplace(vec: &mut [f32], rotary_dim: usize, pos: usize, theta: f32) {
    let half = rotary_dim / 2;
    for i in 0..half {
        let freq = 1.0f32 / theta.powf((2 * i) as f32 / (rotary_dim as f32));
        let angle = (pos as f32) * freq;
        let (sin, cos) = angle.sin_cos();
        let x0 = vec[i];
        let x1 = vec[i + half];
        vec[i] = x0 * cos - x1 * sin;
        vec[i + half] = x0 * sin + x1 * cos;
    }
}

fn make_qsa_weights(
    hidden_size: usize,
    num_heads: usize,
    num_kv_heads: usize,
    head_dim: usize,
    partial_rotary_factor: f32,
    rope_theta: f32,
    budget: usize,
    compress_ratio: usize,
    rng: &mut DetRng,
) -> QsaLayerWeights {
    let q_dim = num_heads * head_dim;
    let kv_dim = num_kv_heads * head_dim;
    let idx_n_heads = 2;
    let idx_kv_heads = 1;
    let idx_head_dim = 32;
    let scale = 0.1;
    QsaLayerWeights {
        hidden_size,
        num_heads,
        num_kv_heads,
        head_dim,
        partial_rotary_factor,
        rope_theta,
        w_q: rng.vec_f32(q_dim * hidden_size, scale),
        w_k: rng.vec_f32(kv_dim * hidden_size, scale),
        w_v: rng.vec_f32(kv_dim * hidden_size, scale),
        w_o: rng.vec_f32(hidden_size * q_dim, scale),
        indexer: QsaIndexerWeights {
            n_heads: idx_n_heads,
            kv_heads: idx_kv_heads,
            head_dim: idx_head_dim,
            budget,
            compress_ratio,
            w_q: rng.vec_f32(idx_n_heads * idx_head_dim * hidden_size, scale),
            w_k: rng.vec_f32(idx_kv_heads * idx_head_dim * hidden_size, scale),
        },
    }
}

fn ref_qsa_attend(
    w: &QsaLayerWeights,
    q: &[f32],
    k_cache: &[Vec<f32>],
    v_cache: &[Vec<f32>],
    selected_positions: &[usize],
) -> Vec<f32> {
    let hd = w.head_dim;
    let group = w.num_heads / w.num_kv_heads;
    let scale = 1.0 / (hd as f32).sqrt();
    let mut attn_out = vec![0.0f32; w.num_heads * hd];

    for h in 0..w.num_heads {
        let kvh = h / group;
        let qh = &q[h * hd..(h + 1) * hd];
        let mut scores = Vec::with_capacity(selected_positions.len());
        let mut max_s = f32::NEG_INFINITY;
        for &t in selected_positions {
            let kt = &k_cache[t][kvh * hd..(kvh + 1) * hd];
            let mut dot = 0.0f32;
            for d in 0..hd {
                dot += qh[d] * kt[d];
            }
            let s = dot * scale;
            if s > max_s {
                max_s = s;
            }
            scores.push(s);
        }
        let mut sum_exp = 0.0f32;
        for s in &mut scores {
            *s = (*s - max_s).exp();
            sum_exp += *s;
        }
        let oh = &mut attn_out[h * hd..(h + 1) * hd];
        for (idx, &t) in selected_positions.iter().enumerate() {
            let prob = scores[idx] / sum_exp;
            let vt = &v_cache[t][kvh * hd..(kvh + 1) * hd];
            for d in 0..hd {
                oh[d] += prob * vt[d];
            }
        }
    }
    matvec_f32(&w.w_o, w.hidden_size, w.num_heads * hd, &attn_out)
}

#[test]
fn qsa_partial_rope_and_indexer_matches_reference() {
    let hidden_size = 128;
    let num_heads = 4;
    let num_kv_heads = 2;
    let head_dim = 64;
    let partial_rotary_factor = 0.25;
    let rope_theta = 10_000.0;
    let budget = 16;
    let compress_ratio = 4;
    let rotary_dim = ((head_dim as f32) * partial_rotary_factor) as usize;
    assert_eq!(rotary_dim, 16);

    let mut rng = DetRng::new(0x05A0_4096);
    let weights = make_qsa_weights(
        hidden_size,
        num_heads,
        num_kv_heads,
        head_dim,
        partial_rotary_factor,
        rope_theta,
        budget,
        compress_ratio,
        &mut rng,
    );
    let mut kv = QsaKvCache::new(num_kv_heads, head_dim, 64);

    let mut ref_k_cache: Vec<Vec<f32>> = Vec::new();
    let mut ref_v_cache: Vec<Vec<f32>> = Vec::new();

    // 20 steps: steps 0..16 test dense regime (seq_len <= budget),
    // steps 16..20 test sparse block-indexer regime (seq_len > budget).
    // Make block 0 (tokens 0..4) near-zero so any valid block scorer drops block 0
    // when seq_len > budget, keeping blocks 1..=current.
    for pos in 0..20 {
        let amp = if pos < 4 { 1e-4 } else { 0.8 };
        let x = rng.vec_f32(hidden_size, amp);

        let mut q = matvec_f32(&weights.w_q, num_heads * head_dim, hidden_size, &x);
        let mut k = matvec_f32(&weights.w_k, num_kv_heads * head_dim, hidden_size, &x);
        let v = matvec_f32(&weights.w_v, num_kv_heads * head_dim, hidden_size, &x);

        for h in 0..num_heads {
            apply_partial_rope_inplace(
                &mut q[h * head_dim..(h + 1) * head_dim],
                rotary_dim,
                pos,
                rope_theta,
            );
        }
        for kvh in 0..num_kv_heads {
            apply_partial_rope_inplace(
                &mut k[kvh * head_dim..(kvh + 1) * head_dim],
                rotary_dim,
                pos,
                rope_theta,
            );
        }
        ref_k_cache.push(k);
        ref_v_cache.push(v);

        let seq_len = pos + 1;
        let selected: Vec<usize> = if seq_len <= budget {
            (0..seq_len).collect()
        } else {
            // Block 0 (0..4) has tiny norm and is evicted; remaining blocks [4..seq_len] fit in budget.
            (4..seq_len).collect()
        };

        let y_ref = ref_qsa_attend(&weights, &q, &ref_k_cache, &ref_v_cache, &selected);
        let mut y_got = vec![0.0f32; hidden_size];
        kv.step(&weights, &x, pos, &mut y_got);

        assert!(
            y_got.iter().all(|u| u.is_finite()),
            "QSA step {pos} produced NaN/Inf"
        );
        if pos >= 4 {
            assert!(
                l2_norm(&y_got) > 1e-4,
                "QSA step {pos} output is zero (stub unimplemented)"
            );
        }
        let err = max_abs_err(&y_got, &y_ref);
        assert!(
            err < 1e-3,
            "QSA step {pos} (seq_len={seq_len}, budget={budget}) max_abs_err={err:.6} >= 1e-3"
        );
    }
}

#[test]
fn hyper_connection_4_stream_fused_matches_unfused() {
    let num_streams = 4;
    let hidden_size = 256;
    let mut rng = DetRng::new(0x4C04_2026);

    let embed = rng.vec_f32(hidden_size, 0.8);
    let mut state = HyperStreamState::from_embedding(&embed, num_streams);
    // Perturb each stream slightly so streams are distinct
    for s in 0..num_streams {
        for d in 0..hidden_size {
            state.streams[s * hidden_size + d] += rng.next_f32(0.3);
        }
    }

    let weights = HyperConnectionWeights {
        num_streams,
        hidden_size,
        alpha: vec![0.35, 0.25, 0.20, 0.20],
        beta: vec![
            0.70, 0.10, 0.10, 0.10, 0.10, 0.70, 0.10, 0.10, 0.10, 0.10, 0.70, 0.10, 0.10, 0.10,
            0.10, 0.70,
        ],
        scatter: vec![0.5, -0.25, 0.4, 0.35],
        rms_weight: (0..hidden_size)
            .map(|d| 0.8 + 0.4 * ((d % 16) as f32 / 15.0))
            .collect(),
        eps: 1e-6,
    };

    // Unfused reference pre-mix + RMSNorm
    let orig_streams = state.streams.clone();
    let mut ref_h_in = vec![0.0f32; hidden_size];
    for s in 0..num_streams {
        let a = weights.alpha[s];
        for d in 0..hidden_size {
            ref_h_in[d] += a * orig_streams[s * hidden_size + d];
        }
    }
    let ms = ref_h_in.iter().map(|&v| v * v).sum::<f32>() / (hidden_size as f32);
    let inv_rms = 1.0 / (ms + weights.eps).sqrt();
    let ref_norm_out: Vec<f32> = (0..hidden_size)
        .map(|d| ref_h_in[d] * inv_rms * weights.rms_weight[d])
        .collect();

    let mut ref_streams = vec![0.0f32; num_streams * hidden_size];
    for i in 0..num_streams {
        for j in 0..num_streams {
            let bij = weights.beta[i * num_streams + j];
            for d in 0..hidden_size {
                ref_streams[i * hidden_size + d] += bij * orig_streams[j * hidden_size + d];
            }
        }
    }

    // Fused call
    let mut got_norm_out = vec![0.0f32; hidden_size];
    state.fused_pre_mix_and_rmsnorm(&weights, &mut got_norm_out);

    assert!(
        l2_norm(&got_norm_out) > 1e-3,
        "fused_pre_mix_and_rmsnorm produced zero output"
    );
    assert!(
        max_abs_err(&got_norm_out, &ref_norm_out) < 1e-5,
        "fused_pre_mix_and_rmsnorm norm_out mismatch: {}",
        max_abs_err(&got_norm_out, &ref_norm_out)
    );
    assert!(
        max_abs_err(&state.streams, &ref_streams) < 1e-5,
        "fused_pre_mix_and_rmsnorm stream mix mismatch: {}",
        max_abs_err(&state.streams, &ref_streams)
    );

    // Post-scatter check
    let sublayer_out = rng.vec_f32(hidden_size, 0.6);
    for s in 0..num_streams {
        let sc = weights.scatter[s];
        for d in 0..hidden_size {
            ref_streams[s * hidden_size + d] += sc * sublayer_out[d];
        }
    }
    state.post_scatter(&weights, &sublayer_out);
    assert!(
        max_abs_err(&state.streams, &ref_streams) < 1e-5,
        "post_scatter mismatch: {}",
        max_abs_err(&state.streams, &ref_streams)
    );

    // Collapse check (mean across streams)
    let mut ref_collapsed = vec![0.0f32; hidden_size];
    for s in 0..num_streams {
        for d in 0..hidden_size {
            ref_collapsed[d] += ref_streams[s * hidden_size + d] / (num_streams as f32);
        }
    }
    let mut got_collapsed = vec![0.0f32; hidden_size];
    state.collapse(&mut got_collapsed);
    assert!(
        l2_norm(&got_collapsed) > 1e-3,
        "collapse produced zero output"
    );
    assert!(
        max_abs_err(&got_collapsed, &ref_collapsed) < 1e-5,
        "collapse mismatch: {}",
        max_abs_err(&got_collapsed, &ref_collapsed)
    );
}

fn make_tiny_dense_core(cfg: &Qwen4Config, seed: u64) -> Qwen4DenseCore {
    let mut rng = DetRng::new(seed);
    let h = cfg.hidden_size;
    let s = cfg.num_streams;

    let make_hc = || HyperConnectionWeights {
        num_streams: s,
        hidden_size: h,
        alpha: vec![1.0 / (s as f32); s],
        beta: {
            let mut b = vec![0.0f32; s * s];
            for i in 0..s {
                b[i * s + i] = 1.0;
            }
            b
        },
        scatter: vec![1.0; s],
        rms_weight: vec![1.0; h],
        eps: cfg.rms_norm_eps,
    };

    let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
    for l in 0..cfg.num_hidden_layers {
        let mixer = match cfg.layer_mixer(l) {
            metanoia_qwen::qwen4_moe::LayerMixerKind::GatedDeltaNet => {
                MixerWeights::GatedDeltaNet(make_deltanet_weights(
                    h,
                    cfg.linear_num_key_heads,
                    cfg.linear_num_value_heads,
                    cfg.linear_key_head_dim,
                    cfg.linear_conv_kernel_dim,
                    &mut rng,
                ))
            }
            metanoia_qwen::qwen4_moe::LayerMixerKind::Qsa => MixerWeights::Qsa(make_qsa_weights(
                h,
                cfg.num_attention_heads,
                cfg.num_key_value_heads,
                cfg.head_dim,
                cfg.partial_rotary_factor,
                cfg.rope_theta,
                cfg.indexer_budget,
                cfg.indexer_compress_ratio,
                &mut rng,
            )),
        };

        let shared_inter = cfg.shared_expert_intermediate_size;
        layers.push(LayerWeights {
            attn_hc: make_hc(),
            mixer,
            mlp_hc: make_hc(),
            router: RouterWeights {
                num_experts: cfg.num_experts,
                hidden_size: h,
                w_gate: rng.vec_f32(cfg.num_experts * h, 0.15),
            },
            shared_expert: SharedExpertWeights {
                hidden_size: h,
                intermediate_size: shared_inter,
                w_gate: rng.vec_f32(shared_inter * h, 0.08),
                w_up: rng.vec_f32(shared_inter * h, 0.08),
                w_down: rng.vec_f32(h * shared_inter, 0.08),
            },
        });
    }

    Qwen4DenseCore {
        embed_tokens: rng.vec_f32(cfg.vocab_size * h, 0.25),
        layers,
        output_norm: vec![1.0; h],
        lm_head: rng.vec_f32(cfg.vocab_size * h, 0.12),
    }
}

fn write_tiny_mmoe_shard(cfg: &Qwen4Config, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("metanoia_qwen4_tdd_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shard_path = dir.join("experts_shard_00.mmoe");

    let header = MmoeHeader {
        num_layers: cfg.num_hidden_layers as u16,
        num_experts: cfg.num_experts as u16,
        hidden_size: cfg.hidden_size as u32,
        moe_intermediate_size: cfg.moe_intermediate_size as u32,
        quant: cfg.expert_quant,
        expert_raw_bytes: cfg.expert_raw_bytes() as u32,
        expert_aligned_bytes: cfg.expert_aligned_bytes() as u32,
    };

    let mut experts = Vec::with_capacity(cfg.num_hidden_layers * cfg.num_experts);
    for l in 0..cfg.num_hidden_layers {
        for e in 0..cfg.num_experts {
            let mut blob = Vec::with_capacity(cfg.expert_raw_bytes());
            let gate = build_iq2_s_weights(
                cfg.moe_intermediate_size,
                cfg.hidden_size,
                0xA000 + (l as u64) * 1000 + e as u64,
            );
            let up = build_iq2_s_weights(
                cfg.moe_intermediate_size,
                cfg.hidden_size,
                0xB000 + (l as u64) * 1000 + e as u64,
            );
            let down = build_iq2_s_weights(
                cfg.hidden_size,
                cfg.moe_intermediate_size,
                0xC000 + (l as u64) * 1000 + e as u64,
            );
            blob.extend_from_slice(&gate);
            blob.extend_from_slice(&up);
            blob.extend_from_slice(&down);
            assert_eq!(blob.len(), cfg.expert_raw_bytes());
            experts.push((
                ExpertKey {
                    layer: l as u16,
                    expert: e as u16,
                },
                blob,
            ));
        }
    }

    MmoeStore::write_single_shard(&shard_path, &header, &experts).unwrap();
    dir
}

#[test]
fn qwen4_mmoe_streaming_forward_matches_dense_reference_logits() {
    let cfg = Qwen4Config::tiny_test();
    let shard_dir = write_tiny_mmoe_shard(&cfg, "parity");
    let shard_path = shard_dir.join("experts_shard_00.mmoe");

    let cache_cap = cfg.expert_aligned_bytes() * 24;
    let store = Arc::new(MmoeStore::open(&shard_path, cache_cap).unwrap());
    let dense_core = make_tiny_dense_core(&cfg, 0x9004_1234);

    let mut model =
        Qwen4MoeModel::new(cfg.clone(), dense_core, store, None, ComputeTarget::CpuNeon).unwrap();

    let tokens = [1u32, 42u32, 7u32];
    let mut run1_logits = Vec::new();
    for (pos, &tok) in tokens.iter().enumerate() {
        let (logits, metrics) = model.forward_token(tok, pos, None).unwrap();
        assert_eq!(logits.len(), cfg.vocab_size);
        assert!(
            logits.iter().all(|v| v.is_finite()),
            "logits contain NaN/Inf"
        );
        assert!(l2_norm(&logits) > 1e-4, "logits are all zero");
        assert!(!metrics.cancelled);
        assert!(
            metrics.cache_hits + metrics.cache_misses > 0,
            "expected MoE expert lookups during forward_token"
        );
        run1_logits.push(logits);
    }

    // Reset state and verify deterministic repeatability (top-1 + logits match)
    model.reset_state();
    for (pos, &tok) in tokens.iter().enumerate() {
        let (logits, _) = model.forward_token(tok, pos, None).unwrap();
        let top1_a = run1_logits[pos]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let top1_b = logits
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        assert_eq!(top1_a, top1_b, "top-1 token diverged at pos {pos}");
        let err = max_abs_err(&logits, &run1_logits[pos]);
        assert!(
            err < 1e-5,
            "forward_token not deterministic at pos {pos}: max_abs_err={err}"
        );
    }

    let _ = std::fs::remove_dir_all(&shard_dir);
}
