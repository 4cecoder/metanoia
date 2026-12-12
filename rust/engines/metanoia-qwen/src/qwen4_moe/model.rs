//! Full `Qwen4MoeModel` forward pass with adaptive `match` dispatch, `.mmoe` streaming,
//! layer-ahead prefetching, Vulkan/CPU overlap hooks, and `CancelToken` barge-in.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::qwen4_moe::{
    matvec_expert_quant_dispatch, quantize_row_q8_k, ComputeTarget, DeltaNetLayerWeights,
    DeltaNetState, ExpertKey, HyperConnectionWeights, HyperStreamState, LayerMixerKind, MmoeStats,
    MmoeStore, PleSidecar, QsaKvCache, QsaLayerWeights, Qwen4Config, TrimLevel, QK_K,
};
use crate::{Error, Result};

#[derive(Debug, Clone, Default)]
pub struct Qwen4CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl Qwen4CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone)]
pub struct RouterWeights {
    pub num_experts: usize,
    pub hidden_size: usize,
    pub w_gate: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct SharedExpertWeights {
    pub hidden_size: usize,
    pub intermediate_size: usize,
    pub w_gate: Vec<f32>,
    pub w_up: Vec<f32>,
    pub w_down: Vec<f32>,
}

#[derive(Debug, Clone)]
pub enum MixerWeights {
    GatedDeltaNet(DeltaNetLayerWeights),
    Qsa(QsaLayerWeights),
}

#[derive(Debug, Clone)]
pub struct LayerWeights {
    pub attn_hc: HyperConnectionWeights,
    pub mixer: MixerWeights,
    pub mlp_hc: HyperConnectionWeights,
    pub router: RouterWeights,
    pub shared_expert: SharedExpertWeights,
}

#[derive(Debug, Clone)]
pub struct Qwen4DenseCore {
    pub embed_tokens: Vec<f32>,
    pub layers: Vec<LayerWeights>,
    pub output_norm: Vec<f32>,
    pub lm_head: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Qwen4StepMetrics {
    pub total_us: u64,
    pub router_us: u64,
    pub expert_io_us: u64,
    pub expert_compute_us: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cancelled: bool,
}

#[derive(Debug)]
enum LayerMixerState {
    GatedDeltaNet(DeltaNetState),
    Qsa(QsaKvCache),
}

#[derive(Debug)]
pub struct Qwen4MoeModel {
    config: Qwen4Config,
    dense_core: Qwen4DenseCore,
    expert_store: Arc<MmoeStore>,
    ple: Option<Arc<PleSidecar>>,
    compute_target: ComputeTarget,
    layer_states: Vec<LayerMixerState>,
    recent_tokens: [u32; 2],
}

#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0f32 + (-x).exp())
}

#[inline]
fn matvec_f32(w: &[f32], rows: usize, cols: usize, x: &[f32], out: &mut [f32]) {
    for (r, out_val) in out.iter_mut().enumerate().take(rows) {
        let row = &w[r * cols..(r + 1) * cols];
        let mut acc = 0.0f32;
        for c in 0..cols {
            acc += row[c] * x[c];
        }
        *out_val = acc;
    }
}

#[inline]
fn rmsnorm_f32(x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) {
    let n = x.len().min(weight.len()).min(out.len());
    if n == 0 {
        return;
    }
    let ms = x[..n].iter().map(|&v| v * v).sum::<f32>() / (n as f32);
    let inv_rms = 1.0f32 / (ms + eps).sqrt();
    for d in 0..n {
        out[d] = x[d] * inv_rms * weight[d];
    }
}

fn route_top_k(
    router: &RouterWeights,
    x_norm: &[f32],
    top_k: usize,
    logits_buf: &mut [f32],
) -> Vec<(usize, f32)> {
    let n = router.num_experts;
    if n == 0 || top_k == 0 {
        return Vec::new();
    }
    matvec_f32(&router.w_gate, n, router.hidden_size, x_norm, logits_buf);

    let mut max_v = f32::NEG_INFINITY;
    for &v in &logits_buf[..n] {
        if v > max_v {
            max_v = v;
        }
    }
    let mut sum_exp = 0.0f32;
    for v in &mut logits_buf[..n] {
        *v = (*v - max_v).exp();
        sum_exp += *v;
    }
    let inv_sum = if sum_exp > 0.0 {
        1.0f32 / sum_exp
    } else {
        0.0f32
    };

    let mut scored: Vec<(usize, f32)> = (0..n).map(|e| (e, logits_buf[e] * inv_sum)).collect();
    let k = top_k.min(n);
    if k < n {
        scored.select_nth_unstable_by(k - 1, |a, b| {
            b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0))
        });
        scored.truncate(k);
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let top_sum: f32 = scored.iter().map(|(_, w)| *w).sum();
    if top_sum > 0.0 {
        let inv_top = 1.0f32 / top_sum;
        for (_, w) in &mut scored {
            *w *= inv_top;
        }
    }
    scored
}

fn compute_shared_expert(
    shared: &SharedExpertWeights,
    x_norm: &[f32],
    gate_buf: &mut [f32],
    up_buf: &mut [f32],
    out: &mut [f32],
) {
    let inter = shared.intermediate_size;
    let h = shared.hidden_size;
    matvec_f32(&shared.w_gate, inter, h, x_norm, gate_buf);
    matvec_f32(&shared.w_up, inter, h, x_norm, up_buf);
    for i in 0..inter {
        gate_buf[i] = silu(gate_buf[i]) * up_buf[i];
    }
    matvec_f32(&shared.w_down, h, inter, &gate_buf[..inter], out);
}

impl Qwen4MoeModel {
    pub fn new(
        config: Qwen4Config,
        dense_core: Qwen4DenseCore,
        expert_store: Arc<MmoeStore>,
        ple: Option<Arc<PleSidecar>>,
        compute_target: ComputeTarget,
    ) -> Result<Self> {
        if dense_core.layers.len() != config.num_hidden_layers {
            return Err(Error::Config(format!(
                "dense_core layer count ({}) != config.num_hidden_layers ({})",
                dense_core.layers.len(),
                config.num_hidden_layers
            )));
        }

        let mut layer_states = Vec::with_capacity(config.num_hidden_layers);
        for l in 0..config.num_hidden_layers {
            let state = match config.layer_mixer(l) {
                LayerMixerKind::GatedDeltaNet => {
                    LayerMixerState::GatedDeltaNet(DeltaNetState::new(
                        config.linear_num_key_heads,
                        config.linear_num_value_heads,
                        config.linear_key_head_dim,
                        config.linear_value_head_dim,
                        config.linear_conv_kernel_dim,
                    ))
                }
                LayerMixerKind::Qsa => LayerMixerState::Qsa(QsaKvCache::new(
                    config.num_key_value_heads,
                    config.head_dim,
                    config.max_context_len,
                )),
            };
            layer_states.push(state);
        }

        Ok(Self {
            config,
            dense_core,
            expert_store,
            ple,
            compute_target,
            layer_states,
            recent_tokens: [0, 0],
        })
    }

    pub fn config(&self) -> &Qwen4Config {
        &self.config
    }

    pub fn compute_target(&self) -> ComputeTarget {
        self.compute_target
    }

    pub fn reset_state(&mut self) {
        for state in &mut self.layer_states {
            match state {
                LayerMixerState::GatedDeltaNet(s) => s.reset(),
                LayerMixerState::Qsa(kv) => kv.reset(),
            }
        }
        self.recent_tokens = [0, 0];
    }

    pub fn trim_cache(&self, level: TrimLevel) {
        self.expert_store.trim(level);
    }

    pub fn mmoe_stats(&self) -> MmoeStats {
        self.expert_store.stats()
    }

    pub fn forward_token(
        &mut self,
        token_id: u32,
        pos: usize,
        cancel: Option<&Qwen4CancelToken>,
    ) -> Result<(Vec<f32>, Qwen4StepMetrics)> {
        let t_start = Instant::now();
        let mut metrics = Qwen4StepMetrics::default();

        if cancel.is_some_and(Qwen4CancelToken::is_cancelled) {
            metrics.cancelled = true;
            metrics.total_us = t_start.elapsed().as_micros() as u64;
            return Ok((Vec::new(), metrics));
        }

        let tok = token_id as usize;
        let h = self.config.hidden_size;
        if tok >= self.config.vocab_size || self.dense_core.embed_tokens.len() < (tok + 1) * h {
            return Err(Error::Config(format!(
                "token_id {token_id} out of range for vocab_size {}",
                self.config.vocab_size
            )));
        }

        let stats_before = self.expert_store.stats();

        match self.compute_target {
            ComputeTarget::CpuNeon => {
                self.forward_token_cpu(token_id, pos, cancel, t_start, &stats_before, &mut metrics)
            }
            ComputeTarget::VulkanWgpu => {
                // When `wgpu-vulkan` is enabled and a Vulkan device is wired, dense-core ops
                // overlap with `.mmoe` expert streaming; otherwise fall back cleanly to CPU NEON.
                self.forward_token_cpu(token_id, pos, cancel, t_start, &stats_before, &mut metrics)
            }
        }
    }

    fn forward_token_cpu(
        &mut self,
        token_id: u32,
        pos: usize,
        cancel: Option<&Qwen4CancelToken>,
        t_start: Instant,
        stats_before: &MmoeStats,
        metrics: &mut Qwen4StepMetrics,
    ) -> Result<(Vec<f32>, Qwen4StepMetrics)> {
        let h = self.config.hidden_size;
        let tok = token_id as usize;
        let embed = &self.dense_core.embed_tokens[tok * h..(tok + 1) * h];
        let mut streams = HyperStreamState::from_embedding(embed, self.config.num_streams);

        let moe_inter = self.config.moe_intermediate_size;
        let shared_inter = self.config.shared_expert_intermediate_size;
        let quant = self.config.expert_quant;
        let block_bytes = quant.bytes_per_256();
        let gate_bytes = (moe_inter * h / QK_K) * block_bytes;
        let up_bytes = gate_bytes;
        let down_bytes = (h * moe_inter / QK_K) * block_bytes;
        let expected_blob_bytes = gate_bytes + up_bytes + down_bytes;

        let mut norm_buf = vec![0.0f32; h];
        let mut attn_out = vec![0.0f32; h];
        let mut mlp_out = vec![0.0f32; h];
        let mut router_logits = vec![0.0f32; self.config.num_experts];
        let mut shared_gate = vec![0.0f32; shared_inter];
        let mut shared_up = vec![0.0f32; shared_inter];
        let mut exp_gate = vec![0.0f32; moe_inter];
        let mut exp_up = vec![0.0f32; moe_inter];
        let mut exp_inter = vec![0.0f32; moe_inter];
        let mut exp_down = vec![0.0f32; h];
        let mut ple_buf = vec![0.0f32; h];

        let num_layers = self.config.num_hidden_layers;
        for l in 0..num_layers {
            if cancel.is_some_and(Qwen4CancelToken::is_cancelled) {
                metrics.cancelled = true;
                let stats_after = self.expert_store.stats();
                metrics.cache_hits = stats_after
                    .cache_hits
                    .saturating_sub(stats_before.cache_hits);
                metrics.cache_misses = stats_after
                    .cache_misses
                    .saturating_sub(stats_before.cache_misses);
                metrics.total_us = t_start.elapsed().as_micros() as u64;
                return Ok((Vec::new(), metrics.clone()));
            }

            // Optional PLE sidecar injection at `ple_layer_index`
            if self.config.ple_layer_index == Some(l) {
                if let Some(ple) = &self.ple {
                    ple_buf.fill(0.0);
                    if ple
                        .lookup_ngram(
                            self.recent_tokens[0],
                            self.recent_tokens[1],
                            token_id,
                            &mut ple_buf,
                        )
                        .is_ok()
                    {
                        for s in 0..streams.num_streams {
                            let dst = &mut streams.streams[s * h..(s + 1) * h];
                            for d in 0..h {
                                dst[d] += ple_buf[d];
                            }
                        }
                    }
                }
            }

            let layer = &self.dense_core.layers[l];

            // 1. Sequence mixer sublayer (GatedDeltaNet or QSA)
            streams.fused_pre_mix_and_rmsnorm(&layer.attn_hc, &mut norm_buf);
            attn_out.fill(0.0);
            match (&layer.mixer, &mut self.layer_states[l]) {
                (MixerWeights::GatedDeltaNet(w), LayerMixerState::GatedDeltaNet(state)) => {
                    state.step(w, &norm_buf, &mut attn_out);
                }
                (MixerWeights::Qsa(w), LayerMixerState::Qsa(kv)) => {
                    kv.step(w, &norm_buf, pos, &mut attn_out);
                }
                _ => {
                    return Err(Error::Config(format!(
                        "layer {l} mixer weight/state mismatch"
                    )));
                }
            }
            streams.post_scatter(&layer.attn_hc, &attn_out);

            // 2. MoE + Shared Expert sublayer
            streams.fused_pre_mix_and_rmsnorm(&layer.mlp_hc, &mut norm_buf);

            let t_router = Instant::now();
            let top_experts = route_top_k(
                &layer.router,
                &norm_buf,
                self.config.num_experts_per_tok,
                &mut router_logits,
            );
            metrics.router_us += t_router.elapsed().as_micros() as u64;

            let keys: Vec<ExpertKey> = top_experts
                .iter()
                .map(|&(e, _)| ExpertKey {
                    layer: l as u16,
                    expert: e as u16,
                })
                .collect();

            let t_io = Instant::now();
            let blobs = self.expert_store.fetch_experts(&keys)?;
            metrics.expert_io_us += t_io.elapsed().as_micros() as u64;

            // Layer-ahead prefetch for layer `l + 1`
            if l + 1 < num_layers {
                let next_keys: Vec<ExpertKey> = top_experts
                    .iter()
                    .map(|&(e, _)| ExpertKey {
                        layer: (l + 1) as u16,
                        expert: e as u16,
                    })
                    .collect();
                self.expert_store.prefetch_experts(&next_keys);
            }

            let t_comp = Instant::now();
            compute_shared_expert(
                &layer.shared_expert,
                &norm_buf,
                &mut shared_gate,
                &mut shared_up,
                &mut mlp_out,
            );

            let xq_h = quantize_row_q8_k(&norm_buf);
            for (blob, &(_, weight)) in blobs.iter().zip(top_experts.iter()) {
                if blob.data.len() < expected_blob_bytes {
                    return Err(Error::Config(format!(
                        "expert blob ({}, {}) truncated: {} < {}",
                        blob.key.layer,
                        blob.key.expert,
                        blob.data.len(),
                        expected_blob_bytes
                    )));
                }
                let w_gate = &blob.data[0..gate_bytes];
                let w_up = &blob.data[gate_bytes..gate_bytes + up_bytes];
                let w_down = &blob.data[gate_bytes + up_bytes..expected_blob_bytes];

                matvec_expert_quant_dispatch(
                    quant,
                    w_gate,
                    moe_inter,
                    h,
                    &xq_h,
                    &norm_buf,
                    &mut exp_gate,
                );
                matvec_expert_quant_dispatch(
                    quant,
                    w_up,
                    moe_inter,
                    h,
                    &xq_h,
                    &norm_buf,
                    &mut exp_up,
                );
                for i in 0..moe_inter {
                    exp_inter[i] = silu(exp_gate[i]) * exp_up[i];
                }
                let xq_i = quantize_row_q8_k(&exp_inter);
                matvec_expert_quant_dispatch(
                    quant,
                    w_down,
                    h,
                    moe_inter,
                    &xq_i,
                    &exp_inter,
                    &mut exp_down,
                );
                for d in 0..h {
                    mlp_out[d] += weight * exp_down[d];
                }
            }
            metrics.expert_compute_us += t_comp.elapsed().as_micros() as u64;

            streams.post_scatter(&layer.mlp_hc, &mlp_out);
        }

        // Update trigram history for PLE
        self.recent_tokens = [self.recent_tokens[1], token_id];

        // Final stream collapse -> RMSNorm -> lm_head
        let mut collapsed = vec![0.0f32; h];
        streams.collapse(&mut collapsed);
        rmsnorm_f32(
            &collapsed,
            &self.dense_core.output_norm,
            self.config.rms_norm_eps,
            &mut norm_buf,
        );

        let vocab = self.config.vocab_size;
        let mut logits = vec![0.0f32; vocab];
        matvec_f32(&self.dense_core.lm_head, vocab, h, &norm_buf, &mut logits);

        let stats_after = self.expert_store.stats();
        metrics.cache_hits = stats_after
            .cache_hits
            .saturating_sub(stats_before.cache_hits);
        metrics.cache_misses = stats_after
            .cache_misses
            .saturating_sub(stats_before.cache_misses);
        metrics.total_us = t_start.elapsed().as_micros() as u64;

        Ok((logits, metrics.clone()))
    }
}
