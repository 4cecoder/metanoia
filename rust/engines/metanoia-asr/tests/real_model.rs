#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]

//! Real-model smoke tests. They need the downloaded Whisper tiny GGUF + tokenizer, so they are
//! `#[ignore]`d; run with `WHISPER_DIR=<models/whisper> WHISPER_WAV=<file.wav> cargo test -p
//! metanoia-asr --test real_model -- --ignored --nocapture`.

use std::path::PathBuf;

use candle_core::Device;
use metanoia_asr::{resample_audio, AsrEngine, TranscribeOptions, WhisperAsr};

fn read_wav_16k(path: &str) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .map(|s| f32::from(s.unwrap()) / 32768.0)
            .collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().map(|s| s.unwrap()).collect(),
    };
    let mono: Vec<f32> = samples
        .chunks(spec.channels as usize)
        .map(|c| c.iter().sum::<f32>() / c.len() as f32)
        .collect();
    resample_audio(&mono, spec.sample_rate, 16_000)
}

#[test]
#[ignore = "needs the downloaded Whisper tiny GGUF (WHISPER_DIR) and a wav (WHISPER_WAV)"]
fn real_model_transcribes_wav() {
    let dir = PathBuf::from(std::env::var("WHISPER_DIR").expect("WHISPER_DIR"));
    let wav = std::env::var("WHISPER_WAV").expect("WHISPER_WAV");
    let asr = WhisperAsr::from_gguf_with_tokenizer(
        dir.join("model-tiny-q80.gguf"),
        dir.join("tokenizer-tiny.json"),
        &Device::Cpu,
    )
    .expect("load");
    let audio = read_wav_16k(&wav);
    let t0 = std::time::Instant::now();
    let tr = asr
        .transcribe(&audio, &TranscribeOptions::default())
        .expect("transcribe");
    println!(
        "secs={:.1} elapsed={:?}",
        audio.len() as f64 / 16000.0,
        t0.elapsed()
    );
    println!("TEXT: {}", tr.text);
    for w in &tr.words {
        println!("  {:6.2}-{:6.2} {}", w.start_s, w.end_s, w.word);
    }
}
