//! Real-model checks. Ignored by default; run with
//! `cargo test -p metanoia-qwen -- --ignored`. Models come from `METANOIA_MODEL_DIR`
//! (default: the Application Support models/qwen3 directory).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use candle_core::Device;
use metanoia_qwen::{CodecConfig, GgufFile, TalkerConfig, Tokenizer};

const SENTENCE: &str = "In the beginning God created the heavens and the earth.";
const TALKER: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
const CODEC: &str = "qwen-tokenizer-12hz-Q8_0.gguf";

fn model_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

#[test]
#[ignore = "needs the real GGUF models"]
fn talker_config_from_real_gguf() {
    let g = GgufFile::open(model_dir().join(TALKER)).expect("open talker gguf");
    let cfg = TalkerConfig::from_gguf(&g).expect("talker config");
    println!("{}", serde_json::to_string_pretty(&cfg).unwrap());
    assert_eq!(cfg.num_hidden_layers, 28);
    assert_eq!(cfg.num_attention_heads, 16);
    assert_eq!(cfg.num_key_value_heads, 8);
    assert_eq!(cfg.head_dim, 128);
    assert_eq!(cfg.hidden_size, 1024);
    assert_eq!(cfg.mrope_section, [24, 20, 20]);
    assert!(cfg.mrope_interleaved);
    // A quantized weight loads with the shape the talker expects.
    let q = g
        .load_qtensor("talker.blk.0.attn_q.weight", &Device::Cpu)
        .expect("q_proj");
    assert_eq!(q.shape().dims()[1], cfg.hidden_size as usize);
}

#[test]
#[ignore = "needs the real GGUF models"]
fn codec_config_from_real_gguf() {
    let g = GgufFile::open(model_dir().join(CODEC)).expect("open codec gguf");
    let cfg = CodecConfig::from_gguf(&g).expect("codec config");
    println!("{}", serde_json::to_string_pretty(&cfg).unwrap());
    assert!(cfg.decoder.num_semantic_quantizers <= cfg.decoder.num_quantizers);
    assert!(cfg.decoder.codebook_size > 0);
    assert_eq!(cfg.encoder.codebook_size, cfg.decoder.codebook_size);
}

#[test]
#[ignore = "needs the real GGUF models"]
fn tokenizes_sentence_from_real_gguf() {
    let g = GgufFile::open(model_dir().join(TALKER)).expect("open talker gguf");
    let tok = Tokenizer::from_gguf(&g).expect("tokenizer");
    let ids = tok.encode(SENTENCE, true);
    println!(
        "vocab={} merges={} eos={:?}",
        tok.vocab_size(),
        tok.merge_count(),
        tok.eos_id()
    );
    println!("ids={ids:?}");
    assert_eq!(tok.eos_id(), Some(151_643));
    assert_eq!(ids.last().copied(), tok.eos_id());
    // Round trip: decoding the text ids gives back the sentence exactly.
    let body = &ids[..ids.len() - 1];
    assert_eq!(tok.decode(body), SENTENCE);
}
