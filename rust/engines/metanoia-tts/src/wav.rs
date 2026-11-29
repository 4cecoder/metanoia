//! WAV reading, linear resampling to 24 kHz, and 16-bit PCM writing.

use crate::{Error, Result};
use std::io::{Cursor, Read, Seek, Write};
use std::path::Path;

/// Sample rate of all engine output.
pub const OUTPUT_SAMPLE_RATE: u32 = 24_000;

/// Decodes WAV bytes into mono `f32` samples and the source sample rate.
pub fn decode_bytes(bytes: &[u8]) -> Result<(Vec<f32>, u32)> {
    read_from(Cursor::new(bytes))
}

/// Reads a WAV file into mono `f32` samples and its sample rate.
pub fn read_mono_f32(path: &Path) -> Result<(Vec<f32>, u32)> {
    let file = std::fs::File::open(path)?;
    read_from(std::io::BufReader::new(file))
}

/// Reads a WAV file and returns mono `f32` samples at [`OUTPUT_SAMPLE_RATE`].
pub fn load_mono_24k(path: &Path) -> Result<(Vec<f32>, u32)> {
    let (samples, rate) = read_mono_f32(path)?;
    Ok((
        resample_linear(&samples, rate, OUTPUT_SAMPLE_RATE),
        OUTPUT_SAMPLE_RATE,
    ))
}

fn read_from<R: Read + Seek>(reader: R) -> Result<(Vec<f32>, u32)> {
    let mut wav = hound::WavReader::new(reader)?;
    let spec = wav.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let shift = spec
                .bits_per_sample
                .checked_sub(1)
                .ok_or_else(|| Error::Voice {
                    voice: String::new(),
                    reason: "WAV has zero bits per sample".into(),
                })?;
            let scale = 1.0 / (1i64 << shift) as f32;
            wav.samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<std::result::Result<_, _>>()?
        }
    };
    let channels = usize::from(spec.channels.max(1));
    let mono = interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok((mono, spec.sample_rate))
}

/// Linear-interpolation resampler. Returns the input unchanged when the rates
/// match. The output length is `round(len * to / from)`.
pub fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() || from == 0 {
        return input.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let out_len = ((input.len() as f64) * f64::from(to) / f64::from(from)).round() as usize;
    let last = input.len() - 1;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let idx = (pos.floor() as usize).min(last);
            let next = (idx + 1).min(last);
            let frac = (pos - idx as f64) as f32;
            input[idx] + (input[next] - input[idx]) * frac
        })
        .collect()
}

/// Encodes mono `f32` samples as a 16-bit PCM WAV byte buffer.
pub fn encode_pcm16(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    write_pcm16(&mut cursor, samples, sample_rate)?;
    Ok(cursor.into_inner())
}

/// Writes mono `f32` samples as a 16-bit PCM WAV to `writer`.
pub fn write_pcm16<W: Write + Seek>(writer: W, samples: &[f32], sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav = hound::WavWriter::new(writer, spec)?;
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        wav.write_sample((clamped * 32_767.0).round() as i16)?;
    }
    wav.finalize()?;
    Ok(())
}
