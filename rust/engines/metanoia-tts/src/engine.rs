//! The synthesis engine trait and its request/response value types.

use crate::Result;

/// Output sample rate for every chunk an engine emits.
pub use crate::wav::OUTPUT_SAMPLE_RATE;

/// Reference to a voice by name. Engines resolve it through a
/// [`crate::voice::VoiceRegistry`] (or, for the remote backend, on the server).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoiceRef {
    pub name: String,
}

impl VoiceRef {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

/// One synthesis request: text to speak in a given voice.
#[derive(Debug, Clone, PartialEq)]
pub struct SynthRequest {
    pub text: String,
    pub voice: VoiceRef,
    /// Optional RNG seed for engines that support deterministic output.
    pub seed: Option<u64>,
    /// Language tag, e.g. `"en"`.
    pub language: String,
}

/// A block of mono `f32` audio in `[-1.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

/// Summary of one `synthesize` call.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SynthStats {
    /// Chunks handed to the sink.
    pub chunks: usize,
    /// Total samples handed to the sink.
    pub samples: usize,
    /// True when the sink returned `false` and synthesis stopped early.
    pub cancelled: bool,
    /// Per-stage wall time in milliseconds (engine-specific names, e.g. `talker`, `codec`).
    pub timings_ms: Vec<(String, f64)>,
    /// Why generation stopped for each text unit (e.g. `eos`, `max_new`): `max_new` means the
    /// model never produced its stop token and ran to the length cap.
    pub stops: Vec<String>,
}

/// A speech synthesis backend.
///
/// Audio is streamed chunk by chunk into `sink`. Returning `false` from the
/// sink cancels the remaining work and yields `cancelled: true` in the stats.
pub trait Engine {
    /// Names of the voices this engine can speak with.
    fn voice_names(&self) -> Vec<String> {
        Vec::new()
    }

    /// Registers (or replaces) a clone voice from a reference WAV and its transcript.
    fn register_voice(
        &mut self,
        _name: &str,
        _reference_audio: &std::path::Path,
        _reference_text: Option<&str>,
    ) -> Result<()> {
        Err(crate::Error::Engine("register_voice unsupported".into()))
    }

    fn synthesize(
        &mut self,
        req: &SynthRequest,
        sink: &mut dyn FnMut(AudioChunk) -> bool,
    ) -> Result<SynthStats>;
}
