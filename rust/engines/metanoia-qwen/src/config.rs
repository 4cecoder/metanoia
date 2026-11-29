//! Hyperparameters read from GGUF metadata. Keys and layout follow
//! qwentts.cpp `src/talker-weights.h`, `src/code-predictor-weights.h`,
//! and the codec readers (`seanet-encoder.h`, `encoder-transformer.h`,
//! `tokenizer-transformer.h`, `quantizer-*.h`).

use serde::{Deserialize, Serialize};

use crate::gguf::GgufFile;
use crate::{Error, Result};

/// Code-predictor (MTP head) hyperparameters from the talker GGUF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodePredictorConfig {
    pub hidden_size: u32,
    pub intermediate_size: u32,
    pub num_hidden_layers: u32,
    pub num_attention_heads: u32,
    pub num_key_value_heads: u32,
    pub head_dim: u32,
    pub vocab_size: u32,
    pub rope_theta: f32,
    pub rms_norm_eps: f32,
}

/// Autoregressive Talker LM hyperparameters from the talker GGUF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TalkerConfig {
    pub hidden_size: u32,
    pub intermediate_size: u32,
    pub num_hidden_layers: u32,
    pub num_attention_heads: u32,
    pub num_key_value_heads: u32,
    pub head_dim: u32,
    pub vocab_size: u32,
    pub rope_theta: f32,
    pub rms_norm_eps: f32,
    /// mrope section sizes [t, h, w]; all zero when the GGUF stores a different count.
    pub mrope_section: [u32; 3],
    pub mrope_interleaved: bool,
    /// Number of RVQ codebook groups predicted per frame.
    pub num_code_groups: u32,
    pub code_predictor: CodePredictorConfig,
}

impl TalkerConfig {
    pub fn from_gguf(gguf: &GgufFile) -> Result<Self> {
        let mrope = gguf
            .get_u32_array("qwen3-tts.talker.rope.mrope_section")
            .unwrap_or_default();
        let mrope_section = match mrope.as_slice() {
            [t, h, w] => [*t, *h, *w],
            _ => [0, 0, 0],
        };
        let cfg = Self {
            hidden_size: gguf.get_u32("qwen3-tts.talker.embedding_length")?,
            intermediate_size: gguf.get_u32("qwen3-tts.talker.feed_forward_length")?,
            num_hidden_layers: gguf.get_u32("qwen3-tts.talker.block_count")?,
            num_attention_heads: gguf.get_u32("qwen3-tts.talker.attention.head_count")?,
            num_key_value_heads: gguf.get_u32("qwen3-tts.talker.attention.head_count_kv")?,
            head_dim: gguf.get_u32("qwen3-tts.talker.attention.key_length")?,
            vocab_size: gguf.get_u32("qwen3-tts.talker.vocab_size")?,
            rope_theta: gguf.get_f32("qwen3-tts.talker.rope.freq_base")?,
            rms_norm_eps: gguf.get_f32("qwen3-tts.talker.attention.layer_norm_rms_epsilon")?,
            mrope_section,
            // Real files store the flag at `talker.mrope_interleaved`; the C++ key
            // `talker.rope.mrope_interleaved` is absent there and reads as false.
            mrope_interleaved: gguf
                .get_bool("qwen3-tts.talker.mrope_interleaved")
                .or_else(|_| gguf.get_bool("qwen3-tts.talker.rope.mrope_interleaved"))
                .unwrap_or(false),
            num_code_groups: gguf.get_u32("qwen3-tts.num_code_groups")?,
            code_predictor: CodePredictorConfig {
                hidden_size: gguf.get_u32("qwen3-tts.code_pred.embedding_length")?,
                intermediate_size: gguf.get_u32("qwen3-tts.code_pred.feed_forward_length")?,
                num_hidden_layers: gguf.get_u32("qwen3-tts.code_pred.block_count")?,
                num_attention_heads: gguf.get_u32("qwen3-tts.code_pred.attention.head_count")?,
                num_key_value_heads: gguf.get_u32("qwen3-tts.code_pred.attention.head_count_kv")?,
                head_dim: gguf.get_u32("qwen3-tts.code_pred.attention.key_length")?,
                vocab_size: gguf.get_u32("qwen3-tts.code_pred.vocab_size")?,
                rope_theta: gguf.get_f32("qwen3-tts.code_pred.rope.freq_base")?,
                rms_norm_eps: gguf
                    .get_f32("qwen3-tts.code_pred.attention.layer_norm_rms_epsilon")?,
            },
        };
        if cfg.num_hidden_layers == 0 || cfg.hidden_size == 0 {
            return Err(Error::Config(format!(
                "invalid talker hyperparameters (layers={} hidden={})",
                cfg.num_hidden_layers, cfg.hidden_size
            )));
        }
        Ok(cfg)
    }
}

/// Codec (12 Hz speech tokenizer) hyperparameters from the tokenizer GGUF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodecEncoderConfig {
    pub hidden_size: u32,
    pub num_hidden_layers: u32,
    pub num_attention_heads: u32,
    pub num_key_value_heads: u32,
    pub head_dim: u32,
    pub intermediate_size: u32,
    pub rope_theta: f32,
    pub norm_eps: f32,
    pub kernel_size: u32,
    pub residual_kernel_size: u32,
    pub last_kernel_size: u32,
    pub num_filters: u32,
    pub compress: u32,
    pub upsampling_ratios: Vec<u32>,
    pub codebook_size: u32,
    pub vq_hidden_dim: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodecDecoderConfig {
    pub hidden_size: u32,
    pub latent_dim: u32,
    pub num_hidden_layers: u32,
    pub num_attention_heads: u32,
    pub num_key_value_heads: u32,
    pub head_dim: u32,
    pub intermediate_size: u32,
    pub sliding_window: u32,
    pub rope_theta: f32,
    pub rms_norm_eps: f32,
    pub num_quantizers: u32,
    pub num_semantic_quantizers: u32,
    pub codebook_size: u32,
    pub codebook_dim_internal: u32,
    pub vq_hidden_dim: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodecConfig {
    pub encoder: CodecEncoderConfig,
    pub decoder: CodecDecoderConfig,
}

impl CodecConfig {
    pub fn from_gguf(gguf: &GgufFile) -> Result<Self> {
        let e = "qwen3-tts-tokenizer.encoder";
        let d = "qwen3-tts-tokenizer.decoder";
        let encoder = CodecEncoderConfig {
            hidden_size: gguf.get_u32(&format!("{e}.hidden_size"))?,
            num_hidden_layers: gguf.get_u32(&format!("{e}.num_hidden_layers"))?,
            num_attention_heads: gguf.get_u32(&format!("{e}.num_attention_heads"))?,
            num_key_value_heads: gguf.get_u32(&format!("{e}.num_key_value_heads"))?,
            head_dim: gguf.get_u32(&format!("{e}.head_dim"))?,
            intermediate_size: gguf.get_u32(&format!("{e}.intermediate_size"))?,
            rope_theta: gguf.get_f32(&format!("{e}.rope_theta"))?,
            norm_eps: gguf.get_f32(&format!("{e}.norm_eps"))?,
            kernel_size: gguf.get_u32(&format!("{e}.kernel_size"))?,
            residual_kernel_size: gguf.get_u32(&format!("{e}.residual_kernel_size"))?,
            last_kernel_size: gguf.get_u32(&format!("{e}.last_kernel_size"))?,
            num_filters: gguf.get_u32(&format!("{e}.num_filters"))?,
            compress: gguf.get_u32(&format!("{e}.compress"))?,
            upsampling_ratios: gguf.get_u32_array(&format!("{e}.upsampling_ratios"))?,
            codebook_size: gguf.get_u32(&format!("{e}.codebook_size"))?,
            vq_hidden_dim: gguf.get_u32(&format!("{e}.vector_quantization_hidden_dim"))?,
        };
        let decoder = CodecDecoderConfig {
            hidden_size: gguf.get_u32(&format!("{d}.hidden_size"))?,
            latent_dim: gguf.get_u32(&format!("{d}.latent_dim"))?,
            num_hidden_layers: gguf.get_u32(&format!("{d}.num_hidden_layers"))?,
            num_attention_heads: gguf.get_u32(&format!("{d}.num_attention_heads"))?,
            num_key_value_heads: gguf.get_u32(&format!("{d}.num_key_value_heads"))?,
            head_dim: gguf.get_u32(&format!("{d}.head_dim"))?,
            intermediate_size: gguf.get_u32(&format!("{d}.intermediate_size"))?,
            sliding_window: gguf.get_u32(&format!("{d}.sliding_window"))?,
            rope_theta: gguf.get_f32(&format!("{d}.rope_theta"))?,
            rms_norm_eps: gguf.get_f32(&format!("{d}.rms_norm_eps"))?,
            num_quantizers: gguf.get_u32(&format!("{d}.num_quantizers"))?,
            num_semantic_quantizers: gguf.get_u32(&format!("{d}.num_semantic_quantizers"))?,
            codebook_size: gguf.get_u32(&format!("{d}.codebook_size"))?,
            codebook_dim_internal: gguf.get_u32(&format!("{d}.codebook_dim_internal"))?,
            vq_hidden_dim: gguf.get_u32(&format!("{d}.vector_quantization_hidden_dim"))?,
        };
        Ok(Self { encoder, decoder })
    }
}
