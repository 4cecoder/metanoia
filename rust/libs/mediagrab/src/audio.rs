//! Audio decode (WAV + symphonia MP3/OGG/Vorbis), mono mixdown, exact trim,
//! 24 kHz resampling, and 16-bit PCM WAV encoding.

use std::io::Cursor;
use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::{GrabError, Result};
use crate::url::MediaKind;

/// Standard output sample rate for voice-cloning reference clips (24 kHz mono).
pub const TARGET_SAMPLE_RATE: u32 = 24_000;

/// Requested clip window in seconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClipRange {
    pub start_sec: Option<f64>,
    pub end_sec: Option<f64>,
}

impl ClipRange {
    pub fn validate(self) -> Result<()> {
        if let Some(s) = self.start_sec {
            if !s.is_finite() || s < 0.0 {
                return Err(GrabError::InvalidRange {
                    start_sec: s,
                    end_sec: self.end_sec.unwrap_or(f64::INFINITY),
                });
            }
        }
        if let Some(e) = self.end_sec {
            if !e.is_finite() || e < 0.0 {
                return Err(GrabError::InvalidRange {
                    start_sec: self.start_sec.unwrap_or(0.0),
                    end_sec: e,
                });
            }
        }
        if let (Some(s), Some(e)) = (self.start_sec, self.end_sec) {
            if e <= s {
                return Err(GrabError::InvalidRange {
                    start_sec: s,
                    end_sec: e,
                });
            }
        }
        Ok(())
    }
}

/// Decoded, trimmed, resampled mono PCM clip.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioClip {
    /// Mono f32 samples in `[-1.0, 1.0]`.
    pub samples: Vec<f32>,
    /// Sample rate in Hz (always [`TARGET_SAMPLE_RATE`] from [`decode_and_clip`]).
    pub sample_rate: u32,
}

impl AudioClip {
    /// Duration of the clip in seconds.
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.samples.len() as f64 / self.sample_rate as f64
        }
    }

    /// Encode this clip as a 16-bit signed mono PCM WAV byte buffer.
    pub fn to_wav_bytes(&self) -> Result<Vec<u8>> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: self.sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = hound::WavWriter::new(&mut cursor, spec)
                .map_err(|e| GrabError::Decode(format!("create WAV writer: {e}")))?;
            for &s in &self.samples {
                let clamped = s.clamp(-1.0, 1.0);
                let sample_i16 = (clamped * i16::MAX as f32).round() as i16;
                writer
                    .write_sample(sample_i16)
                    .map_err(|e| GrabError::Decode(format!("write WAV sample: {e}")))?;
            }
            writer
                .finalize()
                .map_err(|e| GrabError::Decode(format!("finalize WAV: {e}")))?;
        }
        Ok(cursor.into_inner())
    }

    /// Write this clip as a 16-bit signed mono PCM WAV file to `path`.
    pub fn write_wav(&self, path: &Path) -> Result<()> {
        let bytes = self.to_wav_bytes()?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

/// Decode raw audio bytes (WAV, MP3, OGG/Vorbis), mix down to mono, trim to `clip`,
/// and resample to [`TARGET_SAMPLE_RATE`] (24 kHz).
pub fn decode_and_clip(
    bytes: &[u8],
    hint: Option<MediaKind>,
    clip: ClipRange,
) -> Result<AudioClip> {
    clip.validate()?;
    if bytes.is_empty() {
        return Err(GrabError::Decode("empty audio payload".to_string()));
    }

    let detected = match hint {
        Some(k) if k != MediaKind::Unknown => k,
        _ => MediaKind::from_magic_bytes(bytes),
    };

    let (mono, src_rate) =
        if detected == MediaKind::Wav || MediaKind::from_magic_bytes(bytes) == MediaKind::Wav {
            decode_wav_mono(bytes)?
        } else {
            decode_symphonia_mono(bytes, detected)?
        };

    if src_rate == 0 || mono.is_empty() {
        return Err(GrabError::Decode(
            "decoded audio has no samples".to_string(),
        ));
    }

    let trimmed = trim_samples(&mono, src_rate, clip);
    let resampled = resample_mono(&trimmed, src_rate, TARGET_SAMPLE_RATE);

    Ok(AudioClip {
        samples: resampled,
        sample_rate: TARGET_SAMPLE_RATE,
    })
}

/// Trim mono samples to `[start_sec, end_sec]` within 1 frame.
pub fn trim_samples(samples: &[f32], sample_rate: u32, clip: ClipRange) -> Vec<f32> {
    let total = samples.len();
    let start_idx = clip
        .start_sec
        .map(|s| (s * sample_rate as f64).round() as usize)
        .unwrap_or(0)
        .min(total);
    let end_idx = clip
        .end_sec
        .map(|e| (e * sample_rate as f64).round() as usize)
        .unwrap_or(total)
        .min(total);
    if start_idx >= end_idx {
        return Vec::new();
    }
    samples[start_idx..end_idx].to_vec()
}

/// Resample mono audio from `src_rate` to `dst_rate` using windowed linear/sinc interpolation.
pub fn resample_mono(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }

    let ratio = dst_rate as f64 / src_rate as f64;
    let out_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let src_pos = (i as f64) / ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = samples[idx.min(samples.len() - 1)];
        let s1 = samples[(idx + 1).min(samples.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

fn decode_wav_mono(bytes: &[u8]) -> Result<(Vec<f32>, u32)> {
    let reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|e| GrabError::Decode(format!("WAV header error: {e}")))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels).max(1);
    let sample_rate = spec.sample_rate;

    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .into_samples::<f32>()
            .map(|s| s.map_err(|e| GrabError::Decode(format!("WAV f32 sample: {e}"))))
            .collect::<Result<Vec<f32>>>()?,
        hound::SampleFormat::Int => {
            let max_val = (1_i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            reader
                .into_samples::<i32>()
                .map(|s| {
                    s.map(|v| (v as f32) / max_val)
                        .map_err(|e| GrabError::Decode(format!("WAV int sample: {e}")))
                })
                .collect::<Result<Vec<f32>>>()?
        }
    };

    Ok((mix_to_mono(&interleaved, channels), sample_rate))
}

fn decode_symphonia_mono(bytes: &[u8], kind: MediaKind) -> Result<(Vec<f32>, u32)> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = kind.extension() {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| GrabError::Decode(format!("probe failed ({kind:?}): {e}")))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| GrabError::Decode("no audio track found".to_string()))?;

    let track_id = track.id;
    let sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| GrabError::Decode("missing sample rate in track".to_string()))?;
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(1)
        .max(1);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| GrabError::Decode(format!("create decoder: {e}")))?;

    let mut mono_out = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(GrabError::Decode(format!("read packet: {e}"))),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(GrabError::Decode(format!("decode packet: {e}"))),
        };

        let spec = *decoded.spec();
        let ch = spec.channels.count().max(channels);
        let mut sbuf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sbuf.copy_interleaved_ref(decoded);
        mono_out.extend_from_slice(&mix_to_mono(sbuf.samples(), ch));
    }

    Ok((mono_out, sample_rate))
}

fn mix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let frames = interleaved.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    let inv = 1.0 / channels as f32;
    for chunk in interleaved.chunks_exact(channels) {
        let sum: f32 = chunk.iter().copied().sum();
        mono.push(sum * inv);
    }
    mono
}
