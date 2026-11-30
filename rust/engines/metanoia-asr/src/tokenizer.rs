//! Minimal Hugging Face `tokenizer.json` reader for Whisper's byte-level BPE vocabulary.
//!
//! Only the token table is needed for decoding (we never encode text), so this reads
//! `model.vocab` plus `added_tokens` and exposes the GPT-2 byte <-> unicode mapping.

use std::collections::HashMap;

use serde::Deserialize;

use crate::{Error, Result};

#[derive(Deserialize)]
struct TokenizerFile {
    #[serde(default)]
    added_tokens: Vec<AddedToken>,
    model: TokenizerModel,
}

#[derive(Deserialize)]
struct AddedToken {
    id: u32,
    content: String,
}

#[derive(Deserialize)]
struct TokenizerModel {
    vocab: HashMap<String, u32>,
}

/// Parsed token table: `tokens[id]` is the byte-level piece, `languages` maps `"en"` -> id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenTable {
    pub tokens: Vec<String>,
    pub languages: Vec<(String, u32)>,
}

/// Parses a Hugging Face `tokenizer.json` into a [`TokenTable`] of `n_vocab` entries.
pub fn parse_tokenizer_json(json: &str, n_vocab: usize) -> Result<TokenTable> {
    let file: TokenizerFile =
        serde_json::from_str(json).map_err(|e| Error::Config(format!("tokenizer.json: {e}")))?;
    let mut tokens = vec![String::new(); n_vocab];
    for (piece, id) in file.model.vocab {
        if let Some(slot) = tokens.get_mut(id as usize) {
            *slot = piece;
        }
    }
    let mut languages = Vec::new();
    for t in file.added_tokens {
        if let Some(code) = t
            .content
            .strip_prefix("<|")
            .and_then(|c| c.strip_suffix("|>"))
        {
            // Language codes are 2-3 lowercase letters (e.g. "en", "haw").
            if (2..=3).contains(&code.len()) && code.chars().all(|c| c.is_ascii_lowercase()) {
                languages.push((code.to_string(), t.id));
            }
        }
        // Special tokens decode to nothing (they are skipped by the caller anyway).
        if let Some(slot) = tokens.get_mut(t.id as usize) {
            *slot = t.content;
        }
    }
    languages.sort_by_key(|(_, id)| *id);
    if tokens.iter().all(String::is_empty) {
        return Err(Error::Config(
            "tokenizer.json has an empty vocabulary".into(),
        ));
    }
    Ok(TokenTable { tokens, languages })
}

/// GPT-2 `bytes_to_unicode` inverse: maps a byte-level char back to its raw byte.
pub fn unicode_to_byte(c: char) -> Option<u8> {
    let cp = c as u32;
    let direct =
        |b: u32| (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
    if direct(cp) {
        return u8::try_from(cp).ok();
    }
    // The remaining 68 bytes were assigned 256, 257, ... in ascending byte order.
    if cp < 256 {
        return None;
    }
    let idx = cp - 256;
    (0u32..=255)
        .filter(|b| !direct(*b))
        .nth(idx as usize)
        .map(|b| b as u8)
}

/// Appends the raw bytes of a byte-level piece to `out`.
pub fn piece_bytes(piece: &str, out: &mut Vec<u8>) {
    for c in piece.chars() {
        if let Some(b) = unicode_to_byte(c) {
            out.push(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_mapping_roundtrips_space_and_ascii() {
        assert_eq!(unicode_to_byte('\u{0120}'), Some(b' '));
        assert_eq!(unicode_to_byte('a'), Some(b'a'));
        assert_eq!(unicode_to_byte('\u{010A}'), Some(b'\n'));
    }

    #[test]
    fn greek_alpha_is_two_bytes() {
        // U+03B1 = CE B1; CE -> 'Î' (0xCE), B1 -> '±' (0xB1) in GPT-2 mapping.
        let mut out = Vec::new();
        piece_bytes("\u{00CE}\u{00B1}", &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), "\u{03B1}");
    }

    #[test]
    fn parses_vocab_and_languages() {
        let json = r#"{"added_tokens":[{"id":3,"content":"<|en|>"},{"id":4,"content":"<|el|>"},{"id":5,"content":"<|endoftext|>"}],
            "model":{"vocab":{"a":0,"Ġb":1,"c":2}}}"#;
        let t = parse_tokenizer_json(json, 6).unwrap();
        assert_eq!(t.tokens[1], "\u{0120}b");
        assert_eq!(t.languages, vec![("en".into(), 3), ("el".into(), 4)]);
    }
}
