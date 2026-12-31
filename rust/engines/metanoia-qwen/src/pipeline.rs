//! End-to-end Qwen3-TTS pipeline (`pipeline-tts.cpp`): text to speech, plain voice and
//! voice clone, with streaming audio.
//!
//! One [`QwenTts`] holds every model resident (talker, code predictor, codec decoder,
//! speaker encoder, tokenizer) and is reused across [`QwenTts::synthesize`] calls.
//!
//! Modes (as in `pipeline-tts.cpp` / `prompt-builder.h`):
//! - [`Voice::Default`]: plain prefill, no speaker slot.
//! - [`Voice::Clone`] with `ref_text` and reference codes: in-context (ICL) clone. The
//!   speaker x-vector fills the speaker slot and the reference frames are interleaved with
//!   the reference transcript. The decoder is primed with the reference tail.
//! - [`Voice::Clone`] without `ref_text` (or with no reference codes, see below):
//!   x-vector-only clone. The speaker x-vector fills the speaker slot of the plain prefill.
//!
//! The codec encoder (`codec::encode`) turns the reference clip into codes itself when the
//! caller gives none ([`Voice::Clone::ref_codes`] stays as an override), so any recorded or
//! imported clip with a transcript runs in ICL mode. Without `ref_text` the call is
//! x-vector-only ([`Mode::XVector`]).
//!
//! Reference voices are cached per `(wav, transcript)`: the x-vector, tokenized transcript,
//! encoded codes and the codec decoder state primed with the reference tail are computed once.
//!
//! Audio is decoded by a stateful streaming decoder ([`DecoderStream`]): each new frame costs
//! one incremental step, so the first chunk can leave after two frames.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Instant;

use candle_core::{Device, Tensor};

use crate::audio::read_mono;
use crate::code_predictor::{CodePredictor, CodePredictorWeights, ACOUSTIC_GROUPS};
use crate::codec::decode::{CodecDecoder, DecoderStream, SAMPLE_RATE};
use crate::codec::encode::{CodecEncoder, Precision};
use crate::generate::{c0_subseq, next_input_embedding, OverlayCtx, FRAME_CODES, SUPPRESS_TAIL};
use crate::kv_cache::KvCache;
use crate::prompt::{
    codec_left, codec_prefill, ref_prompt_ids, text_prompt_ids, CodecSlot, CodecSpecials,
};
use crate::sampling::{apply_suppress, sample_top_k_p, SubParams, TalkerParams};
use crate::speaker::{SpeakerEncoder, SPEAKER_SAMPLE_RATE};
use crate::talker::{
    codec_specials_from_gguf, language_id, IclReference, PrefillEmbeds, Talker, TalkerWeights,
    TextSpecials,
};
use crate::{Error, GgufFile, Result, TalkerConfig, Tokenizer};

/// File names inside the model directory.
pub const TALKER_GGUF: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
pub const TALKER_GGUF_Q4_K_M: &str = "qwen-talker-0.6b-base-Q4_K_M.gguf";
pub const CODEC_GGUF: &str = "qwen-tokenizer-12hz-Q8_0.gguf";
pub const CODEC_GGUF_Q4_K_M: &str = "qwen-tokenizer-12hz-Q4_K_M.gguf";

/// Resolves which talker GGUF to load from `model_dir`, auto-detecting `Q4_K_M` or `Q8_0`.
/// On Android prefers `Q4_K_M` when both are installed; on desktop prefers `Q8_0` when both exist.
pub fn resolve_talker_gguf(model_dir: &Path) -> PathBuf {
    let order = if cfg!(target_os = "android") {
        [TALKER_GGUF_Q4_K_M, TALKER_GGUF]
    } else {
        [TALKER_GGUF, TALKER_GGUF_Q4_K_M]
    };
    for name in order {
        let p = model_dir.join(name);
        if p.is_file() {
            return p;
        }
    }
    model_dir.join(order[0])
}

/// Resolves which 12 Hz codec GGUF to load from `model_dir`, auto-detecting `Q8_0` or `Q4_K_M`.
pub fn resolve_codec_gguf(model_dir: &Path) -> PathBuf {
    for name in [CODEC_GGUF, CODEC_GGUF_Q4_K_M] {
        let p = model_dir.join(name);
        if p.is_file() {
            return p;
        }
    }
    model_dir.join(CODEC_GGUF)
}

/// One codec frame: semantic code then 15 acoustic codes.
pub type Frame = [u32; FRAME_CODES];

/// Compute device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceKind {
    #[default]
    Cpu,
    /// Apple GPU; needs the `metal` cargo feature.
    Metal,
}

/// Options for [`QwenTts::load`].
#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// Worker threads for the global rayon pool. `None` keeps rayon's default.
    pub threads: Option<usize>,
    pub device: DeviceKind,
}

/// A block of mono `f32` audio.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

/// Reference voice for cloning.
#[derive(Debug, Clone, PartialEq)]
pub enum Voice {
    Default,
    Clone {
        ref_wav: PathBuf,
        /// Transcript of the reference. `None` selects x-vector-only cloning.
        ref_text: Option<String>,
        /// Reference codec frames; `None` encodes them from `ref_wav` (cached per voice).
        ref_codes: Option<Vec<Frame>>,
        /// Precomputed speaker x-vector (the C++ `ref_spk_emb`); skips reading the wav.
        ref_speaker: Option<Vec<f32>>,
    },
}

/// Sampling and streaming parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct SynthParams {
    pub seed: i64,
    pub temperature: f32,
    pub top_k: i32,
    pub top_p: f32,
    pub repetition_penalty: f32,
    pub sub_temperature: f32,
    pub sub_top_k: i32,
    pub sub_top_p: f32,
    pub max_new: usize,
    /// Language name (`"English"`, ...) or `"auto"`.
    pub language: String,
    /// Frames before the first audio chunk is decoded and emitted.
    pub first_chunk_frames: usize,
    /// Frames in the second chunk; each later chunk doubles up to `max_chunk_frames`
    /// (the decoder is stateful, so chunk size only trades call overhead for latency).
    pub chunk_frames: usize,
    pub max_chunk_frames: usize,
    /// Decoder priming context in frames (ICL reference tail); `None` uses `2 * sliding_window`.
    pub left_context: Option<usize>,
}

impl Default for SynthParams {
    fn default() -> Self {
        Self {
            seed: 42,
            temperature: 0.9,
            top_k: 50,
            top_p: 1.0,
            repetition_penalty: 1.05,
            sub_temperature: 0.9,
            sub_top_k: 50,
            sub_top_p: 1.0,
            max_new: 1500,
            language: "auto".into(),
            first_chunk_frames: 2,
            chunk_frames: 4,
            max_chunk_frames: 16,
            left_context: None,
        }
    }
}

/// Which prompt layout a call used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plain,
    XVector,
    Icl,
}

/// Why generation stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Eos,
    MaxNew,
    Cancelled,
}

/// Result and timing of one [`QwenTts::synthesize`] call.
#[derive(Debug, Clone)]
pub struct Stats {
    pub mode: Mode,
    pub stop: Stop,
    pub frames: usize,
    pub samples: usize,
    pub chunks: usize,
    /// Every generated frame, for parity checks.
    pub codes: Vec<Frame>,
    /// Reference preparation (x-vector, codec encode, decoder priming), zero on a cache hit.
    pub ref_ms: f64,
    /// Of `ref_ms`: encoding the reference clip to codes (zero when cached or supplied).
    pub encode_ms: f64,
    /// Of `ref_ms`: priming the streaming decoder with the reference tail (zero when cached).
    pub prime_ms: f64,
    pub prefill_ms: f64,
    /// Talker decode steps plus logits sampling.
    pub talker_ms: f64,
    pub predictor_ms: f64,
    pub codec_ms: f64,
    /// Call start to the first chunk reaching the sink.
    pub first_audio_ms: f64,
    pub total_ms: f64,
}

impl Stats {
    pub fn audio_secs(&self) -> f64 {
        self.samples as f64 / f64::from(SAMPLE_RATE)
    }

    /// Wall time over audio time (below 1 is faster than real time).
    pub fn rtf(&self) -> f64 {
        let a = self.audio_secs();
        if a > 0.0 {
            self.total_ms / 1000.0 / a
        } else {
            0.0
        }
    }
}

#[derive(Debug)]
struct RefVoice {
    speaker: Vec<f32>,
    wrapped_ids: Option<Vec<u32>>,
    /// Group-major `[16, frames]`.
    codes: Option<(Vec<u32>, usize)>,
    frames: Vec<Frame>,
    /// Streaming decoder state after the reference tail: `(priming frames, state)`.
    primed: Mutex<Option<(usize, DecoderStream)>>,
    /// Milliseconds the codec encoder took when this entry was built.
    encode_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RefKey {
    wav: PathBuf,
    text: Option<String>,
    codes: usize,
    speaker: Option<Vec<u32>>,
}

/// Resident Qwen3-TTS model set.
pub struct QwenTts {
    gguf: GgufFile,
    talker: Talker,
    predictor: CodePredictor,
    codec: CodecDecoder,
    codec_gguf: GgufFile,
    encoder: Option<CodecEncoder>,
    encode_precision: Precision,
    tok: Tokenizer,
    speaker: Option<SpeakerEncoder>,
    codec_specials: CodecSpecials,
    text_specials: TextSpecials,
    device: Device,
    cache: Option<KvCache>,
    /// Row width and flat f32 embeddings of the last prefill stored in `cache` (for KV prefix reuse).
    cached_prefix: (usize, Vec<f32>),
    refs: HashMap<RefKey, Arc<RefVoice>>,
}

impl std::fmt::Debug for QwenTts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QwenTts")
            .field("device", &self.device.location())
            .field("cached_refs", &self.refs.len())
            .finish_non_exhaustive()
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn make_device(kind: DeviceKind) -> Result<Device> {
    match kind {
        DeviceKind::Cpu => Ok(Device::Cpu),
        #[cfg(feature = "metal")]
        DeviceKind::Metal => Ok(Device::new_metal(0)?),
        #[cfg(not(feature = "metal"))]
        DeviceKind::Metal => Err(Error::Config(
            "built without the `metal` feature".to_owned(),
        )),
    }
}

impl QwenTts {
    /// Loads every model from `model_dir` (the two GGUFs of the model pack).
    pub fn load(model_dir: &Path, opts: &LoadOptions) -> Result<Self> {
        // Default: performance cores only. On big.LITTLE CPUs (Apple Silicon, Pixel Tensor) every
        // parallel matvec otherwise waits on the slow efficiency cores: the code predictor ran a
        // frame in 63 ms on 4 threads vs 145 ms on all 8 of an M-series Mac (2026-11-30).
        let n = opts.threads.unwrap_or_else(crate::cpu::performance_cores);
        // Err means the global pool already exists; keep it. Pin each worker to the
        // performance cluster on Android/Linux big.LITTLE SoCs (e.g. Google Tensor G4).
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .start_handler(|_| {
                let _ = crate::cpu::pin_current_thread_to_performance_cores();
            })
            .build_global();
        let _ = crate::cpu::pin_current_thread_to_performance_cores();
        let device = make_device(opts.device)?;
        let gguf = GgufFile::open(resolve_talker_gguf(model_dir))?;
        let cfg = TalkerConfig::from_gguf(&gguf)?;
        let talker = Talker::new(TalkerWeights::load(&gguf, &cfg, &device)?)?;
        let predictor = CodePredictor::new(CodePredictorWeights::load(&gguf, &cfg, &device)?)?;
        let codec_gguf = GgufFile::open(resolve_codec_gguf(model_dir))?;
        let codec = CodecDecoder::load(&codec_gguf)?;
        let tok = Tokenizer::from_gguf(&gguf)?;
        let speaker = SpeakerEncoder::load(&gguf)?;
        let codec_specials = codec_specials_from_gguf(&gguf)?;
        let text_specials = TextSpecials::from_gguf(&gguf)?;
        Ok(Self {
            gguf,
            talker,
            predictor,
            codec,
            codec_gguf,
            encoder: None,
            encode_precision: Precision::default(),
            tok,
            speaker,
            codec_specials,
            text_specials,
            device,
            cache: None,
            cached_prefix: (0, Vec::new()),
            refs: HashMap::new(),
        })
    }

    /// Whether the model pack carries a speaker encoder (needed for clones).
    pub fn has_speaker_encoder(&self) -> bool {
        self.speaker.is_some()
    }

    /// Sets the convolution arithmetic of the codec encoder (drops a loaded encoder and the
    /// cached references).
    pub fn set_encode_precision(&mut self, p: Precision) {
        if p != self.encode_precision {
            self.encode_precision = p;
            self.encoder = None;
            self.refs.clear();
        }
    }

    /// Drops every cached reference voice.
    pub fn clear_reference_cache(&mut self) {
        self.refs.clear();
        self.cached_prefix = (0, Vec::new());
    }

    /// A newly registered recording may reuse both a path and transcript.
    /// Keep all other speakers' decoder state hot.
    pub fn forget_recording(&mut self, path: &Path) {
        self.refs.retain(|key, _| key.wav != path);
    }

    /// Computes and caches the reference data of a clone voice. Returns the x-vector width.
    pub fn prepare_voice(&mut self, voice: &Voice) -> Result<usize> {
        match voice {
            Voice::Default => Ok(0),
            Voice::Clone { .. } => Ok(self.reference(voice)?.map_or(0, |(r, _)| r.speaker.len())),
        }
    }

    fn reference(&mut self, voice: &Voice) -> Result<Option<(Arc<RefVoice>, bool)>> {
        let Voice::Clone {
            ref_wav,
            ref_text,
            ref_codes,
            ref_speaker,
        } = voice
        else {
            return Ok(None);
        };
        let text = ref_text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        let key = RefKey {
            wav: ref_wav.clone(),
            text: text.clone(),
            codes: ref_codes.as_ref().map_or(0, Vec::len),
            speaker: ref_speaker
                .as_ref()
                .map(|v| v.iter().map(|x| x.to_bits()).collect()),
        };
        if let Some(r) = self.refs.get(&key) {
            return Ok(Some((Arc::clone(r), true)));
        }
        let speaker = match ref_speaker {
            Some(v) => v.clone(),
            None => {
                let enc = self.speaker.as_ref().ok_or_else(|| {
                    Error::Config(
                        "this model pack has no speaker encoder (clone unavailable)".into(),
                    )
                })?;
                enc.embed(&read_mono(ref_wav, SPEAKER_SAMPLE_RATE)?)?
            }
        };
        let wrapped_ids = match &text {
            Some(t) => Some(ref_prompt_ids(&self.tok, t)?),
            None => None,
        };
        let mut encode_ms = 0.0;
        let frames = match ref_codes {
            Some(c) => c.clone(),
            // ICL needs the reference frames: encode the clip (lazy-loads the encoder).
            None if text.is_some() => {
                let t_enc = Instant::now();
                if self.encoder.is_none() {
                    self.encoder =
                        Some(CodecEncoder::load(&self.codec_gguf, self.encode_precision)?);
                }
                let audio = read_mono(ref_wav, SAMPLE_RATE)?;
                let enc = self
                    .encoder
                    .as_ref()
                    .ok_or_else(|| Error::Config("codec encoder failed to load".into()))?;
                let frames = enc.encode(&audio)?;
                encode_ms = ms(t_enc);
                frames
            }
            None => Vec::new(),
        };
        let codes = if frames.is_empty() {
            None
        } else {
            let t = frames.len();
            let mut flat = vec![0u32; FRAME_CODES * t];
            for (ti, f) in frames.iter().enumerate() {
                for (g, c) in f.iter().enumerate() {
                    flat[g * t + ti] = *c;
                }
            }
            Some((flat, t))
        };
        let r = Arc::new(RefVoice {
            speaker,
            wrapped_ids,
            codes,
            frames,
            primed: Mutex::new(None),
            encode_ms,
        });
        self.refs.insert(key, Arc::clone(&r));
        Ok(Some((r, false)))
    }

    /// Prepares a clone voice (speaker x-vector and reference frames) without synthesizing,
    /// so it can be saved with [`crate::prep`]. `None` for the default voice.
    pub fn prepared_voice(&mut self, voice: &Voice) -> Result<Option<crate::prep::Prepared>> {
        Ok(self.reference(voice)?.map(|(r, _)| crate::prep::Prepared {
            speaker: r.speaker.clone(),
            frames: r.frames.clone(),
        }))
    }

    /// x-vector-only prefill: plain layout with the speaker row in the codec prefix
    /// (`prompt-builder.h`, `ref_spk_emb` without ICL).
    fn build_xvector_prefill(
        &self,
        prompt_ids: &[u32],
        language: Option<u32>,
        speaker: &[f32],
    ) -> Result<PrefillEmbeds> {
        let n = prompt_ids.len();
        if n <= 8 {
            return Err(Error::Config(format!("prompt too short ({n} ids)")));
        }
        let n_text = n - 8;
        let t = &self.talker;
        let hidden = t.config().hidden_size as usize;
        if speaker.len() != hidden {
            return Err(Error::Config(
                "speaker embedding has the wrong length".into(),
            ));
        }
        let ts = &self.text_specials;
        let special = t.project_text(&[ts.tts_bos_id, ts.tts_eos_id, ts.tts_pad_id])?;
        let (bos, eos, pad) = (
            special.narrow(0, 0, 1)?,
            special.narrow(0, 1, 1)?,
            special.narrow(0, 2, 1)?,
        );
        let codec_pad = t.codec_embed(&[self.codec_specials.pad_id])?;
        let codec_bos = t.codec_embed(&[self.codec_specials.bos_id])?;
        let slots = codec_left(
            &codec_prefill(&self.codec_specials, language, Some(CodecSlot::RefSpeaker)),
            &self.codec_specials,
        );
        let n_left = slots.len();
        let mut rows = Vec::with_capacity(n_left);
        for slot in &slots {
            rows.push(match slot {
                CodecSlot::Token(id) => t.codec_embed(&[*id])?,
                CodecSlot::RefSpeaker => Tensor::from_slice(speaker, (1, hidden), &self.device)?,
            });
        }
        let text_left = Tensor::cat(&[pad.repeat((n_left - 1, 1))?, bos], 0)?;
        let left = (Tensor::cat(&rows, 0)? + text_left)?;
        let role = t.project_text(&prompt_ids[0..3])?;
        let body = (t.project_text(&prompt_ids[3..3 + n_text])?
            + codec_pad.broadcast_as((n_text, hidden))?)?;
        let eos_row = (eos + &codec_pad)?;
        let final_row = (pad.clone() + &codec_bos)?;
        Ok(PrefillEmbeds {
            input_embed: Tensor::cat(&[role, left, body, eos_row, final_row], 0)?,
            tts_pad_embed: pad.clone(),
            trailing_text_hidden: pad,
        })
    }

    fn take_cache(&mut self, needed: usize) -> Result<KvCache> {
        if let Some(c) = self.cache.take() {
            if c.capacity() >= needed {
                return Ok(c);
            }
        }
        self.cached_prefix = (0, Vec::new());
        let cfg = self.talker.config();
        let cap = needed.div_ceil(512) * 512;
        KvCache::new(
            cfg.num_hidden_layers as usize,
            cfg.num_key_value_heads as usize,
            cfg.head_dim as usize,
            cap,
            &self.device,
        )
    }

    /// Synthesizes `text`, streaming audio into `sink` as frames complete. The sink returns
    /// `false` to cancel.
    pub fn synthesize(
        &mut self,
        text: &str,
        voice: &Voice,
        params: &SynthParams,
        mut sink: impl FnMut(AudioChunk) -> bool,
    ) -> Result<Stats> {
        let t_call = Instant::now();
        if text.trim().is_empty() {
            return Err(Error::Config("empty text".into()));
        }
        let lang = language_id(&self.gguf, &params.language)?;
        let prompt_ids = text_prompt_ids(&self.tok, text)?;

        let t_ref = Instant::now();
        let reference = self.reference(voice)?;
        let ref_ms = reference
            .as_ref()
            .filter(|(_, hit)| !hit)
            .map_or(0.0, |_| ms(t_ref));

        let t_prefill = Instant::now();
        let (prefill, mode, ref_tail) = match &reference {
            None => (
                self.talker.build_prefill(
                    &prompt_ids,
                    lang,
                    &self.codec_specials,
                    &self.text_specials,
                )?,
                Mode::Plain,
                Vec::new(),
            ),
            Some((r, _)) => match (&r.wrapped_ids, &r.codes) {
                (Some(ids), Some((codes, frames))) => (
                    self.talker.build_icl_prefill(
                        &prompt_ids,
                        &IclReference {
                            wrapped_ids: ids,
                            codes,
                            frames: *frames,
                            speaker: &r.speaker,
                        },
                        lang,
                        &self.codec_specials,
                        &self.text_specials,
                    )?,
                    Mode::Icl,
                    r.frames.clone(),
                ),
                _ => (
                    self.build_xvector_prefill(&prompt_ids, lang, &r.speaker)?,
                    Mode::XVector,
                    Vec::new(),
                ),
            },
        };

        let (t_ctx, hidden_w) = prefill.input_embed.dims2()?;
        let mut cache = self.take_cache(t_ctx + params.max_new + 1)?;
        let flat_embed = crate::nn::host_f32(&prefill.input_embed)?;
        // Reuse exact matching leading KV rows (the invariant role + speaker + ICL reference
        // prefix across consecutive verses of the same voice). Strictly causal -> bit-identical.
        let common = if self.cached_prefix.0 == hidden_w && hidden_w > 0 && !cache.is_empty() {
            let max_rows = (self.cached_prefix.1.len() / hidden_w)
                .min(cache.len())
                .min(t_ctx.saturating_sub(1));
            let mut n = 0;
            while n < max_rows {
                let lo = n * hidden_w;
                let hi = lo + hidden_w;
                if flat_embed[lo..hi] == self.cached_prefix.1[lo..hi] {
                    n += 1;
                } else {
                    break;
                }
            }
            n
        } else {
            0
        };
        let (mut hidden_t, mut logits_t) = if common > 0 {
            cache.truncate(common)?;
            let suffix = prefill.input_embed.narrow(0, common, t_ctx - common)?;
            self.talker.prefill_from(&suffix, common, &mut cache)?
        } else {
            cache.reset();
            self.talker.prefill(&prefill.input_embed, &mut cache)?
        };
        self.cached_prefix = (hidden_w, flat_embed);
        let prefill_ms = ms(t_prefill);

        let talker_params = TalkerParams {
            temperature: params.temperature,
            top_k: params.top_k,
            top_p: params.top_p,
            repetition_penalty: params.repetition_penalty,
        };
        let sub = SubParams {
            temperature: params.sub_temperature,
            top_k: params.sub_top_k,
            top_p: params.sub_top_p,
        };
        let eos = self.codec_specials.eos_id as usize;
        let sliding = self.codec.config().sliding_window as usize;
        let left_ctx = params.left_context.unwrap_or(2 * sliding);
        let seed_n = ref_tail.len().min(left_ctx);
        let t_prime = Instant::now();
        let mut stream = self.codec.new_stream();
        let mut primed_fresh = false;
        if let Some((r, _)) = &reference {
            if seed_n > 0 {
                let mut slot = r
                    .primed
                    .lock()
                    .map_err(|_| Error::Config("primed-state lock poisoned".into()))?;
                match slot.as_ref() {
                    Some((n, st)) if *n == seed_n => stream = st.clone(),
                    _ => {
                        self.codec
                            .prime_stream(&mut stream, &ref_tail[ref_tail.len() - seed_n..])?;
                        *slot = Some((seed_n, stream.clone()));
                        primed_fresh = true;
                    }
                }
            }
        }
        let prime_ms = if primed_fresh { ms(t_prime) } else { 0.0 };
        let encode_ms = match &reference {
            Some((r, false)) => r.encode_ms,
            _ => 0.0,
        };
        let ref_ms = ref_ms + prime_ms;
        let mut pending: Vec<Frame> = Vec::new();

        let mut stats = Stats {
            mode,
            stop: Stop::MaxNew,
            frames: 0,
            samples: 0,
            chunks: 0,
            codes: Vec::new(),
            ref_ms,
            encode_ms,
            prime_ms,
            prefill_ms,
            talker_ms: 0.0,
            predictor_ms: 0.0,
            codec_ms: 0.0,
            first_audio_ms: 0.0,
            total_ms: 0.0,
        };
        let mut history: Vec<i32> = Vec::new();
        let mut next_flush = params.first_chunk_frames.max(1);
        let mut chunk_n = params.chunk_frames.max(1);
        let mut cancelled = false;
        let mut codec_err: Option<Error> = None;

        // Overlap Talker+Predictor (CPU NEON) with CodecDecoder (Apple AMX / parallel worker)
        // on a scoped consumer thread. Audio order and DecoderStream state are 100% identical
        // to the sequential path; sink callbacks stay on the caller thread.
        let codec_ref = &self.codec;
        let talker_ref = &mut self.talker;
        let predictor_ref = &mut self.predictor;

        std::thread::scope(|scope| {
            let (tx_codes, rx_codes) = mpsc::sync_channel::<Vec<Frame>>(2);
            let (tx_wav, rx_wav) = mpsc::channel::<Result<(Vec<f32>, f64)>>();

            scope.spawn(move || {
                crate::cpu::pin_current_thread_to_performance_cores();
                let mut stream = stream;
                while let Ok(batch) = rx_codes.recv() {
                    let t_codec = Instant::now();
                    let res = codec_ref
                        .decode_step(&mut stream, &batch)
                        .map(|wav| (wav, ms(t_codec)));
                    if tx_wav.send(res).is_err() {
                        break;
                    }
                }
            });

            let mut drain_ready = |stats: &mut Stats,
                                   cancelled: &mut bool,
                                   codec_err: &mut Option<Error>,
                                   block: bool| {
                loop {
                    let item = if block {
                        rx_wav.recv().ok()
                    } else {
                        rx_wav.try_recv().ok()
                    };
                    let Some(res) = item else {
                        break;
                    };
                    match res {
                        Ok((wav, c_ms)) => {
                            stats.codec_ms += c_ms;
                            if !*cancelled && !wav.is_empty() {
                                if stats.chunks == 0 {
                                    stats.first_audio_ms = ms(t_call);
                                }
                                stats.chunks += 1;
                                stats.samples += wav.len();
                                if !sink(AudioChunk {
                                    samples: wav,
                                    sample_rate: SAMPLE_RATE,
                                }) {
                                    *cancelled = true;
                                }
                            }
                        }
                        Err(e) => {
                            if codec_err.is_none() {
                                *codec_err = Some(e);
                            }
                            *cancelled = true;
                            break;
                        }
                    }
                }
            };

            let gen_res: Result<()> = (|| {
                for step in 0..params.max_new {
                    drain_ready(&mut stats, &mut cancelled, &mut codec_err, false);
                    if cancelled {
                        break;
                    }
                    let t_talk = Instant::now();
                    if step > 0 {
                        let frame = stats.codes[step - 1];
                        let ctx = OverlayCtx::from_prefill(talker_ref, &prefill);
                        let embed = next_input_embedding(&frame, step - 1, &ctx)?;
                        let (h, lg) = talker_ref.decode_step(&embed, &mut cache)?;
                        hidden_t = h;
                        logits_t = lg;
                    }
                    let mut logits: Vec<f32> = logits_t.to_vec1()?;
                    let vocab = logits.len();
                    apply_suppress(
                        &mut logits,
                        vocab.saturating_sub(SUPPRESS_TAIL) as i64,
                        vocab as i64,
                        Some(eos),
                    );
                    let subseq = c0_subseq(step, FRAME_CODES);
                    let c0 =
                        sample_top_k_p(&mut logits, &talker_params, &history, params.seed, subseq)
                            .token;
                    let hidden: Vec<f32> = hidden_t
                        .narrow(0, hidden_t.dim(0)? - 1, 1)?
                        .flatten_all()?
                        .to_vec1()?;
                    stats.talker_ms += ms(t_talk);
                    if c0 == eos {
                        stats.stop = Stop::Eos;
                        break;
                    }
                    let c0 = u32::try_from(c0).map_err(|_| Error::Config("c0 overflow".into()))?;

                    let t_pred = Instant::now();
                    let acoustic: [u32; ACOUSTIC_GROUPS] = predictor_ref.predict_frame(
                        &hidden,
                        c0,
                        &sub,
                        params.seed,
                        subseq,
                        None,
                    )?;
                    stats.predictor_ms += ms(t_pred);

                    let mut frame: Frame = [0; FRAME_CODES];
                    frame[0] = c0;
                    frame[1..].copy_from_slice(&acoustic);
                    history.push(c0 as i32);
                    stats.codes.push(frame);
                    pending.push(frame);
                    stats.frames += 1;

                    if stats.frames >= next_flush {
                        let batch = std::mem::take(&mut pending);
                        if tx_codes.send(batch).is_err() {
                            break;
                        }
                        next_flush = stats.frames + chunk_n;
                        chunk_n = (chunk_n * 2).min(params.max_chunk_frames.max(1));
                    }
                    drain_ready(&mut stats, &mut cancelled, &mut codec_err, false);
                    if cancelled {
                        break;
                    }
                }
                Ok(())
            })();

            if let Err(e) = gen_res {
                if codec_err.is_none() {
                    codec_err = Some(e);
                }
                cancelled = true;
            } else if !cancelled && !pending.is_empty() {
                let _ = tx_codes.send(std::mem::take(&mut pending));
            }
            // Close the channel so the codec thread finishes its final batch and exits.
            drop(tx_codes);
            drain_ready(&mut stats, &mut cancelled, &mut codec_err, true);
        });

        self.cache = Some(cache);
        if let Some(e) = codec_err {
            return Err(e);
        }
        if cancelled {
            stats.stop = Stop::Cancelled;
        }
        stats.total_ms = ms(t_call);
        Ok(stats)
    }
}

/// Reads the dumper-format `ref-codes.bin` (`[16, T]`, codebook-major) as frames.
pub fn read_ref_codes_bin(path: &Path) -> Result<Vec<Frame>> {
    let b = std::fs::read(path)?;
    let bad = || Error::Config("malformed ref-codes file".into());
    let i32_at = |o: usize| -> Result<usize> {
        let s = b.get(o..o + 4).ok_or_else(bad)?;
        usize::try_from(i32::from_le_bytes([s[0], s[1], s[2], s[3]])).map_err(|_| bad())
    };
    if i32_at(0)? != 2 || i32_at(4)? != FRAME_CODES {
        return Err(bad());
    }
    let t = i32_at(8)?;
    let data = b.get(12..12 + FRAME_CODES * t * 4).ok_or_else(bad)?;
    let val = |i: usize| {
        f32::from_le_bytes([
            data[4 * i],
            data[4 * i + 1],
            data[4 * i + 2],
            data[4 * i + 3],
        ])
    };
    Ok((0..t)
        .map(|ti| {
            let mut f = [0u32; FRAME_CODES];
            for (g, dst) in f.iter_mut().enumerate() {
                *dst = val(g * t + ti) as u32;
            }
            f
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn defaults_match_oracle_chain() {
        let p = SynthParams::default();
        assert_eq!((p.temperature, p.top_k, p.top_p), (0.9, 50, 1.0));
        assert_eq!(p.repetition_penalty, 1.05);
    }

    #[test]
    fn stats_rtf_handles_empty() {
        let s = Stats {
            mode: Mode::Plain,
            stop: Stop::Eos,
            frames: 0,
            samples: 0,
            chunks: 0,
            codes: vec![],
            ref_ms: 0.0,
            encode_ms: 0.0,
            prime_ms: 0.0,
            prefill_ms: 0.0,
            talker_ms: 0.0,
            predictor_ms: 0.0,
            codec_ms: 0.0,
            first_audio_ms: 0.0,
            total_ms: 5.0,
        };
        assert_eq!(s.rtf(), 0.0);
    }

    #[test]
    fn ref_codes_bin_rejects_garbage() {
        let dir = tempdir_path();
        std::fs::write(&dir, [1, 2, 3]).unwrap();
        assert!(read_ref_codes_bin(&dir).is_err());
        let _ = std::fs::remove_file(&dir);
    }

    fn tempdir_path() -> PathBuf {
        std::env::temp_dir().join(format!("qwen-refcodes-{}.bin", std::process::id()))
    }

    #[test]
    fn metal_without_feature_is_an_error() {
        #[cfg(not(feature = "metal"))]
        assert!(make_device(DeviceKind::Metal).is_err());
    }
}
