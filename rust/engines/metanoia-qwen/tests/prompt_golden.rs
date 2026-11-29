#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Prompt id sequences against the qwen-oracle goldens, using the real talker tokenizer.
//! Ignored by default (needs the 947 MB talker GGUF via `METANOIA_MODEL_DIR`); run with
//! `cargo test -p metanoia-qwen -- --ignored`.

use std::path::PathBuf;

use metanoia_qwen::prompt::{icl_text_ids, inner_text_ids, ref_prompt_ids, text_prompt_ids};
use metanoia_qwen::{GgufFile, Tokenizer};

const PLAIN_TEXT: &str = "In the beginning God created the heavens and the earth.";
const TALKER: &str = "qwen-talker-0.6b-base-Q8_0.gguf";

fn golden_dir() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "tests", "golden"]
        .iter()
        .collect()
}

fn read_json(rel: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(golden_dir().join(rel)).expect("read golden");
    serde_json::from_str(&text).expect("parse golden")
}

fn ids_of(v: &serde_json::Value, key: &str) -> Vec<u32> {
    v[key]
        .as_array()
        .expect("ids array")
        .iter()
        .map(|x| u32::try_from(x.as_u64().expect("u64")).expect("u32"))
        .collect()
}

fn model_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

fn tokenizer() -> Tokenizer {
    let g = GgufFile::open(model_dir().join(TALKER)).expect("open talker gguf");
    Tokenizer::from_gguf(&g).expect("tokenizer")
}

#[test]
#[ignore = "needs the real GGUF models"]
fn plain_prompt_ids_match_golden() {
    let tok = tokenizer();
    let want = ids_of(&read_json("plain/prompt-ids.json"), "ids");
    assert_eq!(want.len(), 19);
    let got = text_prompt_ids(&tok, PLAIN_TEXT).expect("prompt ids");
    assert_eq!(got, want, "plain prompt ids differ");
}

#[test]
#[ignore = "needs the real GGUF models"]
fn plain_text_body_matches_bpe_golden() {
    let tok = tokenizer();
    let want = ids_of(&read_json("plain/bpe-text.json"), "ids");
    let wrapped = text_prompt_ids(&tok, PLAIN_TEXT).expect("prompt ids");
    assert_eq!(inner_text_ids(&wrapped), want.as_slice());
}

#[test]
#[ignore = "needs the real GGUF models"]
fn clone_prompt_ids_match_golden() {
    let tok = tokenizer();
    let case = read_json("clone_jordan/case.json");
    let ref_text = case["ref_text"].as_str().expect("ref_text");
    let case_text = case["text"].as_str().expect("text");
    assert_eq!(case_text, PLAIN_TEXT);

    let want_utt = ids_of(&read_json("clone_jordan/prompt-ids.json"), "ids");
    let got_utt = text_prompt_ids(&tok, case_text).expect("utt ids");
    assert_eq!(got_utt, want_utt, "clone utterance ids differ");

    let want_ref = ids_of(&read_json("clone_jordan/prompt-ref-ids.json"), "ids");
    let got_ref = ref_prompt_ids(&tok, ref_text).expect("ref ids");
    assert_eq!(got_ref, want_ref, "clone reference ids differ");

    let want_bpe_ref = ids_of(&read_json("clone_jordan/bpe-ref.json"), "ids");
    assert_eq!(inner_text_ids(&got_ref), want_bpe_ref.as_slice());

    let icl = icl_text_ids(&got_ref, &got_utt);
    assert_eq!(icl.len(), want_bpe_ref.len() + got_utt.len() - 8);
}
