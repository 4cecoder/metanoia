//! Talker prompt builder: id-sequence part of qwentts.cpp `src/prompt-builder.h`.
//!
//! Covers the chat-wrapped text ids (plain TTS and the in-context voice clone
//! reference), the ICL text stream slicing, and the codec prefill list
//! (think / language / speaker slots). Embedding projection and the
//! prefill/trailing layout live in the talker module and are not here.

use crate::bpe::Tokenizer;
use crate::{Error, Result};

/// Chat wrap prefix used for both the utterance and the ICL reference.
pub const ASSISTANT_PREFIX: &str = "<|im_start|>assistant\n";
/// Chat wrap suffix: closes the assistant turn and opens the next assistant turn.
pub const ASSISTANT_SUFFIX: &str = "<|im_end|>\n<|im_start|>assistant\n";
/// Ids dropped from the front of a wrapped sequence (role tokens).
pub const HEAD_TOKENS: usize = 3;
/// Ids dropped from the back of a wrapped sequence (`<|im_end|>\n<|im_start|>assistant\n`).
pub const TAIL_TOKENS: usize = 5;
/// Minimum wrapped length accepted by prompt-builder.h (`ids.size() < 8` is fatal).
pub const MIN_WRAPPED_TOKENS: usize = 8;

/// Codec control ids read from the talker GGUF (`pt->codec_specials`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecSpecials {
    pub pad_id: u32,
    pub bos_id: u32,
    pub eos_id: u32,
    pub think_id: u32,
    pub nothink_id: u32,
    pub think_bos_id: u32,
    pub think_eos_id: u32,
}

/// One codec prefill slot. `Speaker` is the C++ `-2` sentinel: the embedding is
/// the reference speaker vector instead of a codec-table lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecSlot {
    Token(u32),
    RefSpeaker,
}

/// Wraps an utterance in the chat template exactly as prompt-builder.h does.
pub fn wrap_assistant(body: &str) -> String {
    let mut s = String::with_capacity(body.len() + 64);
    s.push_str(ASSISTANT_PREFIX);
    s.push_str(body);
    s.push_str(ASSISTANT_SUFFIX);
    s
}

/// Tokenizes the chat-wrapped text with `add_eos = false` and checks the minimum length.
pub fn wrapped_ids(tok: &Tokenizer, body: &str) -> Result<Vec<u32>> {
    let ids = tok.encode(&wrap_assistant(body), false);
    if ids.len() < MIN_WRAPPED_TOKENS {
        return Err(Error::Config(format!(
            "tokenized prompt too short ({} tokens)",
            ids.len()
        )));
    }
    Ok(ids)
}

/// Talker text ids for plain TTS (`prompt_ids` in prompt-builder.h).
pub fn text_prompt_ids(tok: &Tokenizer, utterance: &str) -> Result<Vec<u32>> {
    let ids = wrapped_ids(tok, utterance)?;
    if ids.len() <= HEAD_TOKENS + TAIL_TOKENS {
        return Err(Error::Config("no utterance text in prompt".into()));
    }
    Ok(ids)
}

/// Reference ids for the ICL clone (`ref_ids`): same wrap as the utterance.
pub fn ref_prompt_ids(tok: &Tokenizer, ref_text: &str) -> Result<Vec<u32>> {
    let ids = wrapped_ids(tok, ref_text)?;
    if ids.len() <= HEAD_TOKENS + TAIL_TOKENS {
        return Err(Error::Config("empty ref_text body".into()));
    }
    Ok(ids)
}

/// Inner body of a wrapped sequence, i.e. `ids[3 .. len - 5]` (the C++ `[3:-5]` slice).
pub fn inner_text_ids(wrapped: &[u32]) -> &[u32] {
    let end = wrapped.len().saturating_sub(TAIL_TOKENS);
    wrapped.get(HEAD_TOKENS..end).unwrap_or(&[])
}

/// Text stream ids for the ICL prefix: `ref_body ++ utt_body` (prompt-builder.h, text_ids).
pub fn icl_text_ids(ref_wrapped: &[u32], utt_wrapped: &[u32]) -> Vec<u32> {
    let mut out = inner_text_ids(ref_wrapped).to_vec();
    out.extend_from_slice(inner_text_ids(utt_wrapped));
    out
}

/// Codec prefill list (prompt-builder.h): `[nothink, think_bos, think_eos]` when
/// there is no language, else `[think, think_bos, lang, think_eos]`. A speaker id
/// is appended if known, else the reference speaker sentinel when a ref vector is used.
pub fn codec_prefill(
    specials: &CodecSpecials,
    language_id: Option<u32>,
    speaker: Option<CodecSlot>,
) -> Vec<CodecSlot> {
    let mut out: Vec<CodecSlot> = match language_id {
        None => vec![
            CodecSlot::Token(specials.nothink_id),
            CodecSlot::Token(specials.think_bos_id),
            CodecSlot::Token(specials.think_eos_id),
        ],
        Some(lang) => vec![
            CodecSlot::Token(specials.think_id),
            CodecSlot::Token(specials.think_bos_id),
            CodecSlot::Token(lang),
            CodecSlot::Token(specials.think_eos_id),
        ],
    };
    if let Some(s) = speaker {
        out.push(s);
    }
    out
}

/// Codec ids of the left stream: prefill followed by `codec_pad` (`codec_left`).
pub fn codec_left(prefill: &[CodecSlot], specials: &CodecSpecials) -> Vec<CodecSlot> {
    let mut out = prefill.to_vec();
    out.push(CodecSlot::Token(specials.pad_id));
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    const SP: CodecSpecials = CodecSpecials {
        pad_id: 2148,
        bos_id: 2149,
        eos_id: 2150,
        think_id: 2154,
        nothink_id: 2155,
        think_bos_id: 2156,
        think_eos_id: 2157,
    };

    #[test]
    fn wrap_matches_template() {
        assert_eq!(
            wrap_assistant("Hi."),
            "<|im_start|>assistant\nHi.<|im_end|>\n<|im_start|>assistant\n"
        );
    }

    #[test]
    fn inner_slice_drops_role_tokens() {
        let v: Vec<u32> = (0..19).collect();
        assert_eq!(inner_text_ids(&v), &v[3..14]);
        assert!(inner_text_ids(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn icl_text_is_ref_then_utterance() {
        // 19 wrapped ids -> 11 inner ids each (the plain-prompt length).
        let r: Vec<u32> = (100..119).collect();
        let u: Vec<u32> = (200..219).collect();
        let got = icl_text_ids(&r, &u);
        let want: Vec<u32> = (103..114).chain(203..214).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn codec_prefill_auto_and_language() {
        let auto = codec_prefill(&SP, None, None);
        assert_eq!(
            auto,
            [
                CodecSlot::Token(2155),
                CodecSlot::Token(2156),
                CodecSlot::Token(2157)
            ]
        );
        let en = codec_prefill(&SP, Some(2050), Some(CodecSlot::RefSpeaker));
        assert_eq!(
            en,
            [
                CodecSlot::Token(2154),
                CodecSlot::Token(2156),
                CodecSlot::Token(2050),
                CodecSlot::Token(2157),
                CodecSlot::RefSpeaker
            ]
        );
        let left = codec_left(&en, &SP);
        assert_eq!(left.last(), Some(&CodecSlot::Token(2148)));
        assert_eq!(left.len(), en.len() + 1);
    }
}
