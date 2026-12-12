//! Performance & adaptive-dispatch TDD gates for Qwen4-35B-A3B (`qwen4_moe`).
#![allow(clippy::unwrap_used, clippy::expect_used)]
//!
//! Tests:
//! 1. `mmoe_expert_lru_zipf_hit_rate_and_bounded_eviction`
//! 2. `iq2_s_8_expert_layer_matvec_latency_budget_gate`
//! 3. `qwen4_cancel_token_barge_in_under_20ms`
//! 4. `adaptive_dispatch_routes_all_quant_and_mixer_variants`

use std::sync::Arc;
use std::time::{Duration, Instant};

use metanoia_qwen::nn::f32_to_f16;
use metanoia_qwen::qwen4_moe::model::MixerWeights;
use metanoia_qwen::qwen4_moe::{
    matvec_expert_quant_dispatch, quantize_row_q8_k, ComputeTarget, DeltaNetLayerWeights,
    ExpertBlob, ExpertKey, ExpertLruCache, ExpertQuant, HyperConnectionWeights, LayerMixerKind,
    LayerWeights, MmoeHeader, MmoeStore, QsaIndexerWeights, QsaLayerWeights, Qwen4CancelToken,
    Qwen4Config, Qwen4DenseCore, Qwen4MoeModel, RouterWeights, SharedExpertWeights,
    IQ2_S_BLOCK_BYTES, IQ2_XS_BLOCK_BYTES, Q2_K_BLOCK_BYTES, QK_K,
};

struct DetRng(u64);

impl DetRng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn next_f64_01(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn next_f32(&mut self, scale: f32) -> f32 {
        let u = ((self.next_u64() >> 32) as f32) / (u32::MAX as f32);
        (u * 2.0 - 1.0) * scale
    }
}

fn build_iq2_s_weights(rows: usize, cols: usize, seed: u64) -> Vec<u8> {
    let total_blocks = rows * (cols / QK_K);
    let mut out = vec![0u8; total_blocks * IQ2_S_BLOCK_BYTES];
    let mut rng = DetRng::new(seed);
    let d_f16 = f32_to_f16(0.04);
    for b in 0..total_blocks {
        let base = b * IQ2_S_BLOCK_BYTES;
        out[base..base + 2].copy_from_slice(&d_f16.to_le_bytes());
        for i in 2..IQ2_S_BLOCK_BYTES {
            out[base + i] = (rng.next_u64() & 0xFF) as u8;
        }
        for s in 74..IQ2_S_BLOCK_BYTES {
            out[base + s] = (out[base + s] & 0xEE) | 0x11;
        }
    }
    out
}

fn build_iq2_xs_weights(rows: usize, cols: usize, seed: u64) -> Vec<u8> {
    let total_blocks = rows * (cols / QK_K);
    let mut out = vec![0u8; total_blocks * IQ2_XS_BLOCK_BYTES];
    let mut rng = DetRng::new(seed);
    let d_f16 = f32_to_f16(0.04);
    for b in 0..total_blocks {
        let base = b * IQ2_XS_BLOCK_BYTES;
        out[base..base + 2].copy_from_slice(&d_f16.to_le_bytes());
        for i in 2..IQ2_XS_BLOCK_BYTES {
            out[base + i] = (rng.next_u64() & 0xFF) as u8;
        }
        for s in 66..IQ2_XS_BLOCK_BYTES {
            out[base + s] = (out[base + s] & 0xEE) | 0x11;
        }
    }
    out
}

fn build_q2_k_weights(rows: usize, cols: usize, seed: u64) -> Vec<u8> {
    let total_blocks = rows * (cols / QK_K);
    let mut out = vec![0u8; total_blocks * Q2_K_BLOCK_BYTES];
    let mut rng = DetRng::new(seed);
    let d_f16 = f32_to_f16(0.03);
    let dmin_f16 = f32_to_f16(0.015);
    for b in 0..total_blocks {
        let base = b * Q2_K_BLOCK_BYTES;
        for i in 0..16 {
            out[base + i] = 0x23;
        }
        for i in 16..80 {
            out[base + i] = (rng.next_u64() & 0xFF) as u8;
        }
        out[base + 80..base + 82].copy_from_slice(&d_f16.to_le_bytes());
        out[base + 82..base + 84].copy_from_slice(&dmin_f16.to_le_bytes());
    }
    out
}

#[test]
fn mmoe_expert_lru_zipf_hit_rate_and_bounded_eviction() {
    const TOTAL_EXPERTS: usize = 10_240; // 40 layers * 256 experts
    const CAPACITY_SLOTS: usize = 1_638; // ~16% cache capacity
    const SLOT_BYTES: usize = 1024;
    const CAP_BYTES: usize = CAPACITY_SLOTS * SLOT_BYTES;
    const ACCESSES: usize = 25_000;
    const ZIPF_S: f64 = 1.08;

    // Build exact Zipf CDF over 10,240 experts
    let mut cdf = Vec::with_capacity(TOTAL_EXPERTS);
    let mut total_w = 0.0f64;
    for r in 1..=TOTAL_EXPERTS {
        total_w += 1.0 / (r as f64).powf(ZIPF_S);
        cdf.push(total_w);
    }
    for v in &mut cdf {
        *v /= total_w;
    }

    let mut cache = ExpertLruCache::new(CAP_BYTES, SLOT_BYTES);
    let mut rng = DetRng::new(0x21DF_2026);

    for _ in 0..ACCESSES {
        let u = rng.next_f64_01();
        let rank = cdf.partition_point(|&c| c < u).min(TOTAL_EXPERTS - 1);
        let key = ExpertKey {
            layer: (rank / 256) as u16,
            expert: (rank % 256) as u16,
        };
        if cache.get(key).is_none() {
            let blob = Arc::new(ExpertBlob {
                key,
                data: vec![(rank & 0xFF) as u8; SLOT_BYTES],
            });
            cache.insert(blob);
        }
        assert!(
            cache.resident_bytes() <= cache.cap_bytes(),
            "LRU exceeded cap: resident={} > cap={}",
            cache.resident_bytes(),
            cache.cap_bytes()
        );
    }

    let hit_rate = cache.hit_rate();
    eprintln!(
        "[qwen4_perf_tdd] Zipf LRU hit_rate={:.2}% resident={} B cap={} B slots={}",
        hit_rate * 100.0,
        cache.resident_bytes(),
        cache.cap_bytes(),
        cache.len()
    );
    assert!(
        hit_rate >= 0.55,
        "Zipf LRU hit rate {:.2}% < 55.0%",
        hit_rate * 100.0
    );
    assert!(cache.len() <= CAPACITY_SLOTS);
    assert!(cache.resident_bytes() <= CAP_BYTES);
}

#[test]
fn iq2_s_8_expert_layer_matvec_latency_budget_gate() {
    const ACTIVE_EXPERTS: usize = 8;
    const HIDDEN: usize = 2048;
    const INTER: usize = 512;

    let mut rng = DetRng::new(0x8E00_2048);
    let x_hidden: Vec<f32> = (0..HIDDEN).map(|_| rng.next_f32(0.5)).collect();
    let x_inter: Vec<f32> = (0..INTER).map(|_| rng.next_f32(0.5)).collect();

    let experts: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = (0..ACTIVE_EXPERTS)
        .map(|e| {
            (
                build_iq2_s_weights(INTER, HIDDEN, 0x100 + e as u64),
                build_iq2_s_weights(INTER, HIDDEN, 0x200 + e as u64),
                build_iq2_s_weights(HIDDEN, INTER, 0x300 + e as u64),
            )
        })
        .collect();

    let mut y_gate = vec![0.0f32; INTER];
    let mut y_up = vec![0.0f32; INTER];
    let mut y_down = vec![0.0f32; HIDDEN];

    let run_one_layer = |y_g: &mut [f32], y_u: &mut [f32], y_d: &mut [f32]| -> f32 {
        let xq_h = quantize_row_q8_k(&x_hidden);
        let xq_i = quantize_row_q8_k(&x_inter);
        let mut checksum = 0.0f32;
        for (w_gate, w_up, w_down) in &experts {
            matvec_expert_quant_dispatch(
                ExpertQuant::Iq2S,
                w_gate,
                INTER,
                HIDDEN,
                &xq_h,
                &x_hidden,
                y_g,
            );
            matvec_expert_quant_dispatch(
                ExpertQuant::Iq2S,
                w_up,
                INTER,
                HIDDEN,
                &xq_h,
                &x_hidden,
                y_u,
            );
            matvec_expert_quant_dispatch(
                ExpertQuant::Iq2S,
                w_down,
                HIDDEN,
                INTER,
                &xq_i,
                &x_inter,
                y_d,
            );
            checksum += y_d[0].abs() + y_g[0].abs() + y_u[0].abs();
        }
        checksum
    };

    // Warmup
    let warm = run_one_layer(&mut y_gate, &mut y_up, &mut y_down);
    assert!(
        warm.is_finite() && warm > 1e-4,
        "IQ2_S matvec produced zero/NaN output"
    );

    let iters = if cfg!(debug_assertions) { 2 } else { 8 };
    let t0 = Instant::now();
    let mut acc = 0.0f32;
    for _ in 0..iters {
        acc += run_one_layer(&mut y_gate, &mut y_up, &mut y_down);
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let ms_per_layer = elapsed_ms / (iters as f64);

    eprintln!(
        "[qwen4_perf_tdd] IQ2_S 8-expert layer (3x[512x2048]): {ms_per_layer:.3} ms/layer (checksum={acc:.3})"
    );

    #[cfg(not(debug_assertions))]
    assert!(
        ms_per_layer < 15.0,
        "IQ2_S 8-expert layer latency {ms_per_layer:.3} ms/layer exceeded 15.0 ms release budget"
    );
}

fn make_minimal_tiny_model(
    tag: &str,
    target: ComputeTarget,
) -> (Qwen4MoeModel, std::path::PathBuf) {
    let cfg = Qwen4Config::tiny_test();
    let dir =
        std::env::temp_dir().join(format!("metanoia_qwen4_perf_{tag}_{}", std::process::id()));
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

    let raw = cfg.expert_raw_bytes();
    let mut experts = Vec::with_capacity(cfg.num_hidden_layers * cfg.num_experts);
    for l in 0..cfg.num_hidden_layers {
        for e in 0..cfg.num_experts {
            experts.push((
                ExpertKey {
                    layer: l as u16,
                    expert: e as u16,
                },
                vec![0x11u8; raw],
            ));
        }
    }
    MmoeStore::write_single_shard(&shard_path, &header, &experts).unwrap();
    let store = Arc::new(MmoeStore::open(&shard_path, cfg.expert_aligned_bytes() * 8).unwrap());

    let h = cfg.hidden_size;
    let s = cfg.num_streams;
    let make_hc = || HyperConnectionWeights {
        num_streams: s,
        hidden_size: h,
        alpha: vec![0.25; s],
        beta: vec![0.25; s * s],
        scatter: vec![1.0; s],
        rms_weight: vec![1.0; h],
        eps: cfg.rms_norm_eps,
    };

    let mut layers = Vec::with_capacity(cfg.num_hidden_layers);
    for l in 0..cfg.num_hidden_layers {
        let mixer = match cfg.layer_mixer(l) {
            LayerMixerKind::GatedDeltaNet => {
                let qd = cfg.linear_num_key_heads * cfg.linear_key_head_dim;
                let vd = cfg.linear_num_value_heads * cfg.linear_value_head_dim;
                let ch = qd * 2 + vd;
                MixerWeights::GatedDeltaNet(DeltaNetLayerWeights {
                    hidden_size: h,
                    num_key_heads: cfg.linear_num_key_heads,
                    num_value_heads: cfg.linear_num_value_heads,
                    key_head_dim: cfg.linear_key_head_dim,
                    value_head_dim: cfg.linear_value_head_dim,
                    conv_kernel_dim: cfg.linear_conv_kernel_dim,
                    w_q: vec![0.01; qd * h],
                    w_k: vec![0.01; qd * h],
                    w_v: vec![0.01; vd * h],
                    w_gate: vec![0.01; vd * h],
                    w_beta: vec![0.01; cfg.linear_num_value_heads * h],
                    w_decay: vec![0.01; cfg.linear_num_value_heads * h],
                    conv_weight: vec![0.1; ch * cfg.linear_conv_kernel_dim],
                    norm_weight: vec![1.0; vd],
                    w_o: vec![0.01; h * vd],
                })
            }
            LayerMixerKind::Qsa => {
                let qd = cfg.num_attention_heads * cfg.head_dim;
                let kvd = cfg.num_key_value_heads * cfg.head_dim;
                MixerWeights::Qsa(QsaLayerWeights {
                    hidden_size: h,
                    num_heads: cfg.num_attention_heads,
                    num_kv_heads: cfg.num_key_value_heads,
                    head_dim: cfg.head_dim,
                    partial_rotary_factor: cfg.partial_rotary_factor,
                    rope_theta: cfg.rope_theta,
                    w_q: vec![0.01; qd * h],
                    w_k: vec![0.01; kvd * h],
                    w_v: vec![0.01; kvd * h],
                    w_o: vec![0.01; h * qd],
                    indexer: QsaIndexerWeights {
                        n_heads: cfg.indexer_n_heads,
                        kv_heads: cfg.indexer_kv_heads,
                        head_dim: cfg.indexer_head_dim,
                        budget: cfg.indexer_budget,
                        compress_ratio: cfg.indexer_compress_ratio,
                        w_q: vec![0.01; cfg.indexer_n_heads * cfg.indexer_head_dim * h],
                        w_k: vec![0.01; cfg.indexer_kv_heads * cfg.indexer_head_dim * h],
                    },
                })
            }
        };
        layers.push(LayerWeights {
            attn_hc: make_hc(),
            mixer,
            mlp_hc: make_hc(),
            router: RouterWeights {
                num_experts: cfg.num_experts,
                hidden_size: h,
                w_gate: vec![0.01; cfg.num_experts * h],
            },
            shared_expert: SharedExpertWeights {
                hidden_size: h,
                intermediate_size: cfg.shared_expert_intermediate_size,
                w_gate: vec![0.01; cfg.shared_expert_intermediate_size * h],
                w_up: vec![0.01; cfg.shared_expert_intermediate_size * h],
                w_down: vec![0.01; h * cfg.shared_expert_intermediate_size],
            },
        });
    }

    let core = Qwen4DenseCore {
        embed_tokens: vec![0.05; cfg.vocab_size * h],
        layers,
        output_norm: vec![1.0; h],
        lm_head: vec![0.01; cfg.vocab_size * h],
    };
    let model = Qwen4MoeModel::new(cfg, core, store, None, target).unwrap();
    (model, dir)
}

#[test]
fn qwen4_cancel_token_barge_in_under_20ms() {
    let (mut model, dir) = make_minimal_tiny_model("cancel", ComputeTarget::CpuNeon);

    let cancel = Qwen4CancelToken::new();
    assert!(!cancel.is_cancelled());
    cancel.cancel();
    assert!(cancel.is_cancelled());

    let t0 = Instant::now();
    let (_logits, metrics) = model.forward_token(1, 0, Some(&cancel)).unwrap();
    let elapsed = t0.elapsed();

    assert!(
        metrics.cancelled,
        "forward_token must report metrics.cancelled == true on barge-in"
    );
    assert!(
        elapsed < Duration::from_millis(20),
        "barge-in cancel took {:?} >= 20ms",
        elapsed
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn adaptive_dispatch_routes_all_quant_and_mixer_variants() {
    let prod = Qwen4Config::qwen4_35b_a3b();
    assert_eq!(prod.num_hidden_layers, 40);

    let mut gdn_count = 0usize;
    let mut qsa_count = 0usize;
    for l in 0..prod.num_hidden_layers {
        match prod.layer_mixer(l) {
            LayerMixerKind::GatedDeltaNet => {
                assert_ne!(l % 4, 3);
                gdn_count += 1;
            }
            LayerMixerKind::Qsa => {
                assert_eq!(l % 4, 3);
                qsa_count += 1;
            }
        }
    }
    assert_eq!(
        gdn_count, 30,
        "expected 30 GatedDeltaNet layers in 40-layer Qwen4"
    );
    assert_eq!(qsa_count, 10, "expected 10 QSA layers in 40-layer Qwen4");

    // Verify all ExpertQuant variants round-trip via u8 and report exact super-block sizes
    let expected = [
        (ExpertQuant::Iq2S, 1u8, 82usize),
        (ExpertQuant::Iq2Xs, 2u8, 74usize),
        (ExpertQuant::Q2K, 3u8, 84usize),
        (ExpertQuant::Q4K, 4u8, 144usize),
        (ExpertQuant::Q8_0, 5u8, 272usize),
    ];
    for (q, id, bytes) in expected {
        assert_eq!(q as u8, id);
        assert_eq!(ExpertQuant::from_u8(id), Some(q));
        assert_eq!(q.bytes_per_256(), bytes);
    }
    assert_eq!(ExpertQuant::from_u8(0), None);
    assert_eq!(ExpertQuant::from_u8(255), None);

    // Verify matvec dispatch routes IQ2_S, IQ2_XS, and Q2_K to live non-zero kernels
    let rows = 32;
    let cols = 256;
    let x: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.03).sin()).collect();
    let xq = quantize_row_q8_k(&x);
    assert_eq!(xq.len(), 1);

    let cases: &[(ExpertQuant, Vec<u8>)] = &[
        (ExpertQuant::Iq2S, build_iq2_s_weights(rows, cols, 11)),
        (ExpertQuant::Iq2Xs, build_iq2_xs_weights(rows, cols, 22)),
        (ExpertQuant::Q2K, build_q2_k_weights(rows, cols, 33)),
    ];
    for (quant, w) in cases {
        let mut y = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(*quant, w, rows, cols, &xq, &x, &mut y);
        let norm: f32 = y.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(
            y.iter().all(|v| v.is_finite()) && norm > 1e-4,
            "dispatch for {quant:?} produced zero or non-finite output (norm={norm})"
        );
    }

    // Verify ComputeTarget dispatch enum routing
    let (model_cpu, dir_cpu) = make_minimal_tiny_model("dispatch_cpu", ComputeTarget::CpuNeon);
    assert_eq!(model_cpu.compute_target(), ComputeTarget::CpuNeon);
    let _ = std::fs::remove_dir_all(&dir_cpu);

    let (model_gpu, dir_gpu) = make_minimal_tiny_model("dispatch_gpu", ComputeTarget::VulkanWgpu);
    assert_eq!(model_gpu.compute_target(), ComputeTarget::VulkanWgpu);
    let _ = std::fs::remove_dir_all(&dir_gpu);
}
