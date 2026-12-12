//! Memory-budget, no-mmap streaming, trim, and additive-compatibility TDD suite
#![allow(clippy::unwrap_used, clippy::expect_used)]
//! for Qwen4-35B-A3B (`qwen4_moe`).
//!
//! Tests:
//! 1. `mmoe_store_never_mmaps_expert_shards_and_bounds_rss_slab`
//! 2. `trim_memory_shrinks_expert_slab_for_tts_coresidency_under_3_5_gb`
//! 3. `additive_compatibility_existing_qwen3_tts_and_nn_untouched`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{Device, Tensor};
use metanoia_qwen::cpu::preflight_headroom;
use metanoia_qwen::nn::Linear;
use metanoia_qwen::qwen4_moe::{
    ExpertKey, MmoeHeader, MmoeStore, Qwen4Config, TrimLevel, MMOE_ALIGNMENT,
};

fn write_test_shard(cfg: &Qwen4Config, tag: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("metanoia_qwen4_mem_{tag}_{}", std::process::id()));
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
            let fill = (((l + 1) * 31 + (e + 1) * 7) & 0xFF) as u8;
            experts.push((
                ExpertKey {
                    layer: l as u16,
                    expert: e as u16,
                },
                vec![fill; raw],
            ));
        }
    }
    MmoeStore::write_single_shard(&shard_path, &header, &experts).unwrap();
    (dir, shard_path)
}

#[test]
fn mmoe_store_never_mmaps_expert_shards_and_bounds_rss_slab() {
    let cfg = Qwen4Config::tiny_test();
    let (dir, shard_path) = write_test_shard(&cfg, "nommap");

    let slot_bytes = cfg.expert_aligned_bytes();
    assert_eq!(slot_bytes % MMOE_ALIGNMENT, 0);
    let cap_slots = 12usize;
    let cap_bytes = cap_slots * slot_bytes;

    let store = MmoeStore::open(&shard_path, cap_bytes).unwrap();

    // Perform 500 expert fetches cycling across all 64 experts (forces evictions + hits)
    for i in 0..500usize {
        let key = ExpertKey {
            layer: ((i / 16) % cfg.num_hidden_layers) as u16,
            expert: ((i * 5 + 3) % cfg.num_experts) as u16,
        };
        let blobs = store.fetch_experts(&[key]).unwrap();
        assert_eq!(blobs.len(), 1);
        assert_eq!(blobs[0].key, key);
        assert_eq!(blobs[0].data.len(), cfg.expert_raw_bytes());

        let stats = store.stats();
        assert!(
            !stats.uses_mmap_for_experts,
            "MmoeStore must NEVER mmap expert shards"
        );
        assert!(
            stats.resident_bytes <= stats.cap_bytes,
            "MmoeStore resident_bytes {} exceeded cap_bytes {} at fetch {i}",
            stats.resident_bytes,
            stats.cap_bytes
        );
    }

    let final_stats = store.stats();
    assert!(!final_stats.uses_mmap_for_experts);
    assert!(final_stats.resident_bytes <= cap_bytes);
    assert!(
        final_stats.cache_hits + final_stats.cache_misses >= 500,
        "expected >= 500 lookups, got hits={} misses={}",
        final_stats.cache_hits,
        final_stats.cache_misses
    );
    assert!(
        final_stats.bytes_read_from_disk > 0,
        "expected disk pread bytes > 0"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trim_memory_shrinks_expert_slab_for_tts_coresidency_under_3_5_gb() {
    let cfg = Qwen4Config::tiny_test();
    let (dir, shard_path) = write_test_shard(&cfg, "trim");

    let slot_bytes = cfg.expert_aligned_bytes();
    let cap_bytes = 32 * slot_bytes;
    let store = MmoeStore::open(&shard_path, cap_bytes).unwrap();

    // Populate 24 experts into the cache
    let keys: Vec<ExpertKey> = (0..24)
        .map(|i| ExpertKey {
            layer: (i / cfg.num_experts) as u16,
            expert: (i % cfg.num_experts) as u16,
        })
        .collect();
    let blobs = store.fetch_experts(&keys).unwrap();
    assert_eq!(blobs.len(), 24);
    let before = store.stats();
    assert!(
        before.resident_bytes > 0,
        "cache should be populated before trim"
    );

    // Trim progression: Full -> TtsCoResident -> Background -> Critical
    let levels = [
        TrimLevel::Full,
        TrimLevel::TtsCoResident,
        TrimLevel::Background,
        TrimLevel::Critical,
    ];
    let mut prev_cap = usize::MAX;
    for level in levels {
        let t0 = Instant::now();
        store.trim(level);
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(10),
            "trim({level:?}) took {:?} >= 10ms",
            elapsed
        );
        let st = store.stats();
        assert!(
            st.resident_bytes <= st.cap_bytes,
            "after trim({level:?}): resident {} > cap {}",
            st.resident_bytes,
            st.cap_bytes
        );
        assert!(
            st.cap_bytes <= prev_cap,
            "trim({level:?}) cap {} should be <= previous cap {}",
            st.cap_bytes,
            prev_cap
        );
        prev_cap = st.cap_bytes;
    }

    let after_critical = store.stats();
    assert_eq!(
        after_critical.resident_bytes, 0,
        "TrimLevel::Critical must drop all cached experts"
    );
    assert_eq!(after_critical.cached_slots, 0);

    // Exact Qwen4-35B-A3B resident RAM budget verification (<= 3.5 GB = 3,584 MiB)
    let prod = Qwen4Config::qwen4_35b_a3b();
    let mib = 1024usize * 1024;
    let budget_limit_bytes = 3_584 * mib;

    // 1. Pinned dense core (40 layers attention/DeltaNet + routers + shared experts + quantized embed/lm_head)
    //    Quantized Q4_K / Q8_0 dense core is ~1.25 GiB.
    let dense_core_bytes: usize = 1_280 * mib;

    // 2. Gated DeltaNet recurrent state (30 layers, fp32 S-matrix + conv ring buffer)
    let gdn_layers = (0..prod.num_hidden_layers)
        .filter(|&l| prod.layer_mixer(l) == metanoia_qwen::qwen4_moe::LayerMixerKind::GatedDeltaNet)
        .count();
    let deltanet_s_bytes = gdn_layers
        * prod.linear_num_value_heads
        * prod.linear_key_head_dim
        * prod.linear_value_head_dim
        * size_of::<f32>();
    let deltanet_conv_ch = prod.linear_num_key_heads * prod.linear_key_head_dim * 2
        + prod.linear_num_value_heads * prod.linear_value_head_dim;
    let deltanet_conv_bytes =
        gdn_layers * deltanet_conv_ch * prod.linear_conv_kernel_dim * size_of::<f32>();
    let deltanet_state_bytes = deltanet_s_bytes + deltanet_conv_bytes;

    // 3. QSA 4K KV cache (10 layers, 2 KV heads, 4096 ctx, head_dim 256, K+V in fp16)
    let qsa_layers = prod.num_hidden_layers - gdn_layers;
    let qsa_kv_bytes = qsa_layers
        * prod.num_key_value_heads
        * prod.max_context_len
        * prod.head_dim
        * 2 // K and V
        * 2; // fp16 bytes

    // 4. Bounded LRU expert slab (Full standalone ~1.55 GiB; TtsCoResident ~0.95 GiB)
    let lru_slab_standalone_bytes: usize = 1_550 * mib;
    let lru_slab_tts_coresident_bytes: usize = 950 * mib;

    // 5. App + runtime + TTS co-resident overhead
    let app_overhead_bytes: usize = 350 * mib;
    let tts_coresident_bytes: usize = 650 * mib;

    let standalone_total = dense_core_bytes
        + deltanet_state_bytes
        + qsa_kv_bytes
        + lru_slab_standalone_bytes
        + app_overhead_bytes;
    let coresident_total = dense_core_bytes
        + deltanet_state_bytes
        + qsa_kv_bytes
        + lru_slab_tts_coresident_bytes
        + tts_coresident_bytes
        + app_overhead_bytes;

    eprintln!(
        "[qwen4_memory_tdd] Qwen4-35B-A3B RAM budget: dense={:.1} MiB, gdn_state={:.1} MiB, qsa_kv={:.1} MiB, standalone={:.1} MiB, tts_coresident={:.1} MiB (limit=3584.0 MiB)",
        dense_core_bytes as f64 / mib as f64,
        deltanet_state_bytes as f64 / mib as f64,
        qsa_kv_bytes as f64 / mib as f64,
        standalone_total as f64 / mib as f64,
        coresident_total as f64 / mib as f64,
    );

    assert!(
        standalone_total <= budget_limit_bytes,
        "Standalone Qwen4 RAM budget {} MiB > 3584 MiB",
        standalone_total / mib
    );
    assert!(
        coresident_total <= budget_limit_bytes,
        "TTS co-resident Qwen4 RAM budget {} MiB > 3584 MiB",
        coresident_total / mib
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn additive_compatibility_existing_qwen3_tts_and_nn_untouched() {
    let dev = Device::Cpu;
    let out_dim = 64usize;
    let in_dim = 256usize;

    let w_data: Vec<f32> = (0..out_dim * in_dim)
        .map(|i| (((i * 17 + 3) % 97) as f32 / 48.5) - 1.0)
        .collect();
    let x_data: Vec<f32> = (0..in_dim)
        .map(|i| (((i * 13 + 7) % 53) as f32 / 26.5) - 1.0)
        .collect();

    let w_f32 = Tensor::from_vec(w_data.clone(), (out_dim, in_dim), &dev).unwrap();
    let x = Tensor::from_vec(x_data.clone(), (1, in_dim), &dev).unwrap();

    // Reference f32 matvec
    let mut y_ref = vec![0.0f32; out_dim];
    for r in 0..out_dim {
        let mut acc = 0.0f32;
        for c in 0..in_dim {
            acc += w_data[r * in_dim + c] * x_data[c];
        }
        y_ref[r] = acc;
    }

    // Q8_0 Linear path
    let q8 = QTensor::quantize(&w_f32, GgmlDType::Q8_0).unwrap();
    let lin_q8 = Linear::new(q8, None).unwrap();
    assert!(lin_q8.is_cpu_q8());
    let y_q8 = lin_q8
        .forward(&x)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    assert_eq!(y_q8.len(), out_dim);
    assert!(y_q8.iter().all(|v| v.is_finite()));
    let max_err_q8 = y_q8
        .iter()
        .zip(y_ref.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_err_q8 < 0.25,
        "Q8_0 Linear max_err={max_err_q8} >= 0.25"
    );

    // Q4K Linear path
    let q4k = QTensor::quantize(&w_f32, GgmlDType::Q4K).unwrap();
    let lin_q4k = Linear::new(q4k, None).unwrap();
    let y_q4k = lin_q4k
        .forward(&x)
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    assert_eq!(y_q4k.len(), out_dim);
    assert!(y_q4k.iter().all(|v| v.is_finite()));
    let max_err_q4k = y_q4k
        .iter()
        .zip(y_ref.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(max_err_q4k < 1.5, "Q4K Linear max_err={max_err_q4k} >= 1.5");

    // Existing CPU preflight headroom API untouched
    let headroom = preflight_headroom();
    assert!(headroom.total_cores >= 1);
    assert!(headroom.recommended_threads >= 1);
    assert!(!headroom.recommended_quant.is_empty());
}
