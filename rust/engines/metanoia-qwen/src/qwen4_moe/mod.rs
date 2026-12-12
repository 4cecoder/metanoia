//! Additive Qwen4-35B-A3B (`qwen4_moe` / `qwen4exp`) mobile MoE forward-pass & streaming engine.
//!
//! Designed for `<= 3.5 GB` resident RAM on Pixel 9 Pro XL (Tensor G4, UFS 3.1, Mali-G715):
//! - Clean `match` adaptive dispatch across model/quant/mixer/compute targets.
//! - Additive-only: never overrides or mutates existing dense Qwen3 or Qwen3-TTS paths.
//! - Expert-major 4 KB-aligned `.mmoe` streaming (`pread` + `POSIX_FADV_DONTNEED`, never `mmap`ing
//!   expert shards) into a bounded fixed-slot LRU slab with Android `onTrimMemory` shrink.

pub mod deltanet;
pub mod hyper_conn;
pub mod mmoe_store;
pub mod model;
pub mod ple;
pub mod qsa;
pub mod quant_iq2;

pub use deltanet::{DeltaNetLayerWeights, DeltaNetState};
pub use hyper_conn::{HyperConnectionWeights, HyperStreamState};
pub use mmoe_store::{
    ExpertBlob, ExpertKey, ExpertLruCache, MmoeHeader, MmoeIndexEntry, MmoeStats, MmoeStore,
    TrimLevel, MMOE_ALIGNMENT, MMOE_MAGIC,
};
pub use model::{
    LayerWeights, Qwen4CancelToken, Qwen4DenseCore, Qwen4MoeModel, Qwen4StepMetrics, RouterWeights,
    SharedExpertWeights,
};
pub use ple::{PleSidecar, PleStats};
pub use qsa::{QsaIndexerWeights, QsaKvCache, QsaLayerWeights};
pub use quant_iq2::{
    dequantize_iq2_s_block, dequantize_iq2_xs_block, dequantize_q2_k_block,
    matvec_expert_quant_dispatch, quantize_row_q8_k, BlockIq2S, BlockIq2Xs, BlockQ2K, BlockQ8K,
    IQ2_S_BLOCK_BYTES, IQ2_XS_BLOCK_BYTES, Q2_K_BLOCK_BYTES, QK_K,
};

/// Adaptive dispatch enum for MoE expert quantization formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExpertQuant {
    Iq2S = 1,
    Iq2Xs = 2,
    Q2K = 3,
    Q4K = 4,
    Q8_0 = 5,
}

impl ExpertQuant {
    /// Bytes per 256-weight super-block (or 8x32 blocks for Q8_0).
    pub const fn bytes_per_256(self) -> usize {
        match self {
            Self::Iq2S => IQ2_S_BLOCK_BYTES,
            Self::Iq2Xs => IQ2_XS_BLOCK_BYTES,
            Self::Q2K => Q2_K_BLOCK_BYTES,
            Self::Q4K => 144,
            Self::Q8_0 => 272,
        }
    }

    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Iq2S),
            2 => Some(Self::Iq2Xs),
            3 => Some(Self::Q2K),
            4 => Some(Self::Q4K),
            5 => Some(Self::Q8_0),
            _ => None,
        }
    }
}

/// Adaptive dispatch enum for Qwen4-35B-A3B hybrid sequence mixers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerMixerKind {
    /// Gated DeltaNet linear recurrent attention (layers `l % 4 != 3`, 30 of 40 layers).
    GatedDeltaNet,
    /// Qwen Sparse Attention with 8:1 GQA + 0.25 partial RoPE + block indexer (layers `l % 4 == 3`).
    Qsa,
}

/// Adaptive dispatch enum for compute execution target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeTarget {
    /// ARM64 NEON `SDOT`/`I8MM` (or portable scalar fallback on non-ARM64).
    CpuNeon,
    /// Mali-G715 / Apple Metal via `wgpu-vulkan` for pinned dense core overlap.
    VulkanWgpu,
}

/// Verified `Qwen4-35B-A3B` (`qwen4_moe` / `qwen4exp`) hyperparameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Qwen4Config {
    pub num_hidden_layers: usize,
    pub hidden_size: usize,
    pub vocab_size: usize,
    pub num_streams: usize,
    // Routed MoE
    pub num_experts: usize,
    pub num_experts_per_tok: usize,
    pub moe_intermediate_size: usize,
    pub shared_expert_intermediate_size: usize,
    pub expert_quant: ExpertQuant,
    // Gated DeltaNet (30 layers)
    pub linear_num_key_heads: usize,
    pub linear_num_value_heads: usize,
    pub linear_key_head_dim: usize,
    pub linear_value_head_dim: usize,
    pub linear_conv_kernel_dim: usize,
    // Qwen Sparse Attention (10 layers)
    pub num_attention_heads: usize,
    pub num_key_value_heads: usize,
    pub head_dim: usize,
    pub partial_rotary_factor: f32,
    pub rope_theta: f32,
    pub indexer_n_heads: usize,
    pub indexer_kv_heads: usize,
    pub indexer_head_dim: usize,
    pub indexer_budget: usize,
    pub indexer_compress_ratio: usize,
    // Runtime budgets
    pub rms_norm_eps: f32,
    pub max_context_len: usize,
    pub ple_layer_index: Option<usize>,
}

impl Qwen4Config {
    /// Exact verified `Qwen4-35B-A3B` production configuration.
    pub fn qwen4_35b_a3b() -> Self {
        Self {
            num_hidden_layers: 40,
            hidden_size: 2048,
            vocab_size: 248_320,
            num_streams: 4,
            num_experts: 256,
            num_experts_per_tok: 8,
            moe_intermediate_size: 512,
            shared_expert_intermediate_size: 512,
            expert_quant: ExpertQuant::Iq2S,
            linear_num_key_heads: 16,
            linear_num_value_heads: 32,
            linear_key_head_dim: 128,
            linear_value_head_dim: 128,
            linear_conv_kernel_dim: 4,
            num_attention_heads: 16,
            num_key_value_heads: 2,
            head_dim: 256,
            partial_rotary_factor: 0.25,
            rope_theta: 10_000_000.0,
            indexer_n_heads: 4,
            indexer_kv_heads: 1,
            indexer_head_dim: 128,
            indexer_budget: 2048,
            indexer_compress_ratio: 4,
            rms_norm_eps: 1e-6,
            max_context_len: 4096,
            ple_layer_index: Some(2),
        }
    }

    /// Tiny deterministic 4-layer config (3 GDN + 1 QSA) for fast Red/Green TDD parity tests.
    pub fn tiny_test() -> Self {
        Self {
            num_hidden_layers: 4,
            hidden_size: 256,
            vocab_size: 512,
            num_streams: 4,
            num_experts: 16,
            num_experts_per_tok: 4,
            moe_intermediate_size: 256,
            shared_expert_intermediate_size: 256,
            expert_quant: ExpertQuant::Iq2S,
            linear_num_key_heads: 4,
            linear_num_value_heads: 8,
            linear_key_head_dim: 32,
            linear_value_head_dim: 32,
            linear_conv_kernel_dim: 4,
            num_attention_heads: 4,
            num_key_value_heads: 2,
            head_dim: 64,
            partial_rotary_factor: 0.25,
            rope_theta: 10_000.0,
            indexer_n_heads: 2,
            indexer_kv_heads: 1,
            indexer_head_dim: 32,
            indexer_budget: 16,
            indexer_compress_ratio: 4,
            rms_norm_eps: 1e-6,
            max_context_len: 128,
            ple_layer_index: Some(2),
        }
    }

    /// Adaptive mixer dispatch for layer `layer_idx` (3:1 GDN:QSA rhythm).
    pub const fn layer_mixer(&self, layer_idx: usize) -> LayerMixerKind {
        if layer_idx % 4 == 3 {
            LayerMixerKind::Qsa
        } else {
            LayerMixerKind::GatedDeltaNet
        }
    }

    /// Exact byte size of one expert's raw `gate + up + down` weights.
    pub const fn expert_raw_bytes(&self) -> usize {
        let params = 3 * self.hidden_size * self.moe_intermediate_size;
        let blocks = params / QK_K;
        blocks * self.expert_quant.bytes_per_256()
    }

    /// 4 KB-aligned `.mmoe` slot size for one expert blob.
    pub const fn expert_aligned_bytes(&self) -> usize {
        let raw = self.expert_raw_bytes();
        raw.div_ceil(MMOE_ALIGNMENT) * MMOE_ALIGNMENT
    }
}
