//! Pure-Rust on-device Edge LLM runner (`Qwen3-0.6B-Q4_K_M` 378 MB / `Qwen3-1.7B-Q4_K_M` 1.03 GB)
//! powered by `candle-transformers::models::quantized_qwen3::ModelWeights` + `metanoia-qwen` GGUF BPE.
//!
//! Runs 100% offline with `/no_think` mode for crisp, low-latency spoken replies strictly grounded
//! in the active Bible verse + Greek NT/LXX interlinear + Strong's lexicon.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use candle_transformers::models::quantized_qwen3::ModelWeights;
use metanoia_qwen::bpe::Tokenizer;
use metanoia_qwen::gguf::GgufFile;

use crate::{build_greek_system_prompt, offline_greek_reply, TutorContext};

const IM_END_ID: u32 = 151_645;
const ENDOFTEXT_ID: u32 = 151_643;
const MAX_NEW_TOKENS: usize = 96;

/// Candidate Edge LLM GGUF filenames in preference order (fastest under-1GB model first).
pub const EDGE_LLM_FILES: &[&str] = &["Qwen3-0.6B-Q4_K_M.gguf", "Qwen3-1.7B-Q4_K_M.gguf"];

struct LoadedEdgeLlm {
    path: PathBuf,
    device: Device,
    model: ModelWeights,
    tokenizer: Tokenizer,
}

fn cached_llm() -> &'static Mutex<Option<LoadedEdgeLlm>> {
    static CELL: OnceLock<Mutex<Option<LoadedEdgeLlm>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Finds the first installed Edge LLM GGUF inside `models_dir` (or `models_dir/llm`).
pub fn find_installed_edge_llm(models_dir: &Path) -> Option<PathBuf> {
    for dir in [models_dir.to_path_buf(), models_dir.join("llm")] {
        for name in EDGE_LLM_FILES {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn select_device() -> Device {
    #[cfg(feature = "metal")]
    {
        if let Ok(dev) = Device::new_metal(0) {
            return dev;
        }
    }
    Device::Cpu
}

fn load_model(path: &Path) -> Result<LoadedEdgeLlm, String> {
    let device = select_device();
    let gguf_meta = GgufFile::open(path).map_err(|e| format!("gguf open failed: {e}"))?;
    let tokenizer =
        Tokenizer::from_gguf(&gguf_meta).map_err(|e| format!("gguf tokenizer failed: {e}"))?;
    drop(gguf_meta);

    let mut file = File::open(path).map_err(|e| format!("file open failed: {e}"))?;
    let ct =
        gguf_file::Content::read(&mut file).map_err(|e| format!("gguf header read failed: {e}"))?;
    let model = ModelWeights::from_gguf(ct, &mut file, &device)
        .map_err(|e| format!("qwen3 weights load failed: {e}"))?;

    Ok(LoadedEdgeLlm {
        path: path.to_path_buf(),
        device,
        model,
        tokenizer,
    })
}

fn strip_think_tags(raw: &str) -> String {
    let mut out = raw.to_owned();
    while let Some(start) = out.find("<think>") {
        if let Some(end) = out[start..].find("</think>") {
            out.replace_range(start..start + end + "</think>".len(), "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out.trim().to_owned()
}

/// Runs a single verse-grounded conversational turn using an installed pure-Rust Qwen3 GGUF.
pub fn generate_reply(
    model_path: &Path,
    ctx: &TutorContext,
    user_question: &str,
) -> Result<String, String> {
    let mut guard = cached_llm()
        .lock()
        .map_err(|_| "edge LLM lock poisoned".to_string())?;
    let needs_load = guard
        .as_ref()
        .is_none_or(|loaded| loaded.path != model_path);
    if needs_load {
        *guard = Some(load_model(model_path)?);
    }
    let Some(loaded) = guard.as_mut() else {
        return Err("edge LLM failed to initialize".to_string());
    };

    loaded.model.clear_kv_cache();
    let sys = build_greek_system_prompt(ctx);
    // Qwen3 ChatML format with /no_think for immediate, low-latency spoken replies.
    let prompt = format!(
        "<|im_start|>system\n{sys}\nRespond in 1 to 2 warm, natural spoken sentences with zero markdown, zero parenthetical Strong's codes, and plain English pronunciation.<|im_end|>\n\
         <|im_start|>user\n/no_think\n{user_question}<|im_end|>\n\
         <|im_start|>assistant\n<think>\n\n</think>\n"
    );

    let prompt_ids: Vec<u32> = loaded.tokenizer.encode(&prompt, false);
    if prompt_ids.is_empty() {
        return Err("empty prompt tokens".to_string());
    }

    let input = Tensor::new(prompt_ids.as_slice(), &loaded.device)
        .and_then(|t| t.unsqueeze(0))
        .map_err(|e| format!("prompt tensor failed: {e}"))?;
    let mut logits = loaded
        .model
        .forward(&input, 0)
        .map_err(|e| format!("prefill forward failed: {e}"))?;
    let mut generated: Vec<u32> = Vec::with_capacity(MAX_NEW_TOKENS);

    for pos in (prompt_ids.len()..).take(MAX_NEW_TOKENS) {
        let next_token = argmax_token(&logits)?;
        if next_token == IM_END_ID || next_token == ENDOFTEXT_ID {
            break;
        }
        generated.push(next_token);
        let step_in = Tensor::new(&[next_token], &loaded.device)
            .and_then(|t| t.unsqueeze(0))
            .map_err(|e| format!("step tensor failed: {e}"))?;
        logits = loaded
            .model
            .forward(&step_in, pos)
            .map_err(|e| format!("decode forward failed: {e}"))?;
    }

    let text = loaded.tokenizer.decode(&generated);
    let cleaned = strip_think_tags(&text);
    if cleaned.is_empty() {
        Err("edge LLM returned empty reply".to_string())
    } else {
        Ok(cleaned)
    }
}

fn argmax_token(logits: &Tensor) -> Result<u32, String> {
    let flat = logits
        .squeeze(0)
        .and_then(|t| {
            if t.dims().len() == 2 {
                let last = t.dim(0)?.saturating_sub(1);
                t.get(last)
            } else {
                Ok(t)
            }
        })
        .and_then(|t| t.to_vec1::<f32>())
        .map_err(|e| format!("logits read failed: {e}"))?;
    let mut best_idx = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &v) in flat.iter().enumerate() {
        if v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    u32::try_from(best_idx).map_err(|_| "token id overflow".to_string())
}

/// Streams a verse-grounded conversational turn clause-by-clause from a pure-Rust Qwen3 GGUF,
/// checking `cancel` on every generated token for sub-20ms barge-in interruption.
pub fn generate_reply_streaming<F>(
    model_path: &Path,
    ctx: &TutorContext,
    user_question: &str,
    cancel: &crate::realtime::CancelToken,
    mut on_clause: F,
) -> Result<(), String>
where
    F: FnMut(&str),
{
    if cancel.is_cancelled() {
        return Ok(());
    }
    let mut guard = cached_llm()
        .lock()
        .map_err(|_| "edge LLM lock poisoned".to_string())?;
    let needs_load = guard
        .as_ref()
        .is_none_or(|loaded| loaded.path != model_path);
    if needs_load {
        *guard = Some(load_model(model_path)?);
    }
    let Some(loaded) = guard.as_mut() else {
        return Err("edge LLM failed to initialize".to_string());
    };

    loaded.model.clear_kv_cache();
    let sys = build_greek_system_prompt(ctx);
    let prompt = format!(
        "<|im_start|>system\n{sys}\nRespond in 1 to 2 warm, natural spoken sentences with zero markdown, zero parenthetical Strong's codes, and plain English pronunciation.<|im_end|>\n\
         <|im_start|>user\n/no_think\n{user_question}<|im_end|>\n\
         <|im_start|>assistant\n<think>\n\n</think>\n"
    );

    let prompt_ids: Vec<u32> = loaded.tokenizer.encode(&prompt, false);
    if prompt_ids.is_empty() {
        return Err("empty prompt tokens".to_string());
    }

    let input = Tensor::new(prompt_ids.as_slice(), &loaded.device)
        .and_then(|t| t.unsqueeze(0))
        .map_err(|e| format!("prompt tensor failed: {e}"))?;
    let mut logits = loaded
        .model
        .forward(&input, 0)
        .map_err(|e| format!("prefill forward failed: {e}"))?;

    let mut acc = crate::realtime::ClauseAccumulator::new();
    let mut emitted_any = false;

    for pos in (prompt_ids.len()..).take(MAX_NEW_TOKENS) {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let next_token = argmax_token(&logits)?;
        if next_token == IM_END_ID || next_token == ENDOFTEXT_ID {
            break;
        }
        let piece = loaded.tokenizer.decode(&[next_token]);
        if let Some(clause) = acc.push_token(&piece) {
            emitted_any = true;
            on_clause(&clause);
        }
        if cancel.is_cancelled() {
            return Ok(());
        }
        let step_in = Tensor::new(&[next_token], &loaded.device)
            .and_then(|t| t.unsqueeze(0))
            .map_err(|e| format!("step tensor failed: {e}"))?;
        logits = loaded
            .model
            .forward(&step_in, pos)
            .map_err(|e| format!("decode forward failed: {e}"))?;
    }

    if !cancel.is_cancelled() {
        if let Some(tail) = acc.finish() {
            emitted_any = true;
            on_clause(&tail);
        }
    }
    if emitted_any || cancel.is_cancelled() {
        Ok(())
    } else {
        Err("edge LLM returned empty reply".to_string())
    }
}

/// Answers a spoken/typed question using the installed pure-Rust `Qwen3-0.6B`/`1.7B` GGUF if
/// present in `models_dir`, falling back seamlessly to our humanized instant offline Greek tutor.
pub fn answer_with_edge_llm(models_dir: &Path, ctx: &TutorContext, question: &str) -> String {
    if let Some(model_path) = find_installed_edge_llm(models_dir) {
        if let Ok(reply) = generate_reply(&model_path, ctx, question) {
            return reply;
        }
    }
    offline_greek_reply(ctx, question)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_think_tags_cleans_qwen3_reasoning_blocks() {
        assert_eq!(
            strip_think_tags("<think>\nreasoning here\n</think>\nIn John 3:16, agape means love."),
            "In John 3:16, agape means love."
        );
        assert_eq!(
            strip_think_tags("Plain reply with no tags."),
            "Plain reply with no tags."
        );
    }
}
