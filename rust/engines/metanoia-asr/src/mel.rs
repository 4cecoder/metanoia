//! Whisper 16 kHz log-mel spectrogram extraction and 24 kHz -> 16 kHz resampling.
//!
//! Matches OpenAI Whisper's `log_mel_spectrogram` pipeline:
//! - 16 kHz mono PCM f32 input
//! - `n_fft = 400`, `hop_length = 160`, periodic Hann window
//! - Center reflect-padding by `n_fft / 2` (200 samples), dropping the final STFT frame
//! - Power spectrum `re^2 + im^2` projected through a Slaney-normalized mel filterbank
//!   (80 bins for Whisper v1/v2, 128 bins for Whisper v3)
//! - `log10(max(x, 1e-10))`, dynamic-range clamp to `max - 8.0`, and `(x + 4.0) / 4.0` scaling.

use std::f64::consts::PI;

use candle_core::{Device, Tensor};

use crate::{Error, Result};

/// Whisper's native audio sample rate (16 kHz).
pub const WHISPER_SAMPLE_RATE: u32 = 16_000;
/// Whisper STFT window size (25 ms at 16 kHz).
pub const WHISPER_N_FFT: usize = 400;
/// Whisper STFT hop length (10 ms at 16 kHz).
pub const WHISPER_HOP_LENGTH: usize = 160;
/// Whisper standard chunk duration in seconds.
pub const WHISPER_CHUNK_SECONDS: usize = 30;
/// Whisper standard chunk length in samples (30 s * 16 kHz = 480,000).
pub const WHISPER_CHUNK_SAMPLES: usize = WHISPER_SAMPLE_RATE as usize * WHISPER_CHUNK_SECONDS;
/// Whisper standard chunk length in mel frames (480,000 / 160 = 3,000).
pub const WHISPER_N_FRAMES: usize = WHISPER_CHUNK_SAMPLES / WHISPER_HOP_LENGTH;

/// Configuration for Whisper log-mel spectrogram extraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MelConfig {
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop_length: usize,
    pub n_mels: usize,
    pub f_min: f32,
    pub f_max: f32,
}

impl MelConfig {
    /// Standard Whisper v1/v2 configuration (80 mel bins, 16 kHz, n_fft=400, hop=160).
    pub const fn whisper_80() -> Self {
        Self {
            sample_rate: WHISPER_SAMPLE_RATE,
            n_fft: WHISPER_N_FFT,
            hop_length: WHISPER_HOP_LENGTH,
            n_mels: 80,
            f_min: 0.0,
            f_max: 8_000.0,
        }
    }

    /// Standard Whisper v3 / large-v3-turbo configuration (128 mel bins).
    pub const fn whisper_128() -> Self {
        Self {
            sample_rate: WHISPER_SAMPLE_RATE,
            n_fft: WHISPER_N_FFT,
            hop_length: WHISPER_HOP_LENGTH,
            n_mels: 128,
            f_min: 0.0,
            f_max: 8_000.0,
        }
    }

    /// Number of one-sided DFT frequency bins (`n_fft / 2 + 1`).
    pub const fn n_freq(&self) -> usize {
        self.n_fft / 2 + 1
    }
}

impl Default for MelConfig {
    fn default() -> Self {
        Self::whisper_80()
    }
}

/// Computed log-mel spectrogram stored in row-major `[n_mels, n_frames]` order.
#[derive(Debug, Clone, PartialEq)]
pub struct MelSpectrogram {
    pub n_mels: usize,
    pub n_frames: usize,
    /// Row-major `[n_mels][n_frames]`.
    pub data: Vec<f32>,
}

impl MelSpectrogram {
    /// Returns the value at `(mel_bin, frame)`.
    pub fn get(&self, mel: usize, frame: usize) -> Option<f32> {
        if mel < self.n_mels && frame < self.n_frames {
            self.data.get(mel * self.n_frames + frame).copied()
        } else {
            None
        }
    }

    /// Converts the spectrogram into a candle tensor of shape `[1, n_mels, n_frames]`.
    pub fn to_tensor(&self, device: &Device) -> Result<Tensor> {
        Ok(Tensor::from_slice(
            &self.data,
            (1, self.n_mels, self.n_frames),
            device,
        )?)
    }
}

/// Periodic Hann window of length `n_fft`: `0.5 * (1 - cos(2 * pi * i / n_fft))`.
pub fn hann_window_periodic(n_fft: usize) -> Vec<f32> {
    (0..n_fft)
        .map(|i| {
            let c = (2.0 * PI * i as f64 / n_fft as f64).cos();
            (0.5 * (1.0 - c)) as f32
        })
        .collect()
}

/// Slaney Hz-to-mel conversion (linear below 1 kHz, logarithmic above 1 kHz).
pub fn hz_to_mel_slaney(hz: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;
    let logstep = 6.4f32.ln() / 27.0;
    if hz < MIN_LOG_HZ {
        hz / F_SP
    } else {
        MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / logstep
    }
}

/// Slaney mel-to-Hz conversion (inverse of [`hz_to_mel_slaney`]).
pub fn mel_to_hz_slaney(mel: f32) -> f32 {
    const F_SP: f32 = 200.0 / 3.0;
    const MIN_LOG_HZ: f32 = 1000.0;
    const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;
    let logstep = 6.4f32.ln() / 27.0;
    if mel < MIN_LOG_MEL {
        F_SP * mel
    } else {
        MIN_LOG_HZ * (logstep * (mel - MIN_LOG_MEL)).exp()
    }
}

/// Slaney-normalized triangular mel filterbank, row-major `[n_mels][n_freq]`.
///
/// Matches `librosa.filters.mel(sr=cfg.sample_rate, n_fft=cfg.n_fft, n_mels=cfg.n_mels, htk=False, norm="slaney")`.
pub fn slaney_mel_filterbank(cfg: &MelConfig) -> Vec<f32> {
    let n_freq = cfg.n_freq();
    let f_max = if cfg.f_max <= 0.0 {
        cfg.sample_rate as f32 * 0.5
    } else {
        cfg.f_max
    };
    let mel_min = hz_to_mel_slaney(cfg.f_min);
    let mel_max = hz_to_mel_slaney(f_max);

    let hz_pts: Vec<f32> = (0..=cfg.n_mels + 1)
        .map(|i| {
            let m = mel_min + (mel_max - mel_min) * i as f32 / (cfg.n_mels + 1) as f32;
            mel_to_hz_slaney(m)
        })
        .collect();

    let fft_freqs: Vec<f32> = (0..n_freq)
        .map(|k| k as f32 * cfg.sample_rate as f32 / cfg.n_fft as f32)
        .collect();

    let mut basis = vec![0.0f32; cfg.n_mels * n_freq];
    for m in 0..cfg.n_mels {
        let lo = hz_pts[m];
        let mid = hz_pts[m + 1];
        let hi = hz_pts[m + 2];
        let enorm = 2.0 / (hi - lo);
        for (k, &f) in fft_freqs.iter().enumerate() {
            let up = (f - lo) / (mid - lo);
            let down = (hi - f) / (hi - mid);
            let weight = up.min(down).max(0.0);
            basis[m * n_freq + k] = weight * enorm;
        }
    }
    basis
}

/// Pads with zeros or trims `audio` to exactly `target_len` samples.
pub fn pad_or_trim(audio: &[f32], target_len: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; target_len];
    let copy_len = audio.len().min(target_len);
    out[..copy_len].copy_from_slice(&audio[..copy_len]);
    out
}

/// Reflect-pads a 1-D signal by `pad` samples on each side (PyTorch `mode="reflect"`).
///
/// Works safely even when `signal.len() <= pad` by folding indices within bounds.
pub fn reflect_pad(signal: &[f32], pad: usize) -> Vec<f32> {
    let n = signal.len();
    if n == 0 {
        return vec![0.0; 2 * pad];
    }
    if n == 1 {
        return vec![signal[0]; 1 + 2 * pad];
    }
    let period = 2 * (n - 1);
    let reflect_idx = |raw: isize| -> usize {
        let mut r = raw.rem_euclid(period as isize) as usize;
        if r >= n {
            r = period - r;
        }
        r
    };

    let mut out = Vec::with_capacity(n + 2 * pad);
    for i in (1..=pad).rev() {
        out.push(signal[reflect_idx(-(i as isize))]);
    }
    out.extend_from_slice(signal);
    for i in 1..=pad {
        out.push(signal[reflect_idx((n - 1 + i) as isize)]);
    }
    out
}

/// Precomputed Whisper mel-spectrogram extractor.
#[derive(Debug, Clone)]
pub struct MelExtractor {
    pub config: MelConfig,
    hann: Vec<f32>,
    dft_cos: Vec<f32>,
    dft_sin: Vec<f32>,
    mel_basis: Vec<f32>,
}

impl MelExtractor {
    /// Builds precomputed Hann window, DFT tables, and Slaney mel filterbank.
    pub fn new(config: MelConfig) -> Result<Self> {
        if config.n_fft == 0 || config.hop_length == 0 || config.n_mels == 0 {
            return Err(Error::Config(
                "mel config requires non-zero n_fft, hop_length, and n_mels".into(),
            ));
        }
        let n_fft = config.n_fft;
        let n_freq = config.n_freq();
        let mut dft_cos = vec![0.0f32; n_freq * n_fft];
        let mut dft_sin = vec![0.0f32; n_freq * n_fft];
        for k in 0..n_freq {
            for n in 0..n_fft {
                let theta = 2.0 * PI * k as f64 * n as f64 / n_fft as f64;
                dft_cos[k * n_fft + n] = theta.cos() as f32;
                dft_sin[k * n_fft + n] = (-theta.sin()) as f32;
            }
        }
        Ok(Self {
            hann: hann_window_periodic(n_fft),
            dft_cos,
            dft_sin,
            mel_basis: slaney_mel_filterbank(&config),
            config,
        })
    }

    /// Convenience constructor for 80-bin Whisper v1/v2 mel extractor.
    pub fn whisper_80() -> Result<Self> {
        Self::new(MelConfig::whisper_80())
    }

    /// Convenience constructor for 128-bin Whisper v3 mel extractor.
    pub fn whisper_128() -> Result<Self> {
        Self::new(MelConfig::whisper_128())
    }

    /// Computes Whisper normalized log-mel spectrogram of `audio` (16 kHz mono f32).
    ///
    /// Returns `[n_mels, n_frames]` where `n_frames = (padded.len() - n_fft) / hop_length`
    /// (dropping the final STFT frame to match `stft[..., :-1]` in OpenAI Whisper).
    pub fn extract(&self, audio: &[f32]) -> Result<MelSpectrogram> {
        if audio.is_empty() {
            return Err(Error::Audio(
                "cannot compute mel spectrogram of empty audio".into(),
            ));
        }
        let n_fft = self.config.n_fft;
        let hop = self.config.hop_length;
        let n_mels = self.config.n_mels;
        let n_freq = self.config.n_freq();
        let pad = n_fft / 2;

        let padded = reflect_pad(audio, pad);
        let total_frames = if padded.len() >= n_fft {
            (padded.len() - n_fft) / hop + 1
        } else {
            1
        };
        // Whisper drops the last STFT frame (`stft[..., :-1]`), yielding `audio.len() / hop`
        // frames for exact multiples of `hop` (e.g. 480,000 samples -> 3,000 frames).
        let n_frames = (total_frames.saturating_sub(1)).max(1);

        let mut data = vec![0.0f32; n_mels * n_frames];
        let mut windowed = vec![0.0f32; n_fft];
        let mut power = vec![0.0f32; n_freq];
        let mut max_log = f32::NEG_INFINITY;

        for t in 0..n_frames {
            let start = t * hop;
            for i in 0..n_fft {
                let sample = padded.get(start + i).copied().unwrap_or(0.0);
                windowed[i] = sample * self.hann[i];
            }

            for k in 0..n_freq {
                let cos_row = &self.dft_cos[k * n_fft..(k + 1) * n_fft];
                let sin_row = &self.dft_sin[k * n_fft..(k + 1) * n_fft];
                let mut re = 0.0f32;
                let mut im = 0.0f32;
                for i in 0..n_fft {
                    let w = windowed[i];
                    re += cos_row[i] * w;
                    im += sin_row[i] * w;
                }
                power[k] = re * re + im * im;
            }

            for m in 0..n_mels {
                let basis_row = &self.mel_basis[m * n_freq..(m + 1) * n_freq];
                let mut mel_e = 0.0f32;
                for k in 0..n_freq {
                    mel_e += basis_row[k] * power[k];
                }
                let log_v = mel_e.max(1e-10).log10();
                if log_v > max_log {
                    max_log = log_v;
                }
                data[m * n_frames + t] = log_v;
            }
        }

        // Whisper dynamic range clamp and affine normalization:
        // log_spec = max(log_spec, max_log - 8.0)
        // log_spec = (log_spec + 4.0) / 4.0
        let floor = max_log - 8.0;
        for v in &mut data {
            *v = (v.max(floor) + 4.0) / 4.0;
        }

        Ok(MelSpectrogram {
            n_mels,
            n_frames,
            data,
        })
    }

    /// Pads or trims `audio` to a 30-second Whisper chunk (480,000 samples) and extracts
    /// a `[n_mels, 3000]` log-mel spectrogram.
    pub fn extract_chunk_30s(&self, audio: &[f32]) -> Result<MelSpectrogram> {
        let padded = pad_or_trim(audio, WHISPER_CHUNK_SAMPLES);
        self.extract(&padded)
    }
}

/// Resamples mono f32 audio from 24 kHz to 16 kHz (exact 2:3 ratio) using a
/// Hann-windowed sinc lowpass anti-aliasing filter.
pub fn resample_24k_to_16k(audio_24k: &[f32]) -> Vec<f32> {
    if audio_24k.is_empty() {
        return Vec::new();
    }
    let out_len = (audio_24k.len() * 2) / 3;
    if out_len == 0 {
        return Vec::new();
    }

    // Half-width of the windowed-sinc kernel in input (24 kHz) samples.
    const HALF_TAPS: isize = 16;
    // Cutoff slightly below 8 kHz Nyquist of 16 kHz output (16/24 = 2/3, half-band = 1/3).
    const CUTOFF: f64 = 0.95 * (2.0 / 3.0);

    let n_in = audio_24k.len() as isize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let center = (i as f64) * 1.5; // 24000 / 16000 = 1.5
        let center_idx = center.floor() as isize;
        let mut acc = 0.0f64;
        let mut weight_sum = 0.0f64;

        for k in -HALF_TAPS..=HALF_TAPS {
            let src_idx = center_idx + k;
            if src_idx < 0 || src_idx >= n_in {
                continue;
            }
            let x = src_idx as f64 - center;
            let sinc = if x.abs() < 1e-9 {
                1.0
            } else {
                let px = PI * CUTOFF * x;
                px.sin() / px
            };
            // Hann window over [-HALF_TAPS, HALF_TAPS]
            let w_pos = (x + HALF_TAPS as f64) / (2.0 * HALF_TAPS as f64);
            let window = if (0.0..=1.0).contains(&w_pos) {
                0.5 * (1.0 - (2.0 * PI * w_pos).cos())
            } else {
                0.0
            };
            let w = sinc * window;
            acc += audio_24k[src_idx as usize] as f64 * w;
            weight_sum += w;
        }

        let sample = if weight_sum.abs() > 1e-12 {
            (acc / weight_sum) as f32
        } else {
            0.0
        };
        out.push(sample);
    }

    out
}

/// Resamples mono f32 audio from an arbitrary `src_rate` to `dst_rate` using
/// linear interpolation (or delegates to [`resample_24k_to_16k`] for 24 kHz -> 16 kHz).
pub fn resample_audio(audio: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if audio.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return audio.to_vec();
    }
    if src_rate == 24_000 && dst_rate == 16_000 {
        return resample_24k_to_16k(audio);
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((audio.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = audio[idx.min(audio.len() - 1)];
        let b = audio[(idx + 1).min(audio.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}
