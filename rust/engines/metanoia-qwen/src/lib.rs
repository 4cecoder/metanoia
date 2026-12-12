//! Pure-Rust Qwen3-TTS engine: 1:1 port of qwentts.cpp, built on candle.
//!
//! Modules so far (qwentts.cpp counterparts in parentheses):
//! - [`utf8`] (`utf8.h`, portable parts)
//! - [`bpe`] (`bpe.h`): byte-level BPE tokenizer and pre-tokenizer
//! - [`gguf`] (`gguf-weights.h`): memory-mapped GGUF access and tensor loading
//! - [`config`] (`talker-weights.h` and codec readers): hyperparameters
//! - [`prompt`] (`prompt-builder.h`): talker prompt id sequences
//! - [`philox`] (`philox.h`): Philox4x32-10 uniform PRNG
//! - [`sampling`] (`sampling.h`, `sampling-graph.h`): repetition penalty, temperature, top-k, top-p, multinomial
//! - [`kv_cache`] (`kv-cache.h`), [`rope`] (M-RoPE), [`nn`] (RMSNorm, SwiGLU, QMatMul linear)
//! - [`talker`] (`talker-weights.h`, `talker-forward.h`, prompt-builder prefill layout)

pub mod accel;
pub mod bpe;
pub mod config;
pub mod cpu;
pub mod generate;
pub mod gguf;
pub mod kv_cache;
pub mod nn;
pub mod philox;
pub mod pipeline;
pub mod prep;
pub mod prompt;
pub mod rope;
pub mod sampling;
pub mod talker;
pub mod utf8;

pub use bpe::Tokenizer;
pub use config::{CodePredictorConfig, CodecConfig, TalkerConfig};
pub use gguf::{GgufFile, TensorDesc};

/// Errors from GGUF parsing, config validation and tokenizer setup.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("candle: {0}")]
    Candle(#[from] candle_core::Error),
    #[error("gguf: missing metadata key '{0}'")]
    MissingKey(String),
    #[error("gguf: metadata key '{key}' has the wrong type: {reason}")]
    WrongType { key: String, reason: String },
    #[error("gguf: missing tensor '{0}'")]
    MissingTensor(String),
    #[error(
        "gguf: tensor '{tensor}' ends at byte {end} but the file is {file_size} bytes (truncated?)"
    )]
    Truncated {
        tensor: String,
        end: u64,
        file_size: u64,
    },
    #[error("tokenizer: {0}")]
    Tokenizer(String),
    #[error("config: {0}")]
    Config(String),
}

pub type Result<T> = std::result::Result<T, Error>;
pub mod audio;
pub mod code_predictor;
pub mod codec;
pub mod mel;
pub mod qwen4_moe;
pub mod speaker;
