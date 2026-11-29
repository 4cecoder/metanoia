//! Whisper token decoding: greedy and beam search, timestamp token parsing,
//! suppression masks, and no-speech / compression-ratio quality heuristics.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Timestamp resolution in seconds per Whisper timestamp token (20 ms).
pub const TIMESTAMP_RESOLUTION_S: f64 = 0.02;

/// Special Whisper vocabulary token IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialTokens {
    pub vocab_size: usize,
    pub sot: u32,
    pub eot: u32,
    pub translate: u32,
    pub transcribe: u32,
    pub no_timestamps: u32,
    pub no_speech: u32,
    pub timestamp_begin: u32,
    pub timestamp_end: u32,
    pub blank_token: Option<u32>,
}

impl SpecialTokens {
    /// Standard multilingual Whisper v1/v2 special token IDs (`vocab_size = 51865`).
    pub const fn whisper_multilingual() -> Self {
        Self {
            vocab_size: 51_865,
            eot: 50_257,
            sot: 50_258,
            translate: 50_358,
            transcribe: 50_359,
            no_speech: 50_362,
            no_timestamps: 50_363,
            timestamp_begin: 50_364,
            timestamp_end: 51_864,
            blank_token: Some(220),
        }
    }

    /// Compact special token IDs for small synthetic test vocabularies (`vocab_size >= 64`).
    pub const fn synthetic(vocab_size: usize) -> Self {
        let ts_end = if vocab_size > 1 {
            (vocab_size - 1) as u32
        } else {
            0
        };
        let ts_begin = ts_end.saturating_sub(15);
        Self {
            vocab_size,
            eot: ts_begin.saturating_sub(6),
            sot: ts_begin.saturating_sub(5),
            translate: ts_begin.saturating_sub(4),
            transcribe: ts_begin.saturating_sub(3),
            no_speech: ts_begin.saturating_sub(2),
            no_timestamps: ts_begin.saturating_sub(1),
            timestamp_begin: ts_begin,
            timestamp_end: ts_end,
            blank_token: None,
        }
    }

    /// Returns the default prompt prefix `[sot, transcribe]` (or with `no_timestamps`).
    pub fn default_prompt(&self, with_timestamps: bool) -> Vec<u32> {
        if with_timestamps {
            vec![self.sot, self.transcribe]
        } else {
            vec![self.sot, self.transcribe, self.no_timestamps]
        }
    }
}

impl Default for SpecialTokens {
    fn default() -> Self {
        Self::whisper_multilingual()
    }
}

/// Returns `true` if `token` is a Whisper timestamp token.
pub const fn is_timestamp_token(token: u32, special: &SpecialTokens) -> bool {
    token >= special.timestamp_begin && token <= special.timestamp_end
}

/// Converts a Whisper timestamp token to seconds, or `None` if not a timestamp token.
pub fn timestamp_to_seconds(token: u32, special: &SpecialTokens) -> Option<f64> {
    if is_timestamp_token(token, special) {
        Some((token - special.timestamp_begin) as f64 * TIMESTAMP_RESOLUTION_S)
    } else {
        None
    }
}

/// Converts seconds to the nearest Whisper timestamp token, clamped to `[timestamp_begin, timestamp_end]`.
pub fn seconds_to_timestamp_token(seconds: f64, special: &SpecialTokens) -> u32 {
    let max_idx = special
        .timestamp_end
        .saturating_sub(special.timestamp_begin);
    let idx = (seconds.max(0.0) / TIMESTAMP_RESOLUTION_S).round() as u32;
    special.timestamp_begin + idx.min(max_idx)
}

/// Logit suppression rules applied before token selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuppressionMask {
    /// Explicit token IDs to suppress at every decoding step.
    pub suppress_tokens: Vec<u32>,
    /// Suppress blank/EOT at the very first generated token (step 0).
    pub suppress_blank: bool,
    /// Suppress all timestamp tokens.
    pub suppress_timestamps: bool,
    /// Optional maximum timestamp index allowed at step 0 (e.g. 50 -> 1.00 s).
    pub max_initial_timestamp_index: Option<u32>,
}

impl Default for SuppressionMask {
    fn default() -> Self {
        Self {
            suppress_tokens: Vec::new(),
            suppress_blank: true,
            suppress_timestamps: false,
            max_initial_timestamp_index: Some(50),
        }
    }
}

/// Applies Whisper suppression and timestamp-monotonicity rules to `logits` in place.
pub fn apply_suppression_mask(
    logits: &mut [f32],
    step: usize,
    generated: &[u32],
    mask: &SuppressionMask,
    special: &SpecialTokens,
) {
    let vocab = logits.len();
    for &tok in &mask.suppress_tokens {
        if (tok as usize) < vocab {
            logits[tok as usize] = f32::NEG_INFINITY;
        }
    }

    // Never re-emit prompt control tokens during generation.
    for tok in [
        special.sot,
        special.translate,
        special.transcribe,
        special.no_speech,
        special.no_timestamps,
    ] {
        if (tok as usize) < vocab {
            logits[tok as usize] = f32::NEG_INFINITY;
        }
    }

    if mask.suppress_blank && step == 0 {
        if (special.eot as usize) < vocab {
            logits[special.eot as usize] = f32::NEG_INFINITY;
        }
        if let Some(blank) = special.blank_token {
            if (blank as usize) < vocab {
                logits[blank as usize] = f32::NEG_INFINITY;
            }
        }
    }

    let ts_lo = (special.timestamp_begin as usize).min(vocab);
    let ts_hi = ((special.timestamp_end as usize) + 1).min(vocab);

    if mask.suppress_timestamps {
        for logit in &mut logits[ts_lo..ts_hi] {
            *logit = f32::NEG_INFINITY;
        }
        return;
    }

    // Enforce max initial timestamp at step 0.
    if step == 0 {
        if let Some(max_idx) = mask.max_initial_timestamp_index {
            let cut = ((special.timestamp_begin + max_idx) as usize + 1).min(ts_hi);
            if cut < ts_hi {
                for logit in &mut logits[cut..ts_hi] {
                    *logit = f32::NEG_INFINITY;
                }
            }
        }
    }

    // Enforce monotonic timestamps: any new timestamp must be >= the last emitted timestamp.
    if let Some(last_ts) = generated
        .iter()
        .rev()
        .copied()
        .find(|&t| is_timestamp_token(t, special))
    {
        let end_suppress = (last_ts as usize).min(ts_hi);
        if ts_lo < end_suppress {
            for logit in &mut logits[ts_lo..end_suppress] {
                *logit = f32::NEG_INFINITY;
            }
        }
    }
}

/// Decoding options shared by greedy and beam-search decoding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodeOptions {
    /// Number of beams (`1` = greedy decoding, `> 1` = beam search).
    pub beam_size: usize,
    /// Beam-search patience multiplier (finished hypotheses kept before stopping).
    pub patience: f32,
    /// Length penalty exponent (`length^length_penalty` denominator).
    pub length_penalty: f32,
    /// Maximum number of tokens to generate per chunk.
    pub max_tokens: usize,
    /// Softmax temperature (`0.0` = argmax/deterministic log-softmax).
    pub temperature: f32,
    /// Compression ratio threshold above which text is flagged as repetitive hallucination.
    pub compression_ratio_threshold: f32,
    /// Average log-probability threshold below which output is considered low confidence.
    pub logprob_threshold: f32,
    /// No-speech probability threshold above which a chunk may be treated as silence.
    pub no_speech_threshold: f32,
    /// Logit suppression mask.
    pub suppression: SuppressionMask,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            beam_size: 1,
            patience: 1.0,
            length_penalty: 1.0,
            max_tokens: 224,
            temperature: 0.0,
            compression_ratio_threshold: 2.4,
            logprob_threshold: -1.0,
            no_speech_threshold: 0.6,
            suppression: SuppressionMask::default(),
        }
    }
}

/// A parsed timestamped span of text tokens from a decoded Whisper sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimestampedTokenSpan {
    pub start_s: f64,
    pub end_s: f64,
    pub tokens: Vec<u32>,
    pub probs: Vec<f32>,
}

/// Result of decoding one audio chunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedSequence {
    /// Generated token IDs (excluding the initial prompt and trailing EOT).
    pub tokens: Vec<u32>,
    /// Per-token softmax probabilities aligned with `tokens`.
    pub token_probs: Vec<f32>,
    /// Mean log-probability across generated tokens.
    pub avg_logprob: f32,
    /// Softmax probability of `special.no_speech` at step 0.
    pub no_speech_prob: f32,
    /// Parsed timestamp segments.
    pub segments: Vec<TimestampedTokenSpan>,
}

/// Quality assessment of a decoded chunk using Whisper's heuristics.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DecodeQuality {
    pub compression_ratio: f32,
    pub avg_logprob: f32,
    pub no_speech_prob: f32,
    pub is_silence: bool,
    pub is_hallucination: bool,
}

/// Computes log-softmax over `logits` in a numerically stable way.
pub fn log_softmax(logits: &[f32]) -> Vec<f32> {
    if logits.is_empty() {
        return Vec::new();
    }
    let max_v = logits
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(f32::NEG_INFINITY, f32::max);
    if !max_v.is_finite() {
        return vec![f32::NEG_INFINITY; logits.len()];
    }
    let sum_exp: f64 = logits
        .iter()
        .map(|&v| {
            if v.is_finite() {
                ((v - max_v) as f64).exp()
            } else {
                0.0
            }
        })
        .sum();
    let log_sum_exp = max_v as f64 + sum_exp.ln();
    logits
        .iter()
        .map(|&v| {
            if v.is_finite() {
                (v as f64 - log_sum_exp) as f32
            } else {
                f32::NEG_INFINITY
            }
        })
        .collect()
}

/// Computes the softmax probability of `no_speech_token` from raw step-0 `logits`.
pub fn no_speech_probability(logits: &[f32], no_speech_token: u32) -> f32 {
    let idx = no_speech_token as usize;
    if idx >= logits.len() {
        return 0.0;
    }
    let lsm = log_softmax(logits);
    let lp = lsm[idx];
    if lp.is_finite() {
        lp.exp()
    } else {
        0.0
    }
}

/// Estimates text compression ratio (`raw_bytes / compressed_bytes`) using a
/// pure-Rust LZ77 sliding-window compressor.
///
/// Normal prose has a ratio around `1.0..1.8`; repetitive Whisper hallucination
/// loops produce ratios `> 2.4`.
pub fn compression_ratio(text: &str) -> f32 {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return 1.0;
    }
    // Simple LZ77 token stream: literal costs 1 byte, back-reference (len >= 3) costs 2 bytes.
    let mut pos = 0usize;
    let mut compressed_bytes = 0usize;
    const WINDOW: usize = 256;
    const MAX_MATCH: usize = 64;

    while pos < bytes.len() {
        let win_start = pos.saturating_sub(WINDOW);
        let mut best_len = 0usize;
        for cand in win_start..pos {
            let mut m = 0usize;
            while m < MAX_MATCH
                && pos + m < bytes.len()
                && bytes[cand + (m % (pos - cand))] == bytes[pos + m]
            {
                m += 1;
            }
            if m > best_len {
                best_len = m;
            }
        }
        if best_len >= 3 {
            compressed_bytes += 2;
            pos += best_len;
        } else {
            compressed_bytes += 1;
            pos += 1;
        }
    }

    bytes.len() as f32 / compressed_bytes.max(1) as f32
}

/// Evaluates Whisper's silence and hallucination heuristics on a decoded output.
pub fn assess_quality(text: &str, seq: &DecodedSequence, opts: &DecodeOptions) -> DecodeQuality {
    let cr = compression_ratio(text);
    let is_silence =
        seq.no_speech_prob > opts.no_speech_threshold && seq.avg_logprob < opts.logprob_threshold;
    let is_hallucination = cr > opts.compression_ratio_threshold;
    DecodeQuality {
        compression_ratio: cr,
        avg_logprob: seq.avg_logprob,
        no_speech_prob: seq.no_speech_prob,
        is_silence,
        is_hallucination,
    }
}

/// Parses a generated token sequence into timestamped segments.
pub fn parse_timestamp_segments(
    tokens: &[u32],
    token_probs: &[f32],
    special: &SpecialTokens,
    default_duration_s: f64,
) -> Vec<TimestampedTokenSpan> {
    let mut segments = Vec::new();
    let mut cur_start: Option<f64> = None;
    let mut cur_tokens: Vec<u32> = Vec::new();
    let mut cur_probs: Vec<f32> = Vec::new();

    for (idx, &tok) in tokens.iter().enumerate() {
        let prob = token_probs.get(idx).copied().unwrap_or(1.0);
        if let Some(ts) = timestamp_to_seconds(tok, special) {
            if let Some(start_s) = cur_start {
                if !cur_tokens.is_empty() {
                    segments.push(TimestampedTokenSpan {
                        start_s,
                        end_s: ts.max(start_s),
                        tokens: std::mem::take(&mut cur_tokens),
                        probs: std::mem::take(&mut cur_probs),
                    });
                    cur_start = None;
                } else {
                    cur_start = Some(ts);
                }
            } else {
                cur_start = Some(ts);
            }
        } else if tok != special.eot && tok != special.sot {
            cur_tokens.push(tok);
            cur_probs.push(prob);
        }
    }

    if !cur_tokens.is_empty() {
        let start_s = cur_start.unwrap_or(0.0);
        segments.push(TimestampedTokenSpan {
            start_s,
            end_s: default_duration_s.max(start_s),
            tokens: cur_tokens,
            probs: cur_probs,
        });
    }

    segments
}

/// Greedy token decoder.
///
/// `step_fn` takes the full token history `[initial_tokens..., generated...]` and returns
/// the next-token logit vector of length `vocab_size`.
pub fn greedy_decode<F>(
    initial_tokens: &[u32],
    opts: &DecodeOptions,
    special: &SpecialTokens,
    mut step_fn: F,
) -> Result<DecodedSequence>
where
    F: FnMut(&[u32]) -> Result<Vec<f32>>,
{
    let mut history = initial_tokens.to_vec();
    let mut generated = Vec::new();
    let mut token_probs = Vec::new();
    let mut sum_logprob = 0.0f64;
    let mut no_speech_prob = 0.0f32;

    for step in 0..opts.max_tokens {
        let mut logits = step_fn(&history)?;
        if logits.is_empty() {
            return Err(Error::Decode("model returned empty logits".into()));
        }
        if step == 0 {
            no_speech_prob = no_speech_probability(&logits, special.no_speech);
        }

        apply_suppression_mask(&mut logits, step, &generated, &opts.suppression, special);
        if opts.temperature > 0.0 {
            let inv_t = 1.0 / opts.temperature;
            for l in &mut logits {
                if l.is_finite() {
                    *l *= inv_t;
                }
            }
        }

        let log_probs = log_softmax(&logits);
        let mut best_tok = special.eot;
        let mut best_lp = f32::NEG_INFINITY;
        for (tok, &lp) in log_probs.iter().enumerate() {
            if lp > best_lp {
                best_lp = lp;
                best_tok = tok as u32;
            }
        }

        if !best_lp.is_finite() || best_tok == special.eot {
            break;
        }

        generated.push(best_tok);
        token_probs.push(best_lp.exp());
        sum_logprob += best_lp as f64;
        history.push(best_tok);
    }

    let avg_logprob = if generated.is_empty() {
        0.0
    } else {
        (sum_logprob / generated.len() as f64) as f32
    };
    let segments = parse_timestamp_segments(&generated, &token_probs, special, 0.0);

    Ok(DecodedSequence {
        tokens: generated,
        token_probs,
        avg_logprob,
        no_speech_prob,
        segments,
    })
}

#[derive(Debug, Clone)]
struct Beam {
    history: Vec<u32>,
    generated: Vec<u32>,
    probs: Vec<f32>,
    sum_logprob: f64,
    finished: bool,
}

impl Beam {
    fn score(&self, length_penalty: f32) -> f64 {
        let len = (self.generated.len().max(1)) as f64;
        self.sum_logprob / len.powf(length_penalty as f64)
    }
}

/// Beam-search token decoder with length penalty and patience.
///
/// Falls back to [`greedy_decode`] when `opts.beam_size <= 1`.
pub fn beam_search_decode<F>(
    initial_tokens: &[u32],
    opts: &DecodeOptions,
    special: &SpecialTokens,
    mut step_fn: F,
) -> Result<DecodedSequence>
where
    F: FnMut(&[u32]) -> Result<Vec<f32>>,
{
    if opts.beam_size <= 1 {
        return greedy_decode(initial_tokens, opts, special, step_fn);
    }

    let beam_size = opts.beam_size;
    let max_finished = ((beam_size as f32 * opts.patience).ceil() as usize).max(beam_size);

    let mut active = vec![Beam {
        history: initial_tokens.to_vec(),
        generated: Vec::new(),
        probs: Vec::new(),
        sum_logprob: 0.0,
        finished: false,
    }];
    let mut finished: Vec<Beam> = Vec::new();
    let mut no_speech_prob = 0.0f32;

    for step in 0..opts.max_tokens {
        if active.is_empty() || finished.len() >= max_finished {
            break;
        }
        let mut candidates: Vec<Beam> = Vec::new();

        for (b_idx, beam) in active.iter().enumerate() {
            let mut logits = step_fn(&beam.history)?;
            if logits.is_empty() {
                return Err(Error::Decode("model returned empty logits".into()));
            }
            if step == 0 && b_idx == 0 {
                no_speech_prob = no_speech_probability(&logits, special.no_speech);
            }

            apply_suppression_mask(
                &mut logits,
                step,
                &beam.generated,
                &opts.suppression,
                special,
            );
            if opts.temperature > 0.0 {
                let inv_t = 1.0 / opts.temperature;
                for l in &mut logits {
                    if l.is_finite() {
                        *l *= inv_t;
                    }
                }
            }

            let log_probs = log_softmax(&logits);
            // Collect top-k tokens for this beam (k = beam_size * 2 to allow EOT splits).
            let mut scored: Vec<(u32, f32)> = log_probs
                .iter()
                .enumerate()
                .filter(|(_, &lp)| lp.is_finite())
                .map(|(tok, &lp)| (tok as u32, lp))
                .collect();
            scored.sort_by(|a, b| b.1.total_cmp(&a.1));
            scored.truncate(beam_size * 2);

            for (tok, lp) in scored {
                let mut next = beam.clone();
                next.sum_logprob += lp as f64;
                if tok == special.eot {
                    next.finished = true;
                } else {
                    next.generated.push(tok);
                    next.probs.push(lp.exp());
                    next.history.push(tok);
                }
                candidates.push(next);
            }
        }

        candidates.sort_by(|a, b| {
            b.score(opts.length_penalty)
                .total_cmp(&a.score(opts.length_penalty))
        });

        let mut next_active = Vec::with_capacity(beam_size);
        for cand in candidates {
            if cand.finished {
                if finished.len() < max_finished {
                    finished.push(cand);
                }
            } else if next_active.len() < beam_size {
                next_active.push(cand);
            }
            if next_active.len() >= beam_size && finished.len() >= max_finished {
                break;
            }
        }
        active = next_active;
    }

    let best = finished
        .into_iter()
        .chain(active)
        .max_by(|a, b| {
            a.score(opts.length_penalty)
                .total_cmp(&b.score(opts.length_penalty))
        })
        .unwrap_or(Beam {
            history: initial_tokens.to_vec(),
            generated: Vec::new(),
            probs: Vec::new(),
            sum_logprob: 0.0,
            finished: true,
        });

    let avg_logprob = if best.generated.is_empty() {
        0.0
    } else {
        (best.sum_logprob / best.generated.len() as f64) as f32
    };
    let segments = parse_timestamp_segments(&best.generated, &best.probs, special, 0.0);

    Ok(DecodedSequence {
        tokens: best.generated,
        token_probs: best.probs,
        avg_logprob,
        no_speech_prob,
        segments,
    })
}
