//! Pure-Rust Whisper Automatic Speech Recognition (ASR) engine built on `candle-core`.
//!
//! Modules:
//! - [`mel`]: Whisper 16 kHz log-mel spectrogram (80 & 128 bins) and 24 kHz -> 16 kHz resampler
//! - [`vad`]: Energy + ZCR Voice Activity Detection chunker (`<= 30 s` speech chunks)
//! - [`dtw`]: Dynamic Time Warping alignment over cross-attention weights for word timestamps
//! - [`decode`]: Greedy and beam-search decoding, timestamp tokens, suppression, quality heuristics
//! - [`model`]: Pure-candle Whisper audio encoder + text decoder with KV cache & GGUF loader

pub mod decode;
pub mod dtw;
pub mod mel;
pub mod model;
pub mod vad;

use std::path::Path;

use candle_core::{Device, IndexOp, Tensor};
use serde::{Deserialize, Serialize};

pub use decode::{DecodeOptions, DecodedSequence, SpecialTokens, SuppressionMask};
pub use dtw::{snap_to_word_boundaries, WordTimestamp, WHISPER_FRAME_DURATION_S};
pub use mel::{
    pad_or_trim, resample_24k_to_16k, resample_audio, MelConfig, MelExtractor, MelSpectrogram,
    WHISPER_CHUNK_SAMPLES, WHISPER_HOP_LENGTH, WHISPER_N_FFT, WHISPER_N_FRAMES,
    WHISPER_SAMPLE_RATE,
};
pub use model::{DecoderKvCache, DecoderOutput, WhisperConfig, WhisperModel};
pub use vad::{detect_speech_chunks, SpeechChunk, VadConfig};

/// Errors returned by `metanoia-asr`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("candle: {0}")]
    Candle(#[from] candle_core::Error),
    #[error("config: {0}")]
    Config(String),
    #[error("audio: {0}")]
    Audio(String),
    #[error("dtw: {0}")]
    Dtw(String),
    #[error("decode: {0}")]
    Decode(String),
    #[error("model: {0}")]
    Model(String),
    #[error("gguf: missing tensor '{0}'")]
    MissingTensor(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A single transcribed segment with timestamps and optional word-level timings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
    pub words: Vec<WordTimestamp>,
    pub avg_logprob: f32,
    pub no_speech_prob: f32,
}

/// Complete ASR transcription output.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub text: String,
    pub segments: Vec<TranscriptSegment>,
    pub words: Vec<WordTimestamp>,
}

/// Incremental update emitted during [`AsrEngine::transcribe_streaming`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartialTranscript {
    pub chunk_index: usize,
    pub total_chunks: usize,
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
    pub is_final: bool,
}

/// High-level options for [`AsrEngine::transcribe`] and [`AsrEngine::transcribe_streaming`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeOptions {
    pub decode: DecodeOptions,
    pub vad: VadConfig,
    /// When `true`, split audio with Energy+ZCR VAD before encoding; when `false`,
    /// process the whole clip directly in <= 30 s windows.
    pub use_vad: bool,
    /// When `true`, capture cross-attention weights and compute DTW word timestamps.
    pub word_timestamps: bool,
    /// Optional ISO-639-1 language code hint (e.g. `"en"`, `"el"`).
    pub language: Option<String>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            decode: DecodeOptions::default(),
            vad: VadConfig::default(),
            use_vad: true,
            word_timestamps: true,
            language: None,
        }
    }
}

/// Token-ID to string vocabulary used to detokenize Whisper outputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vocab {
    tokens: Vec<String>,
}

impl Vocab {
    /// Builds a vocabulary from an explicit list of token strings indexed by token ID.
    pub fn from_tokens(tokens: Vec<String>) -> Self {
        Self { tokens }
    }

    /// Builds a deterministic readable vocabulary for synthetic tests (`vocab_size` entries).
    pub fn synthetic(vocab_size: usize) -> Self {
        const SAMPLE_WORDS: &[&str] = &[
            " the",
            " in",
            " beginning",
            " was",
            " word",
            " and",
            " light",
            " life",
            " grace",
            " truth",
            " peace",
            " spirit",
            " heaven",
            " earth",
            " voice",
            " song",
            " psalm",
            " mercy",
            " faith",
            " hope",
            " love",
            " wisdom",
            " glory",
            "amen",
        ];
        let mut tokens = Vec::with_capacity(vocab_size);
        for i in 0..vocab_size {
            if let Some(&word) = SAMPLE_WORDS.get(i) {
                tokens.push(word.to_string());
            } else {
                tokens.push(format!(" w{i}"));
            }
        }
        Self { tokens }
    }

    /// Returns the string piece for `id`, or `""` if out of bounds.
    pub fn piece(&self, id: u32) -> &str {
        self.tokens.get(id as usize).map_or("", |s| s.as_str())
    }

    /// Decodes a sequence of non-special token IDs into trimmed text.
    pub fn decode_tokens(&self, ids: &[u32], special: &SpecialTokens) -> String {
        let mut out = String::new();
        for &id in ids {
            if id == special.eot
                || id == special.sot
                || id == special.transcribe
                || id == special.translate
                || id == special.no_speech
                || id == special.no_timestamps
                || decode::is_timestamp_token(id, special)
            {
                continue;
            }
            out.push_str(self.piece(id));
        }
        out.trim().to_string()
    }

    /// Groups non-special token IDs into word spans `(word, relative_token_indices, mean_prob)`
    /// for DTW word alignment.
    pub fn group_words(
        &self,
        ids: &[u32],
        probs: &[f32],
        special: &SpecialTokens,
    ) -> Vec<(String, Vec<usize>, f32)> {
        let mut words: Vec<(String, Vec<usize>, Vec<f32>)> = Vec::new();
        for (idx, &id) in ids.iter().enumerate() {
            if id == special.eot
                || id == special.sot
                || id == special.transcribe
                || id == special.translate
                || id == special.no_speech
                || id == special.no_timestamps
                || decode::is_timestamp_token(id, special)
            {
                continue;
            }
            let piece = self.piece(id);
            if piece.is_empty() {
                continue;
            }
            let prob = probs.get(idx).copied().unwrap_or(1.0);
            let starts_new =
                piece.starts_with(' ') || piece.starts_with('\u{0120}') || words.is_empty();
            let clean = piece.trim_start_matches([' ', '\u{0120}']);
            if clean.is_empty() {
                continue;
            }
            if starts_new {
                words.push((clean.to_string(), vec![idx], vec![prob]));
            } else if let Some(last) = words.last_mut() {
                last.0.push_str(clean);
                last.1.push(idx);
                last.2.push(prob);
            }
        }
        words
            .into_iter()
            .map(|(w, idxs, ps)| {
                let mean_p = if ps.is_empty() {
                    1.0
                } else {
                    ps.iter().sum::<f32>() / ps.len() as f32
                };
                (w, idxs, mean_p)
            })
            .collect()
    }
}

/// Engine-agnostic Automatic Speech Recognition trait.
pub trait AsrEngine: Send + Sync {
    /// Transcribes 16 kHz mono f32 audio into a [`Transcript`].
    fn transcribe(&self, audio_16k: &[f32], opts: &TranscribeOptions) -> Result<Transcript>;

    /// Transcribes 16 kHz mono f32 audio, invoking `on_partial` after each speech chunk.
    fn transcribe_streaming(
        &self,
        audio_16k: &[f32],
        opts: &TranscribeOptions,
        on_partial: &mut dyn FnMut(PartialTranscript),
    ) -> Result<Transcript>;
}

/// Pure-Rust Whisper ASR engine implementing [`AsrEngine`].
#[derive(Debug, Clone)]
pub struct WhisperAsr {
    pub model: WhisperModel,
    pub mel: MelExtractor,
    pub vocab: Vocab,
    pub special: SpecialTokens,
}

impl WhisperAsr {
    /// Loads a Whisper ASR engine from a GGUF file on `device`.
    pub fn from_gguf(path: impl AsRef<Path>, device: &Device) -> Result<Self> {
        let model = WhisperModel::from_gguf(path, device)?;
        let mel_cfg = if model.config.n_mels == 128 {
            MelConfig::whisper_128()
        } else {
            MelConfig::whisper_80()
        };
        let mel = MelExtractor::new(mel_cfg)?;
        let vocab = match &model.gguf_tokens {
            Some(toks) => Vocab::from_tokens(toks.clone()),
            None => Vocab::synthetic(model.config.n_vocab),
        };
        let special = if model.config.n_vocab >= 51_865 {
            SpecialTokens::whisper_multilingual()
        } else {
            SpecialTokens::synthetic(model.config.n_vocab)
        };
        Ok(Self {
            model,
            mel,
            vocab,
            special,
        })
    }

    /// Builds a deterministic synthetic [`WhisperAsr`] engine for offline tests.
    pub fn synthetic(config: WhisperConfig, device: &Device) -> Result<Self> {
        let model = WhisperModel::synthetic(config, device)?;
        let mel_cfg = MelConfig {
            n_mels: config.n_mels,
            ..MelConfig::whisper_80()
        };
        let mel = MelExtractor::new(mel_cfg)?;
        let vocab = Vocab::synthetic(config.n_vocab);
        let special = SpecialTokens::synthetic(config.n_vocab);
        Ok(Self {
            model,
            mel,
            vocab,
            special,
        })
    }

    fn chunk_audio(&self, audio_16k: &[f32], opts: &TranscribeOptions) -> Vec<SpeechChunk> {
        if audio_16k.is_empty() {
            return Vec::new();
        }
        if opts.use_vad {
            return detect_speech_chunks(audio_16k, &opts.vad);
        }
        let max_samples = ((opts.vad.max_chunk_s * WHISPER_SAMPLE_RATE as f64).floor() as usize)
            .max(WHISPER_HOP_LENGTH);
        let mut chunks = Vec::new();
        let mut start = 0;
        while start < audio_16k.len() {
            let end = (start + max_samples).min(audio_16k.len());
            let slice = &audio_16k[start..end];
            chunks.push(SpeechChunk {
                start_sample: start,
                end_sample: end,
                start_s: start as f64 / WHISPER_SAMPLE_RATE as f64,
                end_s: end as f64 / WHISPER_SAMPLE_RATE as f64,
                samples: slice.to_vec(),
                avg_energy: vad::frame_energy(slice),
                avg_zcr: vad::frame_zcr(slice),
            });
            start = end;
        }
        chunks
    }

    fn transcribe_chunk(
        &self,
        chunk: &SpeechChunk,
        opts: &TranscribeOptions,
    ) -> Result<(TranscriptSegment, Vec<WordTimestamp>)> {
        // Limit mel frames to fit the model's audio context (`2 * n_audio_ctx` mel frames).
        let max_mel_samples = self.model.config.n_audio_ctx * 2 * self.mel.config.hop_length;
        let audio_slice = if chunk.samples.len() > max_mel_samples {
            &chunk.samples[..max_mel_samples]
        } else {
            &chunk.samples[..]
        };

        let mel_spec = self.mel.extract(audio_slice)?;
        let mel_tensor = mel_spec.to_tensor(&self.model.device)?;
        let encoder_out = self.model.encode(&mel_tensor)?;
        let enc_frames = encoder_out.dim(1)?;

        let prompt = self
            .special
            .default_prompt(!opts.decode.suppression.suppress_timestamps);

        let mut captured_attn_rows: Vec<Vec<f32>> = Vec::new();

        let decoded = if opts.decode.beam_size <= 1 {
            // Fast path: incremental KV cache + per-step cross-attention capture.
            let mut kv_cache = self.model.new_kv_cache();
            let mut processed_len = 0usize;
            decode::greedy_decode(&prompt, &opts.decode, &self.special, |history| {
                let new_tokens = &history[processed_len..];
                let tok_tensor =
                    Tensor::from_slice(new_tokens, (1, new_tokens.len()), &self.model.device)?;
                let out = self.model.decode(
                    &tok_tensor,
                    &encoder_out,
                    &mut kv_cache,
                    opts.word_timestamps,
                )?;
                processed_len = history.len();

                if opts.word_timestamps && !out.cross_attentions.is_empty() {
                    let row = average_last_step_cross_attn(&out.cross_attentions, enc_frames)?;
                    captured_attn_rows.push(row);
                }

                let seq_len = out.logits.dim(1)?;
                let last_logits = out.logits.i((0, seq_len - 1))?.to_vec1::<f32>()?;
                Ok(last_logits)
            })?
        } else {
            decode::beam_search_decode(&prompt, &opts.decode, &self.special, |history| {
                let mut kv_cache = self.model.new_kv_cache();
                let tok_tensor =
                    Tensor::from_slice(history, (1, history.len()), &self.model.device)?;
                let out = self
                    .model
                    .decode(&tok_tensor, &encoder_out, &mut kv_cache, false)?;
                let seq_len = out.logits.dim(1)?;
                let last_logits = out.logits.i((0, seq_len - 1))?.to_vec1::<f32>()?;
                Ok(last_logits)
            })?
        };

        let text = self.vocab.decode_tokens(&decoded.tokens, &self.special);
        let word_groups =
            self.vocab
                .group_words(&decoded.tokens, &decoded.token_probs, &self.special);

        let words = if opts.word_timestamps && !word_groups.is_empty() && enc_frames > 0 {
            let n_toks = decoded.tokens.len();
            let flat_attn = if captured_attn_rows.len() >= n_toks && n_toks > 0 {
                let mut flat = Vec::with_capacity(n_toks * enc_frames);
                for row in captured_attn_rows.iter().take(n_toks) {
                    flat.extend_from_slice(row);
                }
                flat
            } else {
                // Re-run a single teacher-forced pass with cross-attention capture (e.g. after beam search).
                let mut full_seq = prompt.clone();
                full_seq.extend_from_slice(&decoded.tokens);
                let mut kv_cache = self.model.new_kv_cache();
                let tok_tensor =
                    Tensor::from_slice(&full_seq, (1, full_seq.len()), &self.model.device)?;
                let out = self
                    .model
                    .decode(&tok_tensor, &encoder_out, &mut kv_cache, true)?;
                average_sequence_cross_attn(
                    &out.cross_attentions,
                    prompt.len(),
                    n_toks,
                    enc_frames,
                )?
            };

            dtw::align_words_from_attention(
                &word_groups,
                &flat_attn,
                n_toks,
                enc_frames,
                WHISPER_FRAME_DURATION_S,
                chunk.start_s,
            )?
        } else {
            Vec::new()
        };

        let seg = TranscriptSegment {
            start_s: chunk.start_s,
            end_s: chunk.end_s,
            text,
            words: words.clone(),
            avg_logprob: decoded.avg_logprob,
            no_speech_prob: decoded.no_speech_prob,
        };
        Ok((seg, words))
    }
}

impl AsrEngine for WhisperAsr {
    fn transcribe(&self, audio_16k: &[f32], opts: &TranscribeOptions) -> Result<Transcript> {
        let mut noop = |_partial: PartialTranscript| {};
        self.transcribe_streaming(audio_16k, opts, &mut noop)
    }

    fn transcribe_streaming(
        &self,
        audio_16k: &[f32],
        opts: &TranscribeOptions,
        on_partial: &mut dyn FnMut(PartialTranscript),
    ) -> Result<Transcript> {
        let chunks = self.chunk_audio(audio_16k, opts);
        let total_chunks = chunks.len();
        let mut segments = Vec::with_capacity(total_chunks);
        let mut all_words = Vec::new();
        let mut full_text = String::new();

        for (idx, chunk) in chunks.iter().enumerate() {
            let (seg, words) = self.transcribe_chunk(chunk, opts)?;
            if !seg.text.is_empty() {
                if !full_text.is_empty() {
                    full_text.push(' ');
                }
                full_text.push_str(&seg.text);
            }
            on_partial(PartialTranscript {
                chunk_index: idx,
                total_chunks,
                start_s: seg.start_s,
                end_s: seg.end_s,
                text: seg.text.clone(),
                is_final: idx + 1 == total_chunks,
            });
            all_words.extend(words);
            segments.push(seg);
        }

        Ok(Transcript {
            text: full_text,
            segments,
            words: all_words,
        })
    }
}

fn average_last_step_cross_attn(layer_attns: &[Tensor], enc_frames: usize) -> Result<Vec<f32>> {
    let mut acc = vec![0.0f32; enc_frames];
    let mut count = 0usize;
    for attn in layer_attns {
        // attn shape: [1, n_head, q_len, enc_frames]
        let (_, n_head, q_len, frames) = attn.dims4()?;
        if frames != enc_frames || q_len == 0 {
            continue;
        }
        let last = attn.i((0, .., q_len - 1, ..))?.to_vec2::<f32>()?;
        for head_row in last.iter().take(n_head) {
            for (dst, &src) in acc.iter_mut().zip(head_row.iter()) {
                *dst += src;
            }
            count += 1;
        }
    }
    if count > 0 {
        let inv = 1.0 / count as f32;
        for v in &mut acc {
            *v *= inv;
        }
    }
    Ok(acc)
}

fn average_sequence_cross_attn(
    layer_attns: &[Tensor],
    offset: usize,
    n_toks: usize,
    enc_frames: usize,
) -> Result<Vec<f32>> {
    let mut acc = vec![0.0f32; n_toks * enc_frames];
    let mut count = 0usize;
    for attn in layer_attns {
        let (_, n_head, q_len, frames) = attn.dims4()?;
        if frames != enc_frames || offset + n_toks > q_len {
            continue;
        }
        for h in 0..n_head {
            let slice = attn
                .i((0, h, offset..offset + n_toks, ..))?
                .to_vec2::<f32>()?;
            for (t, row) in slice.iter().enumerate() {
                let dst = &mut acc[t * enc_frames..(t + 1) * enc_frames];
                for (d, &s) in dst.iter_mut().zip(row.iter()) {
                    *d += s;
                }
            }
            count += 1;
        }
    }
    if count > 0 {
        let inv = 1.0 / count as f32;
        for v in &mut acc {
            *v *= inv;
        }
    }
    Ok(acc)
}

/// Computes Word Error Rate (WER) between `reference` and `hypothesis`.
///
/// Both strings are normalized by lowercasing, replacing ASCII punctuation with spaces,
/// and splitting on whitespace. Returns `edits / ref_words.len()`:
/// - `0.0` when both normalized strings are empty or identical
/// - `1.0` when `reference` is empty and `hypothesis` is non-empty.
pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let ref_words = normalize_words(reference);
    let hyp_words = normalize_words(hypothesis);

    if ref_words.is_empty() {
        return if hyp_words.is_empty() { 0.0 } else { 1.0 };
    }

    let n = ref_words.len();
    let m = hyp_words.len();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];

    for i in 1..=n {
        curr[0] = i;
        for j in 1..=m {
            let cost = usize::from(ref_words[i - 1] != hyp_words[j - 1]);
            let del = prev[j] + 1;
            let ins = curr[j - 1] + 1;
            let sub = prev[j - 1] + cost;
            curr[j] = del.min(ins).min(sub);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[m] as f64 / n as f64
}

fn normalize_words(s: &str) -> Vec<String> {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '\'' {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    cleaned.split_whitespace().map(str::to_string).collect()
}
