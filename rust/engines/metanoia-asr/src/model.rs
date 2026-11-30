//! Pure-Rust Whisper audio encoder and text decoder built on `candle-core`.
//!
//! Supports:
//! - Standard Whisper presets (`tiny`, `base`, `small`) plus `tiny_synthetic` for offline tests
//! - Safe GGUF model loading (`std::fs::File` + `BufReader`, zero `unsafe`) with quantized
//!   `QMatMul` linear projections
//! - Incremental decoder KV cache (self-attention + cached encoder cross-attention K/V)
//! - Cross-attention weight capture for DTW word-level timestamp alignment.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use candle_core::quantized::gguf_file::{Content, Value};
use candle_core::quantized::{GgmlDType, QMatMul};
use candle_core::{DType, Device, IndexOp, Module, Tensor, D};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Whisper model hyperparameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperConfig {
    pub n_mels: usize,
    pub n_audio_ctx: usize,
    pub n_audio_state: usize,
    pub n_audio_head: usize,
    pub n_audio_layer: usize,
    pub n_vocab: usize,
    pub n_text_ctx: usize,
    pub n_text_state: usize,
    pub n_text_head: usize,
    pub n_text_layer: usize,
}

impl WhisperConfig {
    /// OpenAI Whisper `tiny` (multilingual, 39M params).
    pub const fn tiny() -> Self {
        Self {
            n_mels: 80,
            n_audio_ctx: 1500,
            n_audio_state: 384,
            n_audio_head: 6,
            n_audio_layer: 4,
            n_vocab: 51_865,
            n_text_ctx: 448,
            n_text_state: 384,
            n_text_head: 6,
            n_text_layer: 4,
        }
    }

    /// OpenAI Whisper `base` (multilingual, 74M params).
    pub const fn base() -> Self {
        Self {
            n_mels: 80,
            n_audio_ctx: 1500,
            n_audio_state: 512,
            n_audio_head: 8,
            n_audio_layer: 6,
            n_vocab: 51_865,
            n_text_ctx: 448,
            n_text_state: 512,
            n_text_head: 8,
            n_text_layer: 6,
        }
    }

    /// OpenAI Whisper `small` (multilingual, 244M params).
    pub const fn small() -> Self {
        Self {
            n_mels: 80,
            n_audio_ctx: 1500,
            n_audio_state: 768,
            n_audio_head: 12,
            n_audio_layer: 12,
            n_vocab: 51_865,
            n_text_ctx: 448,
            n_text_state: 768,
            n_text_head: 12,
            n_text_layer: 12,
        }
    }

    /// Compact synthetic Whisper config for fast offline unit and integration tests.
    pub const fn tiny_synthetic() -> Self {
        Self {
            n_mels: 80,
            n_audio_ctx: 128,
            n_audio_state: 32,
            n_audio_head: 2,
            n_audio_layer: 2,
            n_vocab: 64,
            n_text_ctx: 64,
            n_text_state: 32,
            n_text_head: 2,
            n_text_layer: 2,
        }
    }

    /// Validates that dimensions are non-zero and divisible by head counts.
    pub fn validate(&self) -> Result<()> {
        if self.n_mels == 0
            || self.n_audio_ctx == 0
            || self.n_audio_state == 0
            || self.n_audio_head == 0
            || self.n_audio_layer == 0
            || self.n_vocab == 0
            || self.n_text_ctx == 0
            || self.n_text_state == 0
            || self.n_text_head == 0
            || self.n_text_layer == 0
        {
            return Err(Error::Config(
                "WhisperConfig dimensions must all be non-zero".into(),
            ));
        }
        if self.n_audio_state % self.n_audio_head != 0 {
            return Err(Error::Config(format!(
                "n_audio_state ({}) must be divisible by n_audio_head ({})",
                self.n_audio_state, self.n_audio_head
            )));
        }
        if self.n_text_state % self.n_text_head != 0 {
            return Err(Error::Config(format!(
                "n_text_state ({}) must be divisible by n_text_head ({})",
                self.n_text_state, self.n_text_head
            )));
        }
        if self.n_audio_state != self.n_text_state {
            return Err(Error::Config(format!(
                "n_audio_state ({}) must equal n_text_state ({})",
                self.n_audio_state, self.n_text_state
            )));
        }
        Ok(())
    }
}

/// Layer normalization over the last dimension.
#[derive(Debug, Clone)]
struct LayerNorm {
    weight: Tensor,
    bias: Tensor,
    eps: f64,
}

impl LayerNorm {
    fn new(weight: Tensor, bias: Tensor) -> Self {
        Self {
            weight,
            bias,
            eps: 1e-5,
        }
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mean = x.mean_keepdim(D::Minus1)?;
        let centered = x.broadcast_sub(&mean)?;
        let var = centered.sqr()?.mean_keepdim(D::Minus1)?;
        let denom = (var + self.eps)?.sqrt()?;
        let norm = centered.broadcast_div(&denom)?;
        let scaled = norm.broadcast_mul(&self.weight)?;
        Ok(scaled.broadcast_add(&self.bias)?)
    }
}

/// Linear projection supporting both dense f32 tensors and quantized `QMatMul`.
#[derive(Clone)]
enum LinearWeight {
    Dense(Tensor),
    Quantized(QMatMul),
}

impl std::fmt::Debug for LinearWeight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dense(t) => f.debug_tuple("Dense").field(&t.shape()).finish(),
            Self::Quantized(_) => f.write_str("Quantized(QMatMul)"),
        }
    }
}

#[derive(Debug, Clone)]
struct Linear {
    weight: LinearWeight,
    bias: Option<Tensor>,
    out_features: usize,
}

impl Linear {
    fn dense(weight: Tensor, bias: Option<Tensor>) -> Result<Self> {
        let (out_features, _) = weight.dims2()?;
        Ok(Self {
            weight: LinearWeight::Dense(weight),
            bias,
            out_features,
        })
    }

    fn quantized(qmm: QMatMul, out_features: usize, bias: Option<Tensor>) -> Self {
        Self {
            weight: LinearWeight::Quantized(qmm),
            bias,
            out_features,
        }
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let (b, s, in_d) = x.dims3()?;
        let flat = x.reshape((b * s, in_d))?;
        let out_2d = match &self.weight {
            LinearWeight::Dense(w) => flat.matmul(&w.t()?)?,
            LinearWeight::Quantized(qmm) => qmm.forward(&flat)?,
        };
        let mut out = out_2d.reshape((b, s, self.out_features))?;
        if let Some(bias) = &self.bias {
            out = out.broadcast_add(bias)?;
        }
        Ok(out)
    }
}

/// 1-D convolution with bias (`[batch, in_c, len] -> [batch, out_c, out_len]`).
#[derive(Debug, Clone)]
struct Conv1d {
    weight: Tensor,
    bias: Tensor,
    padding: usize,
    stride: usize,
}

impl Conv1d {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = x.conv1d(&self.weight, self.padding, self.stride, 1, 1)?;
        let out_c = self.bias.dim(0)?;
        let b = self.bias.reshape((1, out_c, 1))?;
        Ok(y.broadcast_add(&b)?)
    }
}

/// Numerically stable softmax over the last dimension.
fn softmax_last_dim(x: &Tensor) -> Result<Tensor> {
    let max_x = x.max_keepdim(D::Minus1)?;
    let exp_x = x.broadcast_sub(&max_x)?.exp()?;
    let sum_x = exp_x.sum_keepdim(D::Minus1)?;
    Ok(exp_x.broadcast_div(&sum_x)?)
}

/// Multi-head attention (self-attention or cross-attention) with optional KV cache
/// and optional attention weight capture.
#[derive(Debug, Clone)]
struct MultiHeadAttention {
    q_proj: Linear,
    k_proj: Linear,
    v_proj: Linear,
    out_proj: Linear,
    n_head: usize,
    head_dim: usize,
}

impl MultiHeadAttention {
    #[allow(clippy::too_many_arguments)]
    fn forward(
        &self,
        x: &Tensor,
        xa: Option<&Tensor>,
        kv_cache: Option<&mut Option<(Tensor, Tensor)>>,
        causal: bool,
        capture_weights: bool,
    ) -> Result<(Tensor, Option<Tensor>)> {
        let (b, q_len, d_model) = x.dims3()?;
        let q = self
            .q_proj
            .forward(x)?
            .reshape((b, q_len, self.n_head, self.head_dim))?
            .transpose(1, 2)?
            .contiguous()?;

        let (k, v) = if let Some(enc) = xa {
            // Cross-attention: reuse cached K/V across decoder steps for the same audio chunk.
            if let Some(cache_slot) = kv_cache {
                if let Some((ck, cv)) = cache_slot.as_ref() {
                    (ck.clone(), cv.clone())
                } else {
                    let (_, kv_len, _) = enc.dims3()?;
                    let k = self
                        .k_proj
                        .forward(enc)?
                        .reshape((b, kv_len, self.n_head, self.head_dim))?
                        .transpose(1, 2)?
                        .contiguous()?;
                    let v = self
                        .v_proj
                        .forward(enc)?
                        .reshape((b, kv_len, self.n_head, self.head_dim))?
                        .transpose(1, 2)?
                        .contiguous()?;
                    *cache_slot = Some((k.clone(), v.clone()));
                    (k, v)
                }
            } else {
                let (_, kv_len, _) = enc.dims3()?;
                let k = self
                    .k_proj
                    .forward(enc)?
                    .reshape((b, kv_len, self.n_head, self.head_dim))?
                    .transpose(1, 2)?
                    .contiguous()?;
                let v = self
                    .v_proj
                    .forward(enc)?
                    .reshape((b, kv_len, self.n_head, self.head_dim))?
                    .transpose(1, 2)?
                    .contiguous()?;
                (k, v)
            }
        } else {
            // Self-attention: append new K/V to cache if present.
            let k_new = self
                .k_proj
                .forward(x)?
                .reshape((b, q_len, self.n_head, self.head_dim))?
                .transpose(1, 2)?
                .contiguous()?;
            let v_new = self
                .v_proj
                .forward(x)?
                .reshape((b, q_len, self.n_head, self.head_dim))?
                .transpose(1, 2)?
                .contiguous()?;
            if let Some(cache_slot) = kv_cache {
                let (k_full, v_full) = if let Some((prev_k, prev_v)) = cache_slot.as_ref() {
                    (
                        Tensor::cat(&[prev_k, &k_new], 2)?,
                        Tensor::cat(&[prev_v, &v_new], 2)?,
                    )
                } else {
                    (k_new, v_new)
                };
                *cache_slot = Some((k_full.clone(), v_full.clone()));
                (k_full, v_full)
            } else {
                (k_new, v_new)
            }
        };

        let kv_len = k.dim(2)?;
        let scale = 1.0 / (self.head_dim as f64).sqrt();
        let mut scores = (q.matmul(&k.transpose(2, 3)?.contiguous()?)? * scale)?;

        if causal && q_len > 1 {
            let offset = kv_len.saturating_sub(q_len);
            let mut mask = vec![0.0f32; q_len * kv_len];
            for r in 0..q_len {
                let allowed = offset + r;
                for c in (allowed + 1)..kv_len {
                    mask[r * kv_len + c] = -1e9;
                }
            }
            let mask_t = Tensor::from_slice(&mask, (1, 1, q_len, kv_len), x.device())?;
            scores = scores.broadcast_add(&mask_t)?;
        }

        let weights = softmax_last_dim(&scores)?;
        let ctx = weights
            .matmul(&v)?
            .transpose(1, 2)?
            .contiguous()?
            .reshape((b, q_len, d_model))?;
        let out = self.out_proj.forward(&ctx)?;
        let captured = if capture_weights { Some(weights) } else { None };
        Ok((out, captured))
    }
}

/// Residual attention block used in both encoder (no cross-attn) and decoder (with cross-attn).
#[derive(Debug, Clone)]
struct ResidualAttentionBlock {
    attn: MultiHeadAttention,
    attn_ln: LayerNorm,
    cross_attn: Option<(MultiHeadAttention, LayerNorm)>,
    mlp_fc1: Linear,
    mlp_fc2: Linear,
    mlp_ln: LayerNorm,
}

impl ResidualAttentionBlock {
    fn forward_encoder(&self, x: &Tensor) -> Result<Tensor> {
        let (attn_out, _) =
            self.attn
                .forward(&self.attn_ln.forward(x)?, None, None, false, false)?;
        let x = (x + attn_out)?;
        let mlp_in = self.mlp_ln.forward(&x)?;
        let mlp_out = self
            .mlp_fc2
            .forward(&self.mlp_fc1.forward(&mlp_in)?.gelu()?)?;
        Ok((x + mlp_out)?)
    }

    fn forward_decoder(
        &self,
        x: &Tensor,
        encoder_out: &Tensor,
        self_kv: &mut Option<(Tensor, Tensor)>,
        cross_kv: &mut Option<(Tensor, Tensor)>,
        capture_cross_attn: bool,
    ) -> Result<(Tensor, Option<Tensor>)> {
        let (self_out, _) =
            self.attn
                .forward(&self.attn_ln.forward(x)?, None, Some(self_kv), true, false)?;
        let mut h = (x + self_out)?;

        let mut captured_cross = None;
        if let Some((cross, cross_ln)) = &self.cross_attn {
            let (cross_out, weights) = cross.forward(
                &cross_ln.forward(&h)?,
                Some(encoder_out),
                Some(cross_kv),
                false,
                capture_cross_attn,
            )?;
            h = (h + cross_out)?;
            captured_cross = weights;
        }

        let mlp_in = self.mlp_ln.forward(&h)?;
        let mlp_out = self
            .mlp_fc2
            .forward(&self.mlp_fc1.forward(&mlp_in)?.gelu()?)?;
        Ok(((h + mlp_out)?, captured_cross))
    }
}

/// Per-layer KV cache for incremental Whisper text decoding.
#[derive(Debug, Clone)]
pub struct DecoderKvCache {
    self_kv: Vec<Option<(Tensor, Tensor)>>,
    cross_kv: Vec<Option<(Tensor, Tensor)>>,
    position: usize,
}

impl DecoderKvCache {
    /// Creates an empty KV cache for a decoder with `n_layers` layers.
    pub fn new(n_layers: usize) -> Self {
        Self {
            self_kv: vec![None; n_layers],
            cross_kv: vec![None; n_layers],
            position: 0,
        }
    }

    /// Number of tokens currently cached in the decoder self-attention state.
    pub fn position(&self) -> usize {
        self.position
    }

    /// Clears all cached K/V tensors and resets `position` to 0.
    pub fn reset(&mut self) {
        for slot in &mut self.self_kv {
            *slot = None;
        }
        for slot in &mut self.cross_kv {
            *slot = None;
        }
        self.position = 0;
    }
}

/// Output of one Whisper decoder forward pass.
#[derive(Debug, Clone)]
pub struct DecoderOutput {
    /// Vocabulary logits of shape `[batch, seq_len, n_vocab]`.
    pub logits: Tensor,
    /// Cross-attention weights per decoder layer (`[batch, n_head, seq_len, enc_len]`),
    /// populated when `capture_cross_attn == true`.
    pub cross_attentions: Vec<Tensor>,
}

/// Whisper audio encoder (`conv1 -> gelu -> conv2 -> gelu -> +pos_emb -> blocks -> ln_post`).
#[derive(Debug, Clone)]
pub struct AudioEncoder {
    conv1: Conv1d,
    conv2: Conv1d,
    positional_embedding: Tensor,
    blocks: Vec<ResidualAttentionBlock>,
    ln_post: LayerNorm,
}

impl AudioEncoder {
    /// Encodes a log-mel spectrogram tensor of shape `[batch, n_mels, n_frames]`
    /// into encoder hidden states `[batch, n_frames / 2, n_audio_state]`.
    pub fn forward(&self, mel: &Tensor) -> Result<Tensor> {
        let x = self.conv1.forward(mel)?.gelu()?;
        let x = self.conv2.forward(&x)?.gelu()?;
        // [batch, d_model, seq_len] -> [batch, seq_len, d_model]
        let x = x.transpose(1, 2)?.contiguous()?;
        let seq_len = x.dim(1)?;
        let max_ctx = self.positional_embedding.dim(0)?;
        if seq_len > max_ctx {
            return Err(Error::Model(format!(
                "encoder sequence length {seq_len} exceeds positional embedding context {max_ctx}"
            )));
        }
        let pos = self.positional_embedding.i(..seq_len)?;
        let mut h = x.broadcast_add(&pos)?;
        for block in &self.blocks {
            h = block.forward_encoder(&h)?;
        }
        self.ln_post.forward(&h)
    }
}

/// Whisper autoregressive text decoder with KV cache and cross-attention capture.
#[derive(Debug, Clone)]
pub struct TextDecoder {
    token_embedding: Tensor,
    positional_embedding: Tensor,
    blocks: Vec<ResidualAttentionBlock>,
    ln: LayerNorm,
}

impl TextDecoder {
    /// Runs one decoder forward step over `tokens` (`[batch, seq_len]` u32 tensor).
    pub fn forward(
        &self,
        tokens: &Tensor,
        encoder_out: &Tensor,
        kv_cache: &mut DecoderKvCache,
        capture_cross_attn: bool,
    ) -> Result<DecoderOutput> {
        let (b, seq_len) = tokens.dims2()?;
        if kv_cache.self_kv.len() != self.blocks.len() {
            return Err(Error::Model(format!(
                "kv cache has {} layers, decoder expects {}",
                kv_cache.self_kv.len(),
                self.blocks.len()
            )));
        }
        let pos_start = kv_cache.position;
        let max_ctx = self.positional_embedding.dim(0)?;
        if pos_start + seq_len > max_ctx {
            return Err(Error::Model(format!(
                "decoder position {} exceeds context length {max_ctx}",
                pos_start + seq_len
            )));
        }

        let flat_toks = tokens.reshape((b * seq_len,))?;
        let d_model = self.token_embedding.dim(1)?;
        let tok_emb = self
            .token_embedding
            .index_select(&flat_toks, 0)?
            .reshape((b, seq_len, d_model))?;
        let pos_emb = self
            .positional_embedding
            .i(pos_start..pos_start + seq_len)?;
        let mut h = tok_emb.broadcast_add(&pos_emb)?;

        let mut cross_attentions = if capture_cross_attn {
            Vec::with_capacity(self.blocks.len())
        } else {
            Vec::new()
        };

        for (idx, block) in self.blocks.iter().enumerate() {
            let (next_h, cross_w) = block.forward_decoder(
                &h,
                encoder_out,
                &mut kv_cache.self_kv[idx],
                &mut kv_cache.cross_kv[idx],
                capture_cross_attn,
            )?;
            h = next_h;
            if let Some(w) = cross_w {
                cross_attentions.push(w);
            }
        }
        kv_cache.position += seq_len;

        let h = self.ln.forward(&h)?;
        // Tied output projection: [b * seq_len, d_model] @ [d_model, n_vocab]
        let n_vocab = self.token_embedding.dim(0)?;
        let logits = h
            .reshape((b * seq_len, d_model))?
            .matmul(&self.token_embedding.t()?)?
            .reshape((b, seq_len, n_vocab))?;

        Ok(DecoderOutput {
            logits,
            cross_attentions,
        })
    }
}

/// Complete Whisper ASR model (encoder + decoder + config + optional GGUF token strings).
#[derive(Debug, Clone)]
pub struct WhisperModel {
    pub config: WhisperConfig,
    pub encoder: AudioEncoder,
    pub decoder: TextDecoder,
    pub device: Device,
    /// Optional vocabulary strings loaded from GGUF `tokenizer.ggml.tokens`.
    pub gguf_tokens: Option<Vec<String>>,
}

impl WhisperModel {
    /// Creates a new empty [`DecoderKvCache`] matching this model's decoder layer count.
    pub fn new_kv_cache(&self) -> DecoderKvCache {
        DecoderKvCache::new(self.config.n_text_layer)
    }

    /// Runs the audio encoder on `mel` (`[batch, n_mels, n_frames]`).
    pub fn encode(&self, mel: &Tensor) -> Result<Tensor> {
        self.encoder.forward(mel)
    }

    /// Runs the text decoder on `tokens` (`[batch, seq_len]`).
    pub fn decode(
        &self,
        tokens: &Tensor,
        encoder_out: &Tensor,
        kv_cache: &mut DecoderKvCache,
        capture_cross_attn: bool,
    ) -> Result<DecoderOutput> {
        self.decoder
            .forward(tokens, encoder_out, kv_cache, capture_cross_attn)
    }

    /// Builds a deterministic synthetic Whisper model on `device` for offline testing.
    pub fn synthetic(config: WhisperConfig, device: &Device) -> Result<Self> {
        config.validate()?;
        let mut rng = DeterministicRng::new(0x5768_6973_7065_7231);

        let conv1 = Conv1d {
            weight: rng.tensor(&[config.n_audio_state, config.n_mels, 3], 0.05, device)?,
            bias: Tensor::zeros((config.n_audio_state,), DType::F32, device)?,
            padding: 1,
            stride: 1,
        };
        let conv2 = Conv1d {
            weight: rng.tensor(
                &[config.n_audio_state, config.n_audio_state, 3],
                0.05,
                device,
            )?,
            bias: Tensor::zeros((config.n_audio_state,), DType::F32, device)?,
            padding: 1,
            stride: 2,
        };
        let enc_pos = rng.tensor(&[config.n_audio_ctx, config.n_audio_state], 0.02, device)?;
        let mut enc_blocks = Vec::with_capacity(config.n_audio_layer);
        for _ in 0..config.n_audio_layer {
            enc_blocks.push(synthetic_block(
                &mut rng,
                config.n_audio_state,
                config.n_audio_head,
                false,
                device,
            )?);
        }
        let enc_ln = synthetic_ln(config.n_audio_state, device)?;

        let tok_emb = rng.tensor(&[config.n_vocab, config.n_text_state], 0.05, device)?;
        let dec_pos = rng.tensor(&[config.n_text_ctx, config.n_text_state], 0.02, device)?;
        let mut dec_blocks = Vec::with_capacity(config.n_text_layer);
        for _ in 0..config.n_text_layer {
            dec_blocks.push(synthetic_block(
                &mut rng,
                config.n_text_state,
                config.n_text_head,
                true,
                device,
            )?);
        }
        let dec_ln = synthetic_ln(config.n_text_state, device)?;

        Ok(Self {
            config,
            encoder: AudioEncoder {
                conv1,
                conv2,
                positional_embedding: enc_pos,
                blocks: enc_blocks,
                ln_post: enc_ln,
            },
            decoder: TextDecoder {
                token_embedding: tok_emb,
                positional_embedding: dec_pos,
                blocks: dec_blocks,
                ln: dec_ln,
            },
            device: device.clone(),
            gguf_tokens: None,
        })
    }

    /// Loads a Whisper model from a GGUF file using safe buffered file I/O (zero `unsafe`).
    pub fn from_gguf(path: impl AsRef<Path>, device: &Device) -> Result<Self> {
        let file = File::open(path.as_ref())?;
        let mut reader = BufReader::new(file);
        Self::from_gguf_reader(&mut reader, device)
    }

    /// Loads a Whisper model from any `Read + Seek` GGUF stream.
    pub fn from_gguf_reader<R: Read + Seek>(reader: &mut R, device: &Device) -> Result<Self> {
        let content = Content::read(reader)?;
        let config = infer_config_from_gguf(&content)?;
        config.validate()?;

        let gguf_tokens = read_gguf_tokens(&content);

        let conv1 = Conv1d {
            weight: load_f32_tensor(&content, reader, "encoder.conv1.weight", device)?,
            bias: load_f32_tensor(&content, reader, "encoder.conv1.bias", device)?,
            padding: 1,
            stride: 1,
        };
        let conv2 = Conv1d {
            weight: load_f32_tensor(&content, reader, "encoder.conv2.weight", device)?,
            bias: load_f32_tensor(&content, reader, "encoder.conv2.bias", device)?,
            padding: 1,
            stride: 2,
        };
        let enc_pos = load_f32_tensor(&content, reader, "encoder.positional_embedding", device)?;
        let mut enc_blocks = Vec::with_capacity(config.n_audio_layer);
        for i in 0..config.n_audio_layer {
            enc_blocks.push(load_gguf_block(
                &content,
                reader,
                &format!("encoder.blocks.{i}"),
                config.n_audio_state,
                config.n_audio_head,
                false,
                device,
            )?);
        }
        let enc_ln = LayerNorm::new(
            load_f32_tensor(&content, reader, "encoder.ln_post.weight", device)?,
            load_f32_tensor(&content, reader, "encoder.ln_post.bias", device)?,
        );

        let tok_emb = load_f32_tensor(&content, reader, "decoder.token_embedding.weight", device)?;
        let dec_pos = load_f32_tensor(&content, reader, "decoder.positional_embedding", device)?;
        let mut dec_blocks = Vec::with_capacity(config.n_text_layer);
        for i in 0..config.n_text_layer {
            dec_blocks.push(load_gguf_block(
                &content,
                reader,
                &format!("decoder.blocks.{i}"),
                config.n_text_state,
                config.n_text_head,
                true,
                device,
            )?);
        }
        let dec_ln = LayerNorm::new(
            load_f32_tensor(&content, reader, "decoder.ln.weight", device)?,
            load_f32_tensor(&content, reader, "decoder.ln.bias", device)?,
        );

        Ok(Self {
            config,
            encoder: AudioEncoder {
                conv1,
                conv2,
                positional_embedding: enc_pos,
                blocks: enc_blocks,
                ln_post: enc_ln,
            },
            decoder: TextDecoder {
                token_embedding: tok_emb,
                positional_embedding: dec_pos,
                blocks: dec_blocks,
                ln: dec_ln,
            },
            device: device.clone(),
            gguf_tokens,
        })
    }
}

fn meta_usize(content: &Content, key: &str) -> Option<usize> {
    let val = content.metadata.get(key)?;
    match val {
        Value::U8(x) => Some(*x as usize),
        Value::U16(x) => Some(*x as usize),
        Value::U32(x) => Some(*x as usize),
        Value::U64(x) => usize::try_from(*x).ok(),
        Value::I32(x) => usize::try_from(*x).ok(),
        Value::I64(x) => usize::try_from(*x).ok(),
        _ => None,
    }
}

fn read_gguf_tokens(content: &Content) -> Option<Vec<String>> {
    let Value::Array(arr) = content.metadata.get("tokenizer.ggml.tokens")? else {
        return None;
    };
    let mut tokens = Vec::with_capacity(arr.len());
    for item in arr {
        if let Value::String(s) = item {
            tokens.push(s.clone());
        } else {
            return None;
        }
    }
    Some(tokens)
}

fn infer_config_from_gguf(content: &Content) -> Result<WhisperConfig> {
    let base = WhisperConfig::tiny();
    let n_mels = meta_usize(content, "whisper.audio.mel_count")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "encoder.conv1.weight").as_str())
                .and_then(|t| t.shape.dims().get(1).copied())
        })
        .unwrap_or(base.n_mels);
    let n_audio_state = meta_usize(content, "whisper.audio.embedding_length")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "encoder.conv1.weight").as_str())
                .and_then(|t| t.shape.dims().first().copied())
        })
        .unwrap_or(base.n_audio_state);
    let n_audio_ctx = meta_usize(content, "whisper.audio.context_length")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "encoder.positional_embedding").as_str())
                .and_then(|t| t.shape.dims().first().copied())
        })
        .unwrap_or(base.n_audio_ctx);
    let n_audio_head =
        meta_usize(content, "whisper.audio.head_count").unwrap_or((n_audio_state / 64).max(1));
    let n_audio_layer = meta_usize(content, "whisper.audio.block_count")
        .unwrap_or_else(|| count_numbered_blocks(content, "encoder.blocks."));

    let n_vocab = meta_usize(content, "whisper.vocab_size")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "decoder.token_embedding.weight").as_str())
                .and_then(|t| t.shape.dims().first().copied())
        })
        .unwrap_or(base.n_vocab);
    let n_text_state = meta_usize(content, "whisper.text.embedding_length")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "decoder.token_embedding.weight").as_str())
                .and_then(|t| t.shape.dims().get(1).copied())
        })
        .unwrap_or(n_audio_state);
    let n_text_ctx = meta_usize(content, "whisper.text.context_length")
        .or_else(|| {
            content
                .tensor_infos
                .get(resolve_name(content, "decoder.positional_embedding").as_str())
                .and_then(|t| t.shape.dims().first().copied())
        })
        .unwrap_or(base.n_text_ctx);
    let n_text_head =
        meta_usize(content, "whisper.text.head_count").unwrap_or((n_text_state / 64).max(1));
    let n_text_layer = meta_usize(content, "whisper.text.block_count")
        .unwrap_or_else(|| count_numbered_blocks(content, "decoder.blocks."));

    Ok(WhisperConfig {
        n_mels,
        n_audio_ctx,
        n_audio_state,
        n_audio_head,
        n_audio_layer,
        n_vocab,
        n_text_ctx,
        n_text_state,
        n_text_head,
        n_text_layer,
    })
}

fn count_numbered_blocks(content: &Content, prefix: &str) -> usize {
    let hf_prefix = hf_alias(prefix);
    let mut max_idx: Option<usize> = None;
    for name in content.tensor_infos.keys() {
        let stripped = name
            .strip_prefix(prefix)
            .or_else(|| name.strip_prefix(hf_prefix.as_str()));
        if let Some(rest) = stripped {
            if let Some(num_str) = rest.split('.').next() {
                if let Ok(idx) = num_str.parse::<usize>() {
                    max_idx = Some(max_idx.map_or(idx, |m| m.max(idx)));
                }
            }
        }
    }
    max_idx.map_or(0, |m| m + 1)
}

/// Maps a canonical (OpenAI-style) tensor name to the name stored in `content`.
///
/// Returns `name` unchanged when the file uses the canonical layout; otherwise
/// translates to the Hugging Face layout used by candle's published quantized
/// Whisper GGUFs (`model.encoder.layers.N.self_attn.q_proj.weight`, ...).
fn resolve_name(content: &Content, name: &str) -> String {
    if content.tensor_infos.contains_key(name) {
        return name.to_string();
    }
    hf_alias(name)
}

/// Pure canonical -> Hugging Face tensor-name translation.
pub fn hf_alias(name: &str) -> String {
    let mut n = name.to_string();
    for (from, to) in [
        (
            "encoder.positional_embedding",
            "encoder.embed_positions.weight",
        ),
        (
            "decoder.positional_embedding",
            "decoder.embed_positions.weight",
        ),
        (
            "decoder.token_embedding.weight",
            "decoder.embed_tokens.weight",
        ),
        ("encoder.ln_post.", "encoder.layer_norm."),
        ("decoder.ln.", "decoder.layer_norm."),
        ("encoder.blocks.", "encoder.layers."),
        ("decoder.blocks.", "decoder.layers."),
        (".cross_attn_ln.", ".encoder_attn_layer_norm."),
        (".cross_attn.", ".encoder_attn."),
        (".attn_ln.", ".self_attn_layer_norm."),
        (".attn.", ".self_attn."),
        (".query.", ".q_proj."),
        (".key.", ".k_proj."),
        (".value.", ".v_proj."),
        (".out.", ".out_proj."),
        (".mlp_ln.", ".final_layer_norm."),
        (".mlp.0.", ".fc1."),
        (".mlp.2.", ".fc2."),
    ] {
        n = n.replace(from, to);
    }
    format!("model.{n}")
}

fn load_f32_tensor<R: Read + Seek>(
    content: &Content,
    reader: &mut R,
    name: &str,
    device: &Device,
) -> Result<Tensor> {
    let name = resolve_name(content, name);
    if !content.tensor_infos.contains_key(&name) {
        return Err(Error::MissingTensor(name));
    }
    let qt = content.tensor(reader, &name, device)?;
    Ok(qt.dequantize(device)?)
}

fn load_linear<R: Read + Seek>(
    content: &Content,
    reader: &mut R,
    weight_name: &str,
    bias_name: Option<&str>,
    device: &Device,
) -> Result<Linear> {
    let weight_name = resolve_name(content, weight_name);
    let info = content
        .tensor_infos
        .get(&weight_name)
        .ok_or_else(|| Error::MissingTensor(weight_name.clone()))?;
    let out_features = info.shape.dims().first().copied().unwrap_or(0);
    let dtype = info.ggml_dtype;
    let qt = content.tensor(reader, &weight_name, device)?;

    let bias = match bias_name {
        Some(b) if content.tensor_infos.contains_key(&resolve_name(content, b)) => {
            Some(load_f32_tensor(content, reader, b, device)?)
        }
        _ => None,
    };

    if matches!(dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16) {
        Linear::dense(qt.dequantize(device)?, bias)
    } else {
        let qmm = QMatMul::from_qtensor(qt)?;
        Ok(Linear::quantized(qmm, out_features, bias))
    }
}

fn load_gguf_attn<R: Read + Seek>(
    content: &Content,
    reader: &mut R,
    prefix: &str,
    d_model: usize,
    n_head: usize,
    device: &Device,
) -> Result<MultiHeadAttention> {
    Ok(MultiHeadAttention {
        q_proj: load_linear(
            content,
            reader,
            &format!("{prefix}.query.weight"),
            Some(&format!("{prefix}.query.bias")),
            device,
        )?,
        k_proj: load_linear(
            content,
            reader,
            &format!("{prefix}.key.weight"),
            None,
            device,
        )?,
        v_proj: load_linear(
            content,
            reader,
            &format!("{prefix}.value.weight"),
            Some(&format!("{prefix}.value.bias")),
            device,
        )?,
        out_proj: load_linear(
            content,
            reader,
            &format!("{prefix}.out.weight"),
            Some(&format!("{prefix}.out.bias")),
            device,
        )?,
        n_head,
        head_dim: d_model / n_head,
    })
}

fn load_gguf_block<R: Read + Seek>(
    content: &Content,
    reader: &mut R,
    prefix: &str,
    d_model: usize,
    n_head: usize,
    with_cross: bool,
    device: &Device,
) -> Result<ResidualAttentionBlock> {
    let attn = load_gguf_attn(
        content,
        reader,
        &format!("{prefix}.attn"),
        d_model,
        n_head,
        device,
    )?;
    let attn_ln = LayerNorm::new(
        load_f32_tensor(content, reader, &format!("{prefix}.attn_ln.weight"), device)?,
        load_f32_tensor(content, reader, &format!("{prefix}.attn_ln.bias"), device)?,
    );
    let cross_attn = if with_cross {
        let ca = load_gguf_attn(
            content,
            reader,
            &format!("{prefix}.cross_attn"),
            d_model,
            n_head,
            device,
        )?;
        let ca_ln = LayerNorm::new(
            load_f32_tensor(
                content,
                reader,
                &format!("{prefix}.cross_attn_ln.weight"),
                device,
            )?,
            load_f32_tensor(
                content,
                reader,
                &format!("{prefix}.cross_attn_ln.bias"),
                device,
            )?,
        );
        Some((ca, ca_ln))
    } else {
        None
    };
    let mlp_fc1 = load_linear(
        content,
        reader,
        &format!("{prefix}.mlp.0.weight"),
        Some(&format!("{prefix}.mlp.0.bias")),
        device,
    )?;
    let mlp_fc2 = load_linear(
        content,
        reader,
        &format!("{prefix}.mlp.2.weight"),
        Some(&format!("{prefix}.mlp.2.bias")),
        device,
    )?;
    let mlp_ln = LayerNorm::new(
        load_f32_tensor(content, reader, &format!("{prefix}.mlp_ln.weight"), device)?,
        load_f32_tensor(content, reader, &format!("{prefix}.mlp_ln.bias"), device)?,
    );
    Ok(ResidualAttentionBlock {
        attn,
        attn_ln,
        cross_attn,
        mlp_fc1,
        mlp_fc2,
        mlp_ln,
    })
}

/// Simple deterministic PRNG for synthetic test weights.
struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_f32(&mut self) -> f32 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let bits = (self.state >> 40) as u32;
        (bits as f32 / ((1u32 << 24) as f32)) * 2.0 - 1.0
    }

    fn tensor(&mut self, shape: &[usize], scale: f32, device: &Device) -> Result<Tensor> {
        let len: usize = shape.iter().product();
        let data: Vec<f32> = (0..len).map(|_| self.next_f32() * scale).collect();
        Ok(Tensor::from_slice(&data, shape, device)?)
    }
}

fn synthetic_ln(dim: usize, device: &Device) -> Result<LayerNorm> {
    Ok(LayerNorm::new(
        Tensor::ones((dim,), DType::F32, device)?,
        Tensor::zeros((dim,), DType::F32, device)?,
    ))
}

fn synthetic_linear(
    rng: &mut DeterministicRng,
    in_dim: usize,
    out_dim: usize,
    with_bias: bool,
    device: &Device,
) -> Result<Linear> {
    let w = rng.tensor(&[out_dim, in_dim], 0.05, device)?;
    let b = if with_bias {
        Some(Tensor::zeros((out_dim,), DType::F32, device)?)
    } else {
        None
    };
    Linear::dense(w, b)
}

fn synthetic_attn(
    rng: &mut DeterministicRng,
    d_model: usize,
    n_head: usize,
    device: &Device,
) -> Result<MultiHeadAttention> {
    Ok(MultiHeadAttention {
        q_proj: synthetic_linear(rng, d_model, d_model, true, device)?,
        k_proj: synthetic_linear(rng, d_model, d_model, false, device)?,
        v_proj: synthetic_linear(rng, d_model, d_model, true, device)?,
        out_proj: synthetic_linear(rng, d_model, d_model, true, device)?,
        n_head,
        head_dim: d_model / n_head,
    })
}

fn synthetic_block(
    rng: &mut DeterministicRng,
    d_model: usize,
    n_head: usize,
    with_cross: bool,
    device: &Device,
) -> Result<ResidualAttentionBlock> {
    let cross_attn = if with_cross {
        Some((
            synthetic_attn(rng, d_model, n_head, device)?,
            synthetic_ln(d_model, device)?,
        ))
    } else {
        None
    };
    Ok(ResidualAttentionBlock {
        attn: synthetic_attn(rng, d_model, n_head, device)?,
        attn_ln: synthetic_ln(d_model, device)?,
        cross_attn,
        mlp_fc1: synthetic_linear(rng, d_model, d_model * 4, true, device)?,
        mlp_fc2: synthetic_linear(rng, d_model * 4, d_model, true, device)?,
        mlp_ln: synthetic_ln(d_model, device)?,
    })
}
