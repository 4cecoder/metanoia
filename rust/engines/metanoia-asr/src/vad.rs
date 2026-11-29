//! Energy + Zero-Crossing Rate (ZCR) Voice Activity Detection (VAD) chunker.
//!
//! Splits arbitrary-length 16 kHz mono audio into speech chunks of at most
//! `max_chunk_s` (default 30.0 s for Whisper), preserving sample-accurate
//! timestamps and adding configurable silence padding around speech boundaries.

use serde::{Deserialize, Serialize};

use crate::mel::WHISPER_SAMPLE_RATE;

/// Configuration for the Energy + ZCR VAD chunker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VadConfig {
    /// Input audio sample rate in Hz (default 16,000).
    pub sample_rate: u32,
    /// Analysis frame size in milliseconds (default 30 ms).
    pub frame_ms: usize,
    /// Minimum RMS amplitude to classify a frame as active speech.
    pub energy_threshold: f32,
    /// Minimum zero-crossing rate (fraction of sample transitions) for speech.
    pub zcr_min: f32,
    /// Maximum zero-crossing rate for speech (filters high-frequency hiss/clicks).
    pub zcr_max: f32,
    /// Minimum duration of a speech region in milliseconds.
    pub min_speech_ms: usize,
    /// Minimum silence duration in milliseconds required to split two speech regions.
    pub min_silence_ms: usize,
    /// Silence padding in milliseconds added to the start and end of each speech chunk.
    pub pad_ms: usize,
    /// Maximum duration of any emitted chunk in seconds (default 30.0 s for Whisper).
    pub max_chunk_s: f64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: WHISPER_SAMPLE_RATE,
            frame_ms: 30,
            energy_threshold: 0.015,
            zcr_min: 0.005,
            zcr_max: 0.45,
            min_speech_ms: 250,
            min_silence_ms: 300,
            pad_ms: 150,
            max_chunk_s: 30.0,
        }
    }
}

/// A single speech chunk produced by the VAD chunker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeechChunk {
    /// Inclusive start sample index in the original audio.
    pub start_sample: usize,
    /// Exclusive end sample index in the original audio.
    pub end_sample: usize,
    /// Start timestamp in seconds.
    pub start_s: f64,
    /// End timestamp in seconds.
    pub end_s: f64,
    /// Audio samples for this chunk.
    pub samples: Vec<f32>,
    /// Mean frame RMS energy across the chunk.
    pub avg_energy: f32,
    /// Mean frame zero-crossing rate across the chunk.
    pub avg_zcr: f32,
}

impl SpeechChunk {
    /// Duration of this chunk in seconds.
    pub fn duration_s(&self) -> f64 {
        self.end_s - self.start_s
    }
}

/// Computes root-mean-square (RMS) energy of a frame.
pub fn frame_energy(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = frame.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / frame.len() as f64).sqrt() as f32
}

/// Computes zero-crossing rate (ZCR) of a frame in `[0.0, 1.0]`.
pub fn frame_zcr(frame: &[f32]) -> f32 {
    if frame.len() < 2 {
        return 0.0;
    }
    let crossings = frame
        .windows(2)
        .filter(|w| (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0))
        .count();
    crossings as f32 / (frame.len() - 1) as f32
}

/// Splits `audio` into speech chunks using Energy + ZCR VAD.
///
/// Guarantees every returned chunk has duration `<= cfg.max_chunk_s`, non-overlapping
/// sample ranges, and monotonic timestamps.
pub fn detect_speech_chunks(audio: &[f32], cfg: &VadConfig) -> Vec<SpeechChunk> {
    if audio.is_empty() || cfg.sample_rate == 0 || cfg.frame_ms == 0 || cfg.max_chunk_s <= 0.0 {
        return Vec::new();
    }

    let sr = cfg.sample_rate as usize;
    let frame_samples = (sr * cfg.frame_ms / 1000).max(1);
    let n_frames = audio.len().div_ceil(frame_samples);

    let mut energies = Vec::with_capacity(n_frames);
    let mut zcrs = Vec::with_capacity(n_frames);
    let mut active = Vec::with_capacity(n_frames);

    for f in 0..n_frames {
        let s = f * frame_samples;
        let e = (s + frame_samples).min(audio.len());
        let slice = &audio[s..e];
        let en = frame_energy(slice);
        let zcr = frame_zcr(slice);
        let is_speech = en >= cfg.energy_threshold && zcr >= cfg.zcr_min && zcr <= cfg.zcr_max;
        energies.push(en);
        zcrs.push(zcr);
        active.push(is_speech);
    }

    // Collect raw contiguous active frame spans [start_frame, end_frame).
    let mut raw_spans: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < n_frames {
        if active[i] {
            let start = i;
            while i < n_frames && active[i] {
                i += 1;
            }
            raw_spans.push((start, i));
        } else {
            i += 1;
        }
    }

    if raw_spans.is_empty() {
        return Vec::new();
    }

    // Merge spans separated by silence shorter than min_silence_ms.
    let min_silence_frames = cfg.min_silence_ms.div_ceil(cfg.frame_ms);
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(raw_spans.len());
    for (start, end) in raw_spans {
        if let Some(last) = merged.last_mut() {
            if start.saturating_sub(last.1) < min_silence_frames {
                last.1 = end;
                continue;
            }
        }
        merged.push((start, end));
    }

    // Filter out segments shorter than min_speech_ms.
    let min_speech_frames = (cfg.min_speech_ms / cfg.frame_ms).max(1);
    merged.retain(|&(s, e)| e - s >= min_speech_frames);

    if merged.is_empty() {
        return Vec::new();
    }

    // Apply silence padding (in samples) and ensure non-overlapping boundaries.
    let pad_samples = sr * cfg.pad_ms / 1000;
    let mut sample_spans: Vec<(usize, usize)> = merged
        .into_iter()
        .map(|(fs, fe)| {
            let s = (fs * frame_samples).saturating_sub(pad_samples);
            let e = (fe * frame_samples + pad_samples).min(audio.len());
            (s, e)
        })
        .collect();

    // Clamp adjacent padded spans so they do not overlap.
    for idx in 1..sample_spans.len() {
        if sample_spans[idx].0 < sample_spans[idx - 1].1 {
            let mid = (sample_spans[idx - 1].1 + sample_spans[idx].0) / 2;
            sample_spans[idx - 1].1 = mid;
            sample_spans[idx].0 = mid;
        }
    }

    // Split any span exceeding max_chunk_s at the lowest-energy frame near the cap.
    let max_chunk_samples = ((cfg.max_chunk_s * cfg.sample_rate as f64).floor() as usize).max(1);
    let mut final_spans: Vec<(usize, usize)> = Vec::new();
    for (span_start, span_end) in sample_spans {
        let mut cur = span_start;
        while cur < span_end {
            if span_end - cur <= max_chunk_samples {
                final_spans.push((cur, span_end));
                break;
            }
            let hard_limit = cur + max_chunk_samples;
            // Search the last 20% of the allowed window for the quietest frame boundary.
            let search_start = cur + (max_chunk_samples * 4) / 5;
            let f_start = search_start / frame_samples;
            let f_end = (hard_limit / frame_samples).min(n_frames);
            let mut best_sample = hard_limit;
            let mut best_energy = f32::INFINITY;
            for (f, &en) in energies.iter().enumerate().take(f_end).skip(f_start) {
                let candidate = (f * frame_samples).max(cur + frame_samples);
                if candidate <= hard_limit && en < best_energy {
                    best_energy = en;
                    best_sample = candidate;
                }
            }
            if best_sample <= cur {
                best_sample = hard_limit;
            }
            final_spans.push((cur, best_sample));
            cur = best_sample;
        }
    }

    // Materialize SpeechChunks.
    final_spans
        .into_iter()
        .filter(|&(s, e)| e > s)
        .map(|(start_sample, end_sample)| {
            let f_s = start_sample / frame_samples;
            let f_e = end_sample.div_ceil(frame_samples).min(n_frames);
            let count = (f_e.saturating_sub(f_s)).max(1) as f32;
            let avg_energy = energies[f_s..f_e].iter().sum::<f32>() / count;
            let avg_zcr = zcrs[f_s..f_e].iter().sum::<f32>() / count;
            SpeechChunk {
                start_sample,
                end_sample,
                start_s: start_sample as f64 / cfg.sample_rate as f64,
                end_s: end_sample as f64 / cfg.sample_rate as f64,
                samples: audio[start_sample..end_sample].to_vec(),
                avg_energy,
                avg_zcr,
            }
        })
        .collect()
}
