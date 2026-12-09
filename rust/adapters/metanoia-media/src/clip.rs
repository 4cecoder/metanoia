//! Pure-Rust clip analysis, waveform peak extraction, and WAV trimming helpers
//! for 24 kHz mono voice-cloning reference clips.

use std::path::Path;

use mediagrab::audio::{decode_and_clip, trim_samples, AudioClip, ClipRange, TARGET_SAMPLE_RATE};
use mediagrab::url::MediaKind;

use crate::{ClipHandoff, MediaError, Result};

/// Frame duration used by [`suggest_clip`] (50 ms = 1200 samples at 24 kHz).
const FRAME_SAMPLES: usize = (TARGET_SAMPLE_RATE as usize) / 20;

/// Minimum RMS energy floor below which audio is treated as silence.
const MIN_SPEECH_RMS: f32 = 0.008;

/// Sample magnitude threshold above which a frame is considered clipped/distorted.
const CLIP_THRESHOLD: f32 = 0.98;

/// Find the cleanest speech span of length in `[min_secs, max_secs]` within 24 kHz mono PCM.
///
/// Uses frame-level RMS energy, adaptive noise-floor VAD, clipping penalty, and prefix-sum
/// sliding windows to locate the highest speech-density, lowest-distortion span.
///
/// Returns `(start_sec, end_sec)` clamped to `[0.0, total_secs]`.
pub fn suggest_clip(samples_24k: &[f32], min_secs: f32, max_secs: f32) -> (f32, f32) {
    if samples_24k.is_empty() {
        return (0.0, 0.0);
    }

    let sr = TARGET_SAMPLE_RATE as f32;
    let total_secs = samples_24k.len() as f32 / sr;

    let min_s = if min_secs.is_finite() {
        min_secs.max(0.0)
    } else {
        0.0
    };
    let max_s = if max_secs.is_finite() {
        max_secs.max(min_s)
    } else {
        total_secs.max(min_s)
    };

    if total_secs <= min_s || max_s <= 0.0 {
        return (0.0, total_secs);
    }

    let num_frames = samples_24k.len() / FRAME_SAMPLES;
    if num_frames == 0 {
        return (0.0, total_secs.min(max_s));
    }

    let mut frame_rms = Vec::with_capacity(num_frames);
    let mut frame_clipped = Vec::with_capacity(num_frames);

    for f in 0..num_frames {
        let start = f * FRAME_SAMPLES;
        let slice = &samples_24k[start..start + FRAME_SAMPLES];
        let mut sum_sq = 0.0_f64;
        let mut peak = 0.0_f32;
        for &s in slice {
            let v = if s.is_finite() { s } else { 0.0 };
            let a = v.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += f64::from(v) * f64::from(v);
        }
        let rms = (sum_sq / FRAME_SAMPLES as f64).sqrt() as f32;
        frame_rms.push(rms);
        frame_clipped.push(peak >= CLIP_THRESHOLD);
    }

    // Adaptive noise floor (10th percentile) and signal level (90th percentile).
    let mut sorted_rms = frame_rms.clone();
    sorted_rms.sort_by(|a, b| a.total_cmp(b));
    let p10 = sorted_rms[(num_frames - 1) / 10];
    let p90 = sorted_rms[((num_frames - 1) * 9) / 10];

    // If the entire recording is effectively silent, return the leading window.
    if p90 < 1e-5 {
        return (0.0, max_s.min(total_secs));
    }

    // Cap noise-floor-derived threshold at 20% of p90 so recordings with >90% speech
    // do not mistake speech frames for noise floor.
    let speech_thresh = (p10 * 2.0)
        .max(p90 * 0.12)
        .min(p90 * 0.20)
        .max(MIN_SPEECH_RMS);
    let norm_denom = p90.max(1e-6);

    // Build prefix sums for O(1) window scoring.
    let mut speech_ps = vec![0.0_f64; num_frames + 1];
    let mut energy_ps = vec![0.0_f64; num_frames + 1];
    let mut clip_ps = vec![0.0_f64; num_frames + 1];

    for i in 0..num_frames {
        let is_speech = if frame_rms[i] >= speech_thresh {
            1.0
        } else {
            0.0
        };
        let norm_energy = f64::from((frame_rms[i] / norm_denom).clamp(0.0, 1.0));
        let clipped = if frame_clipped[i] { 1.0 } else { 0.0 };

        speech_ps[i + 1] = speech_ps[i] + is_speech;
        energy_ps[i + 1] = energy_ps[i] + norm_energy;
        clip_ps[i + 1] = clip_ps[i] + clipped;
    }

    let frames_per_sec = TARGET_SAMPLE_RATE as f32 / FRAME_SAMPLES as f32; // 20.0
    let min_frames = ((min_s * frames_per_sec).round() as usize)
        .max(1)
        .min(num_frames);
    let max_frames = ((max_s.min(total_secs) * frames_per_sec).round() as usize)
        .max(min_frames)
        .min(num_frames);

    // Evaluate candidate window lengths in 1-second steps from min_frames..=max_frames.
    let step_frames = (frames_per_sec.round() as usize).max(1);
    let mut candidate_lens = Vec::new();
    let mut w = min_frames;
    while w < max_frames {
        candidate_lens.push(w);
        w = w.saturating_add(step_frames);
    }
    candidate_lens.push(max_frames);

    let target_frames = ((min_frames + max_frames) as f64) * 0.5;
    let span_frames = (max_frames.saturating_sub(min_frames) as f64).max(1.0);

    let mut best_score = f64::NEG_INFINITY;
    let mut best_start = 0_usize;
    let mut best_end = max_frames;

    for win in candidate_lens {
        let win_f = win as f64;
        // Slight preference for windows near the midpoint of [min_secs, max_secs] on ties.
        let len_bonus = 0.02 * (1.0 - ((win_f - target_frames).abs() / span_frames).min(1.0));

        for start in 0..=(num_frames - win) {
            let end = start + win;
            let speech_density = (speech_ps[end] - speech_ps[start]) / win_f;
            let mean_energy = (energy_ps[end] - energy_ps[start]) / win_f;
            let clip_ratio = (clip_ps[end] - clip_ps[start]) / win_f;

            // Slight bonus for quieter edges (less likely to slice mid-syllable).
            let edge_quiet = if frame_rms[start] < speech_thresh {
                0.01
            } else {
                0.0
            } + if frame_rms[end - 1] < speech_thresh {
                0.01
            } else {
                0.0
            };

            let score = speech_density * 0.68 + mean_energy * 0.25 - clip_ratio * 0.60
                + edge_quiet
                + len_bonus;

            if score > best_score {
                best_score = score;
                best_start = start;
                best_end = end;
            }
        }
    }

    let start_sec = (best_start as f32 / frames_per_sec).clamp(0.0, total_secs);
    let end_sec = (best_end as f32 / frames_per_sec).clamp(start_sec, total_secs);
    (start_sec, end_sec)
}

/// Downsample `samples` into `buckets` normalized peak amplitudes in `[0.0, 1.0]`
/// for waveform UI rendering.
pub fn waveform_peaks(samples: &[f32], buckets: usize) -> Vec<f32> {
    if buckets == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0.0; buckets];
    }

    let len = samples.len();
    let mut peaks = Vec::with_capacity(buckets);
    for b in 0..buckets {
        let start = (b * len) / buckets;
        let end = (((b + 1) * len) / buckets).max(start + 1).min(len);
        let mut peak = 0.0_f32;
        for &s in &samples[start..end] {
            if s.is_finite() {
                let a = s.abs().min(1.0);
                if a > peak {
                    peak = a;
                }
            }
        }
        peaks.push(peak);
    }
    peaks
}

/// Trim 24 kHz mono PCM samples to `[start_sec, end_sec]` and write a 16-bit mono
/// 24 kHz WAV file atomically to `out_path`.
pub fn trim_and_write_wav(
    samples_24k: &[f32],
    start_sec: f32,
    end_sec: f32,
    out_path: &Path,
) -> Result<ClipHandoff> {
    let start_f64 = f64::from(start_sec);
    let end_f64 = f64::from(end_sec);
    if !start_f64.is_finite() || !end_f64.is_finite() || start_f64 < 0.0 || end_f64 <= start_f64 {
        return Err(MediaError::InvalidRange {
            start_sec: start_f64,
            end_sec: end_f64,
        });
    }

    let range = ClipRange {
        start_sec: Some(start_f64),
        end_sec: Some(end_f64),
    };
    let mut trimmed = trim_samples(samples_24k, TARGET_SAMPLE_RATE, range);
    if trimmed.is_empty() {
        return Err(MediaError::InvalidRange {
            start_sec: start_f64,
            end_sec: end_f64,
        });
    }
    // Auto-normalize quiet captures to -0.9 dB peak (0.90) so Qwen3 speaker/codec encoders
    // preserve exact vocal timbre even from quiet YouTube clips or mic recordings.
    let peak = trimmed
        .iter()
        .filter(|s| s.is_finite())
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    if peak > 0.01 && peak < 0.85 {
        let gain = (0.90 / peak).min(10.0);
        for s in &mut trimmed {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }

    let clip = AudioClip {
        samples: trimmed,
        sample_rate: TARGET_SAMPLE_RATE,
    };
    let wav_bytes = clip.to_wav_bytes()?;

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp_path = out_path.with_extension("wav.tmp");
    std::fs::write(&tmp_path, &wav_bytes)?;
    std::fs::rename(&tmp_path, out_path)?;

    Ok(ClipHandoff {
        wav_path: out_path.to_path_buf(),
        sample_rate: clip.sample_rate,
        sample_count: clip.samples.len(),
        duration_secs: clip.duration_secs(),
        title: None,
        author: None,
        source_url: out_path.display().to_string(),
        from_cache: false,
    })
}

/// Read an existing WAV (or supported audio) file from disk as 24 kHz mono PCM samples.
pub fn read_clip_samples(path: &Path) -> Result<AudioClip> {
    let bytes = std::fs::read(path)?;
    let hint = path
        .extension()
        .and_then(|e| e.to_str())
        .map(media_kind_from_extension);
    let clip = decode_and_clip(&bytes, hint, ClipRange::default())?;
    Ok(clip)
}

/// Infer [`MediaKind`] from a file extension string (case-insensitive).
pub fn media_kind_from_extension(ext: &str) -> MediaKind {
    MediaKind::from_extension(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_samples(secs: f32, freq_hz: f32, amp: f32) -> Vec<f32> {
        let n = (secs * TARGET_SAMPLE_RATE as f32).round() as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / TARGET_SAMPLE_RATE as f32;
                (t * freq_hz * std::f32::consts::TAU).sin() * amp
            })
            .collect()
    }

    fn silence_samples(secs: f32) -> Vec<f32> {
        vec![0.0_f32; (secs * TARGET_SAMPLE_RATE as f32).round() as usize]
    }

    #[test]
    fn suggest_clip_locates_speech_span_between_silence() {
        // 8s silence + 14s speech + 8s silence = 30s total.
        let mut audio = silence_samples(8.0);
        audio.extend(sine_samples(14.0, 220.0, 0.35));
        audio.extend(silence_samples(8.0));

        let (start, end) = suggest_clip(&audio, 10.0, 20.0);
        let dur = end - start;
        assert!(
            (10.0..=20.0).contains(&dur),
            "duration {dur}s outside [10, 20]"
        );
        // Should cover the speech region [8.0, 22.0] tightly.
        assert!(
            (start - 8.0).abs() <= 1.5,
            "expected start near 8.0s, got {start}s"
        );
        assert!(
            (end - 22.0).abs() <= 1.5,
            "expected end near 22.0s, got {end}s"
        );
    }

    #[test]
    fn suggest_clip_prefers_clean_speech_over_clipped_audio() {
        // 12s heavily clipped audio + 2s silence + 12s clean speech.
        let mut audio = sine_samples(12.0, 300.0, 1.0);
        audio.extend(silence_samples(2.0));
        audio.extend(sine_samples(12.0, 260.0, 0.35));

        let (start, end) = suggest_clip(&audio, 10.0, 12.0);
        assert!(
            start >= 13.0,
            "expected clean second segment (>= 13s), got {start}s..{end}s"
        );
    }

    #[test]
    fn suggest_clip_handles_short_empty_and_silent_inputs() {
        assert_eq!(suggest_clip(&[], 10.0, 20.0), (0.0, 0.0));

        let short = sine_samples(4.0, 440.0, 0.3);
        let (s, e) = suggest_clip(&short, 10.0, 20.0);
        assert_eq!(s, 0.0);
        assert!((e - 4.0).abs() < 0.01);

        let silent = silence_samples(25.0);
        let (s, e) = suggest_clip(&silent, 10.0, 20.0);
        assert_eq!(s, 0.0);
        assert!((e - 20.0).abs() < 0.01);
    }

    #[test]
    fn waveform_peaks_computes_bucket_maxima() {
        assert!(waveform_peaks(&[0.5, 0.2], 0).is_empty());
        assert_eq!(waveform_peaks(&[], 4), vec![0.0, 0.0, 0.0, 0.0]);

        let samples = vec![0.1, -0.4, 0.2, 0.8, 0.0, -0.05, 1.5, f32::NAN];
        let peaks = waveform_peaks(&samples, 4);
        assert_eq!(peaks.len(), 4);
        assert!((peaks[0] - 0.4).abs() < 1e-6);
        assert!((peaks[1] - 0.8).abs() < 1e-6);
        assert!((peaks[2] - 0.05).abs() < 1e-6);
        assert!((peaks[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn trim_and_write_wav_persists_exact_window_and_rejects_bad_ranges() {
        let tmp = tempfile::tempdir();
        assert!(tmp.is_ok());
        let Ok(tmp) = tmp else { return };

        let audio = sine_samples(5.0, 440.0, 0.3);
        let out_path = tmp.path().join("nested/clone_ref.wav");

        let handoff = trim_and_write_wav(&audio, 1.0, 3.5, &out_path);
        assert!(handoff.is_ok(), "trim_and_write_wav failed: {handoff:?}");
        if let Ok(h) = handoff {
            assert_eq!(h.wav_path, out_path);
            assert!(out_path.is_file());
            assert_eq!(h.sample_rate, TARGET_SAMPLE_RATE);
            assert!((h.duration_secs - 2.5).abs() < 0.002);

            // Round-trip read back.
            let loaded = read_clip_samples(&out_path);
            assert!(loaded.is_ok(), "read_clip_samples failed: {loaded:?}");
            if let Ok(clip) = loaded {
                assert_eq!(clip.sample_rate, TARGET_SAMPLE_RATE);
                assert_eq!(clip.samples.len(), h.sample_count);
            }
        }

        // Invalid ranges fail cleanly.
        assert!(matches!(
            trim_and_write_wav(&audio, 3.0, 2.0, &out_path),
            Err(MediaError::InvalidRange { .. })
        ));
        assert!(matches!(
            trim_and_write_wav(&audio, -1.0, 2.0, &out_path),
            Err(MediaError::InvalidRange { .. })
        ));
        assert!(matches!(
            trim_and_write_wav(&audio, f32::NAN, 2.0, &out_path),
            Err(MediaError::InvalidRange { .. })
        ));
    }
}
