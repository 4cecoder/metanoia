//! Text-to-speech base for Metanoia: engine trait, voice registry, WAV I/O,
//! text chunking, the worker line protocol, and a remote HTTP backend.
//!
//! The native Qwen FFI backend is not part of this crate yet.

use std::io;

pub mod chunk;
pub mod engine;
pub mod estimate;
pub mod null;
pub mod protocol;
#[cfg(feature = "net")]
pub mod remote;
pub mod voice;
pub mod wav;
pub mod worker;

pub use engine::{AudioChunk, Engine, SynthRequest, SynthStats, VoiceRef};
pub use null::NullEngine;
pub use wav::OUTPUT_SAMPLE_RATE;

/// Errors produced by this crate.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// `voices.json` is malformed or does not describe a valid voice table.
    #[error("invalid voices.json: {0}")]
    VoicesJson(#[from] serde_json::Error),
    /// A voice entry is unusable (missing or unreadable reference clip).
    #[error("voice '{voice}': {reason}")]
    Voice { voice: String, reason: String },
    /// A WAV file could not be decoded or encoded.
    #[error("wav: {0}")]
    Wav(#[from] hound::Error),
    /// Filesystem or stream I/O failed.
    #[error("io: {0}")]
    Io(#[from] io::Error),
    /// A worker protocol line was not a valid request.
    #[error("invalid worker request")]
    InvalidRequest,
    /// The engine failed to load or synthesize.
    #[error("engine: {0}")]
    Engine(String),
    /// The remote backend could not be reached or returned an HTTP error.
    #[error("transport: {0}")]
    Transport(String),
}

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, Error>;
