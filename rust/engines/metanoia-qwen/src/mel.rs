//! Log-mel spectrogram for the speaker encoder.
//!
//! Mirrors qwentts.cpp `audio-mel.h` and the reflect-pad step of
//! `speaker-encoder-extract.h`. The C++ version folds the DFT into two real
//! matmuls (cos and -sin matrices baked in f64 and cast to f32), so this port
//! does the same instead of using an FFT: real/imag spectra are dot products
//! against those matrices.
//!
//! Pipeline: reflect pad by `(n_fft - hop) / 2` -> periodic Hann frames ->
//! DFT matmuls -> `sqrt(re^2 + im^2 + 1e-9)` -> Slaney mel filterbank matmul
//! -> `ln(max(x, 1e-5))`.

use std::f64::consts::PI;

use crate::{Error, Result};

/// STFT / filterbank configuration (qwentts.cpp `AudioMelConfig`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MelConfig {
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop: usize,
    pub n_mels: usize,
    pub fmin: f32,
    pub fmax: f32,
}

/// Speaker-encoder front end: 24 kHz, n_fft 1024, hop 256, 128 mels, 0..12 kHz.
pub const SPEAKER_MEL: MelConfig = MelConfig {
    sample_rate: 24_000,
    n_fft: 1024,
    hop: 256,
    n_mels: 128,
    fmin: 0.0,
    fmax: 12_000.0,
};

impl MelConfig {
    /// Number of one-sided frequency bins, `n_fft / 2 + 1`.
    pub fn n_freq(&self) -> usize {
        self.n_fft / 2 + 1
    }

    /// Reflect-pad width used by the speaker encoder, `(n_fft - hop) / 2`.
    pub fn center_pad(&self) -> usize {
        (self.n_fft - self.hop) / 2
    }
}

/// Periodic Hann window: `0.5 * (1 - cos(2 pi i / N))`, cosine in f64 then cast.
pub fn hann_periodic(n_fft: usize) -> Vec<f32> {
    (0..n_fft)
        .map(|i| {
            let c = (2.0 * PI * i as f64 / n_fft as f64).cos() as f32;
            0.5f32 * (1.0f32 - c)
        })
        .collect()
}

/// Real and imaginary DFT matrices, each row-major `[n_freq][n_fft]`:
/// `re[k][n] = cos(2 pi k n / N)`, `im[k][n] = -sin(2 pi k n / N)`.
pub fn dft_matrices(n_fft: usize) -> (Vec<f32>, Vec<f32>) {
    let n_freq = n_fft / 2 + 1;
    let mut re = vec![0f32; n_freq * n_fft];
    let mut im = vec![0f32; n_freq * n_fft];
    for k in 0..n_freq {
        for n in 0..n_fft {
            let th = 2.0 * PI * k as f64 * n as f64 / n_fft as f64;
            re[k * n_fft + n] = th.cos() as f32;
            im[k * n_fft + n] = (-th.sin()) as f32;
        }
    }
    (re, im)
}

fn hz_to_mel(hz: f32) -> f32 {
    // Slaney scale: linear below 1 kHz, logarithmic above (librosa default).
    const F_MIN: f32 = 0.0;
    let f_sp = 200.0f32 / 3.0;
    let min_log_hz = 1000.0f32;
    let min_log_mel = (min_log_hz - F_MIN) / f_sp;
    let logstep = 6.4f32.ln() / 27.0f32;
    if hz < min_log_hz {
        (hz - F_MIN) / f_sp
    } else {
        min_log_mel + (hz / min_log_hz).ln() / logstep
    }
}

fn mel_to_hz(mel: f32) -> f32 {
    const F_MIN: f32 = 0.0;
    let f_sp = 200.0f32 / 3.0;
    let min_log_hz = 1000.0f32;
    let min_log_mel = (min_log_hz - F_MIN) / f_sp;
    let logstep = 6.4f32.ln() / 27.0f32;
    if mel < min_log_mel {
        F_MIN + f_sp * mel
    } else {
        min_log_hz * (logstep * (mel - min_log_mel)).exp()
    }
}

/// Slaney-normalized triangular mel filterbank, row-major `[n_mels][n_freq]`
/// (qwentts.cpp `audio_mel_compute_constants`, which matches
/// `librosa.filters.mel(htk=False, norm="slaney")`).
pub fn mel_filterbank(cfg: &MelConfig) -> Vec<f32> {
    let n_freq = cfg.n_freq();
    let fmax = if cfg.fmax <= 0.0 {
        cfg.sample_rate as f32 * 0.5
    } else {
        cfg.fmax
    };
    let mmin = hz_to_mel(cfg.fmin);
    let mmax = hz_to_mel(fmax);
    let mel_pts: Vec<f32> = (0..cfg.n_mels + 2)
        .map(|i| mmin + (mmax - mmin) * i as f32 / (cfg.n_mels + 1) as f32)
        .collect();
    let hz_pts: Vec<f32> = mel_pts.iter().map(|&m| mel_to_hz(m)).collect();
    let fft_freqs: Vec<f32> = (0..n_freq)
        .map(|k| k as f32 * cfg.sample_rate as f32 / cfg.n_fft as f32)
        .collect();

    let mut basis = vec![0f32; cfg.n_mels * n_freq];
    for m in 0..cfg.n_mels {
        let lo = hz_pts[m];
        let md = hz_pts[m + 1];
        let hi = hz_pts[m + 2];
        let enorm = 2.0f32 / (hi - lo);
        for (k, &f) in fft_freqs.iter().enumerate() {
            let up = (f - lo) / (md - lo);
            let down = (hi - f) / (hi - md);
            let mut w = up.min(down);
            if w < 0.0 {
                w = 0.0;
            }
            basis[m * n_freq + k] = w * enorm;
        }
    }
    basis
}

/// Dot product with eight independent partial sums (auto-vectorizes; the
/// summation order differs from ggml's SIMD kernels, which is within float noise).
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let mut acc = [0f32; 8];
    let chunks = n / 8;
    for c in 0..chunks {
        for l in 0..8 {
            acc[l] += a[c * 8 + l] * b[c * 8 + l];
        }
    }
    let mut sum = ((acc[0] + acc[4]) + (acc[1] + acc[5])) + ((acc[2] + acc[6]) + (acc[3] + acc[7]));
    for i in chunks * 8..n {
        sum += a[i] * b[i];
    }
    sum
}

/// Reflect-pads a 1-D signal by `pad` samples on each side, without repeating
/// the edge sample (PyTorch `mode="reflect"`).
pub fn reflect_pad_1d(x: &[f32], pad: usize) -> Result<Vec<f32>> {
    let n = x.len();
    if n < pad + 1 {
        return Err(Error::Config(format!(
            "reflect pad {pad} needs at least {} samples, got {n}",
            pad + 1
        )));
    }
    let mut out = Vec::with_capacity(n + 2 * pad);
    out.extend((0..pad).map(|i| x[pad - i]));
    out.extend_from_slice(x);
    out.extend((0..pad).map(|i| x[n - 2 - i]));
    Ok(out)
}

/// Precomputed constants for one [`MelConfig`]: Hann window, DFT matrices and
/// mel filterbank.
#[derive(Debug, Clone)]
pub struct MelConstants {
    pub cfg: MelConfig,
    pub hann: Vec<f32>,
    pub dft_real: Vec<f32>,
    pub dft_imag: Vec<f32>,
    pub mel_basis: Vec<f32>,
}

impl MelConstants {
    pub fn new(cfg: MelConfig) -> Self {
        let (dft_real, dft_imag) = dft_matrices(cfg.n_fft);
        Self {
            cfg,
            hann: hann_periodic(cfg.n_fft),
            dft_real,
            dft_imag,
            mel_basis: mel_filterbank(&cfg),
        }
    }

    /// Log-mel of an already reflect-padded signal. Output is row-major
    /// `[n_frames][n_mels]`, the layout of the C++ `mel-spk` tensor
    /// (ggml ne = (n_mels, n_frames)).
    pub fn log_mel(&self, padded: &[f32]) -> Result<Vec<f32>> {
        let cfg = &self.cfg;
        let (n_fft, hop, n_mels) = (cfg.n_fft, cfg.hop, cfg.n_mels);
        let n_freq = cfg.n_freq();
        if padded.len() < n_fft {
            return Err(Error::Config(format!(
                "mel: signal of {} samples is shorter than n_fft {n_fft}",
                padded.len()
            )));
        }
        let n_frames = (padded.len() - n_fft) / hop + 1;
        let mut out = vec![0f32; n_frames * n_mels];
        let mut frame = vec![0f32; n_fft];
        let mut mag = vec![0f32; n_freq];
        for t in 0..n_frames {
            let src = &padded[t * hop..t * hop + n_fft];
            for ((f, &x), &h) in frame.iter_mut().zip(src).zip(&self.hann) {
                *f = x * h;
            }
            for k in 0..n_freq {
                let re = dot(&self.dft_real[k * n_fft..(k + 1) * n_fft], &frame);
                let im = dot(&self.dft_imag[k * n_fft..(k + 1) * n_fft], &frame);
                // ggml: sqrt(scale_bias(re^2 + im^2, 1.0, 1e-9))
                let power = (re * re + im * im) * 1.0 + 1e-9;
                mag[k] = power.sqrt();
            }
            for m in 0..n_mels {
                let v = dot(&self.mel_basis[m * n_freq..(m + 1) * n_freq], &mag);
                out[t * n_mels + m] = v.max(1e-5).ln();
            }
        }
        Ok(out)
    }
}

/// Speaker-encoder mel front end: reflect-pads the 24 kHz waveform by
/// `(n_fft - hop) / 2` and returns `[n_frames][128]` log-mel values.
pub fn speaker_log_mel(audio_24k: &[f32]) -> Result<Vec<f32>> {
    let consts = MelConstants::new(SPEAKER_MEL);
    let padded = reflect_pad_1d(audio_24k, SPEAKER_MEL.center_pad())?;
    consts.log_mel(&padded)
}
