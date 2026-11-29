//! Reference audio input: WAV parsing and sample-rate conversion.
//!
//! Mirrors qwentts.cpp `wav.h` (reader), `audio-io.h` (read path and mono
//! downmix) and `audio-resample.h` (torchaudio-compatible Hann-sinc resampler).
//! Only the read path is ported; the speaker-encoder path never writes audio.
//!
//! Differences from the C++ reader: channel counts above 2 are rejected (the C++
//! code mis-reads them), and parsing is done on the caller's byte slice without
//! any intermediate interleaved buffer.

use std::f64::consts::PI;
use std::path::Path;

use crate::{Error, Result};

/// Lowpass filter half-width in zero crossings (torchaudio `lowpass_filter_width`).
const RESAMPLE_LPFW: f64 = 6.0;
/// Fraction of the Nyquist band kept by the resampler (torchaudio `rolloff`).
const RESAMPLE_ROLLOFF: f64 = 0.99;

/// A decoded WAV file. `channels` holds one planar `Vec` per channel (one entry
/// for mono, two for stereo), all at `sample_rate`. Samples are normalized to
/// roughly [-1, 1].
#[derive(Debug, Clone, PartialEq)]
pub struct WavAudio {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

#[derive(Debug, Clone, Copy)]
struct Fmt {
    format: u16,
    channels: usize,
    sample_rate: u32,
    bits: u16,
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Config(format!("wav: {}", msg.into()))
}

fn u16_le(p: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([p[at], p[at + 1]])
}

fn u32_le(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]])
}

/// Parses a RIFF/WAVE buffer: PCM 16-bit, PCM 24-bit or IEEE float 32-bit,
/// classic or WAVE_FORMAT_EXTENSIBLE, mono or stereo, any sample rate.
pub fn parse_wav(data: &[u8]) -> Result<WavAudio> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(bad("not a RIFF/WAVE buffer"));
    }
    let mut fmt: Option<Fmt> = None;
    let mut pos = 12usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let mut size = u32_le(data, pos + 4) as usize;
        pos += 8;
        if pos + size > data.len() {
            size = data.len() - pos;
        }
        if id == b"fmt " && size >= 16 {
            let body = &data[pos..pos + size];
            let mut format = u16_le(body, 0);
            if format == 0xfffe && size >= 40 {
                // Collapse WAVE_FORMAT_EXTENSIBLE to its sub-format (1 = PCM, 3 = float).
                let sub = u16_le(body, 24);
                if sub == 1 || sub == 3 {
                    format = sub;
                }
            }
            fmt = Some(Fmt {
                format,
                channels: u16_le(body, 2) as usize,
                sample_rate: u32_le(body, 4),
                bits: u16_le(body, 14),
            });
        } else if id == b"data" {
            if let Some(f) = fmt {
                if f.channels == 0 || f.channels > 2 {
                    return Err(bad(format!("unsupported channel count {}", f.channels)));
                }
                return decode_data(&data[pos..pos + size], f);
            }
        }
        pos += size;
        if size & 1 == 1 {
            pos += 1;
        }
    }
    Err(bad("no audio data chunk after fmt"))
}

fn decode_data(body: &[u8], f: Fmt) -> Result<WavAudio> {
    let nch = f.channels;
    let (bytes_per_sample, decode): (usize, fn(&[u8]) -> f32) = match (f.format, f.bits) {
        (1, 16) => (2, |p| f32::from(i16::from_le_bytes([p[0], p[1]])) / 32768.0),
        (1, 24) => (3, |p| {
            // Sign-extend the 24-bit little-endian value.
            let mut u = u32::from(p[0]) | (u32::from(p[1]) << 8) | (u32::from(p[2]) << 16);
            if u & 0x0080_0000 != 0 {
                u |= 0xff00_0000;
            }
            (u as i32) as f32 / 8_388_608.0
        }),
        (3, 32) => (4, |p| f32::from_bits(u32_le(p, 0))),
        (fmt, bits) => {
            return Err(bad(format!(
                "unsupported format {fmt} with {bits} bits per sample"
            )))
        }
    };
    let frame_bytes = nch * bytes_per_sample;
    let n = body.len() / frame_bytes;
    let mut channels = vec![Vec::with_capacity(n); nch];
    for t in 0..n {
        for (c, plane) in channels.iter_mut().enumerate() {
            let at = t * frame_bytes + c * bytes_per_sample;
            plane.push(decode(&body[at..at + bytes_per_sample]));
        }
    }
    Ok(WavAudio {
        sample_rate: f.sample_rate,
        channels,
    })
}

/// Reads a WAV file from disk (see [`parse_wav`]).
pub fn read_wav(path: impl AsRef<Path>) -> Result<WavAudio> {
    let bytes = std::fs::read(path)?;
    parse_wav(&bytes)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a
}

/// Hann-sinc polyphase kernel, row-major `[newf][kernel_size]`, built in f64 and
/// stored as f32 exactly as `audio_resample_build_kernel` does.
fn build_kernel(orig: usize, newf: usize) -> (usize, usize, Vec<f32>) {
    let base_int = orig.min(newf);
    let base = base_int as f64 * RESAMPLE_ROLLOFF;
    let width = (RESAMPLE_LPFW * orig as f64 / base).ceil() as usize;
    let k_size = 2 * width + orig;
    let mut ker = vec![0f32; newf * k_size];
    let scale = base / orig as f64;
    let inv_o = 1.0 / orig as f64;
    let inv_n = 1.0 / newf as f64;
    for j in 0..newf {
        let t_off = (-(j as f64)) * inv_n;
        for k in 0..k_size {
            let idx_k = (k as f64 - width as f64) * inv_o;
            let mut t = (t_off + idx_k) * base;
            t = t.clamp(-RESAMPLE_LPFW, RESAMPLE_LPFW);
            let mut w = (t * PI / RESAMPLE_LPFW / 2.0).cos();
            w *= w;
            let tp = t * PI;
            let sinc = if tp == 0.0 { 1.0 } else { tp.sin() / tp };
            ker[j * k_size + k] = (sinc * w * scale) as f32;
        }
    }
    (width, k_size, ker)
}

/// Resamples one mono channel from `sr_in` to `sr_out` with the torchaudio-style
/// Hann-sinc kernel used by qwentts.cpp. Output length is `ceil(sr_out * n / sr_in)`.
/// Equal rates pass the input through unchanged.
pub fn resample(input: &[f32], sr_in: u32, sr_out: u32) -> Result<Vec<f32>> {
    if input.is_empty() || sr_in == 0 || sr_out == 0 {
        return Err(bad("resample: empty input or zero sample rate"));
    }
    if sr_in == sr_out {
        return Ok(input.to_vec());
    }
    let g = gcd(sr_in, sr_out);
    let orig = (sr_in / g) as usize;
    let newf = (sr_out / g) as usize;
    let (width, k_size, kernel) = build_kernel(orig, newf);

    let n_in = input.len();
    let target = (f64::from(sr_out) * n_in as f64 / f64::from(sr_in)).ceil() as usize;

    let np = n_in + 2 * width + orig;
    let mut padded = vec![0f32; np];
    padded[width..width + n_in].copy_from_slice(input);

    let n_per_chan = (np - k_size) / orig + 1;
    let total = n_per_chan * newf;
    let out_len = target.min(total);

    let mut out = vec![0f32; target];
    for (t_out, dst) in out.iter_mut().enumerate().take(out_len) {
        let chan = t_out % newf;
        let pos = t_out / newf;
        let w = &kernel[chan * k_size..(chan + 1) * k_size];
        let x = &padded[pos * orig..pos * orig + k_size];
        let mut sum = 0f32;
        for k in 0..k_size {
            sum += x[k] * w[k];
        }
        *dst = sum;
    }
    Ok(out)
}

/// Converts a decoded WAV to mono at `target_sr`: each channel is resampled,
/// then stereo is downmixed as `0.5 * (L + R)` (qwentts.cpp `audio_mono_from_planar`).
pub fn to_mono_at(wav: &WavAudio, target_sr: u32) -> Result<Vec<f32>> {
    let mut chans = Vec::with_capacity(wav.channels.len());
    for ch in &wav.channels {
        chans.push(resample(ch, wav.sample_rate, target_sr)?);
    }
    match chans.len() {
        1 => Ok(chans.swap_remove(0)),
        2 => {
            let (l, r) = (&chans[0], &chans[1]);
            Ok(l.iter().zip(r).map(|(a, b)| 0.5 * (a + b)).collect())
        }
        n => Err(bad(format!("{n} channels after decode"))),
    }
}

/// Reads a WAV file, resamples to `target_sr` and downmixes to mono
/// (qwentts.cpp `audio_read_mono`).
pub fn read_mono(path: impl AsRef<Path>, target_sr: u32) -> Result<Vec<f32>> {
    to_mono_at(&read_wav(path)?, target_sr)
}
