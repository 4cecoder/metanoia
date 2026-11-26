//! Byte-level GPT-2 BPE tokenizer: 1:1 port of qwentts.cpp `src/bpe.h`.
//!
//! The pre-tokenizer is hand-rolled in the C++ source (not the regex from the
//! GPT-2 paper), so it is ported branch-for-branch rather than replaced by a
//! regex crate. Quirks are kept on purpose: contraction suffixes are rejected
//! when a letter follows, and whitespace runs are split by byte-level
//! predicates in the same places as upstream.

use std::collections::HashMap;

use crate::gguf::GgufFile;
use crate::utf8::{byte_at, codepoint};
use crate::{Error, Result};

/// End-of-text sentinel. Always registered as a special when present in vocab.
pub const ENDOFTEXT: &str = "<|endoftext|>";

/// GGUF keys of the text-side special tokens, as read by qwen.cpp `qt_init`.
pub const TEXT_SPECIAL_KEYS: [&str; 5] = [
    "qwen3-tts.text.im_start_id",
    "qwen3-tts.text.im_end_id",
    "qwen3-tts.text.tts_pad_id",
    "qwen3-tts.text.tts_bos_id",
    "qwen3-tts.text.tts_eos_id",
];

/// GPT-2 byte encoder: maps each byte 0..=255 to the Unicode char used in vocab keys.
/// Printable ASCII and Latin-1 bytes map to themselves; the rest map to U+0100 + n.
pub fn build_byte_encoder() -> Vec<String> {
    let mut bs: Vec<u32> = Vec::with_capacity(256);
    let mut cs: Vec<u32> = Vec::with_capacity(256);
    let identity = (0x21..=0x7E).chain(0xA1..=0xAC).chain(0xAE..=0xFF);
    for b in identity {
        bs.push(b);
        cs.push(b);
    }
    let mut used = [false; 256];
    for &b in &bs {
        used[b as usize] = true;
    }
    let mut n = 0u32;
    for b in 0..256u32 {
        if !used[b as usize] {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }
    let mut out = vec![String::new(); 256];
    for (b, c) in bs.iter().zip(cs.iter()) {
        out[*b as usize] = char::from_u32(*c)
            .map(|ch| ch.to_string())
            .unwrap_or_default();
    }
    out
}

fn is_letter(cp: u32) -> bool {
    if (0x41..=0x5A).contains(&cp) || (0x61..=0x7A).contains(&cp) {
        return true;
    }
    if cp < 0x80 {
        return false;
    }
    // Latin-1 letters and Latin Extended A/B, excluding × and ÷.
    if (0xC0..=0x024F).contains(&cp) && cp != 0xD7 && cp != 0xF7 {
        return true;
    }
    matches!(
        cp,
        0x0370..=0x1FFF      // Greek, Cyrillic, Armenian, ...
        | 0x2C00..=0x2DFF    // Georgian, ...
        | 0x3040..=0x9FFF    // CJK
        | 0xAC00..=0xD7AF    // Hangul
        | 0xF900..=0xFAFF    // CJK compatibility
        | 0x10000..=0x10FFFF // SMP
    )
}

fn is_digit(cp: u32) -> bool {
    (0x30..=0x39).contains(&cp)
}

fn is_whitespace(cp: u32) -> bool {
    matches!(
        cp,
        0x20 | 0x09 | 0x0A | 0x0D | 0x0B | 0x0C | 0xA0 | 0x2000 | 0x2001 | 0x2002 | 0x200B
    )
}

fn is_newline(cp: u32) -> bool {
    cp == 0x0A || cp == 0x0D
}

fn slice(s: &[u8], start: usize, end: usize) -> &[u8] {
    s.get(start..end).unwrap_or(&[])
}

/// Hand-rolled GPT-2 pre-tokenizer (bpe.h `gpt2_pre_tokenize`).
/// Returns raw UTF-8 chunks of the original text, before byte-level encoding.
pub fn gpt2_pre_tokenize(text: &str) -> Vec<&[u8]> {
    let s = text.as_bytes();
    let len = s.len();
    let mut chunks: Vec<&[u8]> = Vec::new();
    let mut i = 0usize;

    while i < len {
        let (cp, adv) = codepoint(s, i);

        // Rule 1: contractions 's 't 're 've 'm 'll 'd (case-insensitive), rejected
        // when another letter follows the suffix.
        if (cp == u32::from(b'\'') || cp == 0x2019) && i + adv < len {
            let rest = i + adv;
            let rlen = len - rest;
            let mut matched = false;
            for suffix in ["ll", "re", "ve", "s", "t", "m", "d"] {
                let slen = suffix.len();
                if rlen < slen {
                    continue;
                }
                let same = s.get(rest..rest + slen).is_some_and(|got| {
                    got.iter()
                        .zip(suffix.bytes())
                        .all(|(a, b)| a.to_ascii_lowercase() == b)
                });
                if !same {
                    continue;
                }
                if rlen > slen && is_letter(codepoint(s, rest + slen).0) {
                    continue;
                }
                chunks.push(slice(s, i, rest + slen));
                i = rest + slen;
                matched = true;
                break;
            }
            if matched {
                continue;
            }
        }

        // Rule 2: a run of letters.
        if is_letter(cp) {
            let start = i;
            i += adv;
            while i < len {
                let (cp2, a2) = codepoint(s, i);
                if !is_letter(cp2) {
                    break;
                }
                i += a2;
            }
            chunks.push(slice(s, start, i));
            continue;
        }

        // Rule 2b: one non-letter/number/space char followed by letters.
        if !is_newline(cp) && !is_digit(cp) && !is_whitespace(cp) {
            let start = i;
            let after = i + adv;
            if after < len && is_letter(codepoint(s, after).0) {
                i = after + codepoint(s, after).1;
                while i < len {
                    let (cp3, a3) = codepoint(s, i);
                    if !is_letter(cp3) {
                        break;
                    }
                    i += a3;
                }
                chunks.push(slice(s, start, i));
                continue;
            }
        }

        // Rule 3: digits, one chunk per digit.
        if is_digit(cp) {
            let start = i;
            while i < len && is_digit(byte_at(s, i)) {
                i += 1;
            }
            for j in start..i {
                chunks.push(slice(s, j, j + 1));
            }
            continue;
        }

        // Rule 5: newlines.
        if is_newline(cp) {
            let start = i;
            while i < len && is_newline(byte_at(s, i)) {
                i += 1;
            }
            chunks.push(slice(s, start, i));
            continue;
        }

        // Rule 6: whitespace.
        if is_whitespace(cp) {
            let start = i;
            let mut ws_end = i + adv;
            while ws_end < len
                && is_whitespace(byte_at(s, ws_end))
                && !is_newline(byte_at(s, ws_end))
            {
                ws_end += 1;
            }
            let followed_by_non_ws = ws_end < len
                && !is_whitespace(byte_at(s, ws_end))
                && !is_newline(byte_at(s, ws_end));
            if followed_by_non_ws && ws_end - start > 1 {
                // \s+(?!\S): leave the last space to attach to the next word.
                let trailing = ws_end - 1;
                chunks.push(slice(s, start, trailing));
                i = trailing;
                continue;
            }
            i = start + adv;
            if i < len {
                let (cp2, a2) = codepoint(s, i);
                if is_letter(cp2) {
                    i += a2;
                    while i < len {
                        let (cp3, a3) = codepoint(s, i);
                        if !is_letter(cp3) {
                            break;
                        }
                        i += a3;
                    }
                    chunks.push(slice(s, start, i));
                    continue;
                }
                if is_digit(cp2) {
                    chunks.push(slice(s, start, i));
                    continue;
                }
                if !is_whitespace(cp2) && !is_newline(cp2) {
                    let pstart = start;
                    while i < len {
                        let (cp3, a3) = codepoint(s, i);
                        if is_whitespace(cp3) || is_letter(cp3) || is_digit(cp3) {
                            break;
                        }
                        i += a3;
                    }
                    while i < len && is_newline(byte_at(s, i)) {
                        i += 1;
                    }
                    chunks.push(slice(s, pstart, i));
                    continue;
                }
            }
            // Trailing whitespace (end of text or before a newline): take it all.
            i = ws_end;
            while i < len {
                let (cp2, a2) = codepoint(s, i);
                if !is_whitespace(cp2) {
                    break;
                }
                i += a2;
            }
            chunks.push(slice(s, start, i));
            continue;
        }

        // Rule 4: punctuation/symbols with trailing newlines.
        let start = i;
        i += adv;
        while i < len {
            let (cp2, a2) = codepoint(s, i);
            if is_whitespace(cp2) || is_letter(cp2) || is_digit(cp2) || is_newline(cp2) {
                break;
            }
            i += a2;
        }
        while i < len && is_newline(byte_at(s, i)) {
            i += 1;
        }
        chunks.push(slice(s, start, i));
    }
    chunks
}

/// Byte-level BPE tokenizer with special-token registry (bpe.h `BPETokenizer`).
#[derive(Debug, Clone)]
pub struct Tokenizer {
    vocab: HashMap<String, u32>,
    merges: HashMap<String, u32>,
    byte2str: Vec<String>,
    id_to_str: Vec<String>,
    specials: Vec<(String, u32)>,
    eos_id: Option<u32>,
    n_vocab: u32,
}

impl Tokenizer {
    /// Builds the tokenizer from the vocab list (id = index) and merge list (rank = index),
    /// as read from `tokenizer.ggml.tokens` and `tokenizer.ggml.merges`.
    /// Duplicate entries keep the last index, like the C++ map inserts.
    pub fn from_tokens_and_merges(tokens: &[String], merges: &[String]) -> Self {
        let mut vocab = HashMap::with_capacity(tokens.len());
        for (i, tok) in tokens.iter().enumerate() {
            vocab.insert(tok.clone(), i as u32);
        }
        let mut merge_rank = HashMap::with_capacity(merges.len());
        for (i, m) in merges.iter().enumerate() {
            merge_rank.insert(m.clone(), i as u32);
        }
        let n_vocab = vocab.len() as u32;
        let mut id_to_str = vec![String::new(); n_vocab as usize];
        for (tok, &id) in &vocab {
            if let Some(slot) = id_to_str.get_mut(id as usize) {
                *slot = tok.clone();
            }
        }
        let eos_id = vocab.get(ENDOFTEXT).copied();
        let mut tok = Self {
            vocab,
            merges: merge_rank,
            byte2str: build_byte_encoder(),
            id_to_str,
            specials: Vec::new(),
            eos_id,
            n_vocab,
        };
        if let Some(eos) = eos_id {
            tok.add_special(ENDOFTEXT, eos);
        }
        tok
    }

    /// Loads vocab, merges and the text specials from a talker GGUF
    /// (what qwen.cpp does with `load_bpe_from_gguf` + `bpe_load_specials_from_keys`).
    pub fn from_gguf(gguf: &GgufFile) -> Result<Self> {
        let tokens = gguf
            .get_string_array("tokenizer.ggml.tokens")
            .map_err(|_| Error::Tokenizer("tokenizer.ggml.tokens missing".into()))?;
        let merges = gguf
            .get_string_array("tokenizer.ggml.merges")
            .map_err(|_| Error::Tokenizer("tokenizer.ggml.merges missing".into()))?;
        let mut tok = Self::from_tokens_and_merges(&tokens, &merges);
        tok.register_special_keys(gguf, &TEXT_SPECIAL_KEYS);
        Ok(tok)
    }

    /// Registers the vocab string of each u32 id stored under `keys`.
    /// Missing keys, out-of-range ids and empty strings are skipped, as in C++.
    /// Returns how many specials were added.
    pub fn register_special_keys(&mut self, gguf: &GgufFile, keys: &[&str]) -> usize {
        let mut added = 0;
        for key in keys {
            let Ok(id) = gguf.get_u32(key) else { continue };
            if id >= self.n_vocab {
                continue;
            }
            let Some(text) = self.id_to_str.get(id as usize).cloned() else {
                continue;
            };
            if self.add_special(&text, id) {
                added += 1;
            }
        }
        added
    }

    /// Registers a verbatim special token. Returns false if it was already registered
    /// or is empty (an empty special would make `encode` loop forever).
    pub fn add_special(&mut self, text: &str, id: u32) -> bool {
        if text.is_empty() || self.specials.iter().any(|(s, _)| s == text) {
            return false;
        }
        self.specials.push((text.to_string(), id));
        true
    }

    pub fn id_of(&self, token: &str) -> Option<u32> {
        self.vocab.get(token).copied()
    }

    pub fn eos_id(&self) -> Option<u32> {
        self.eos_id
    }

    pub fn vocab_size(&self) -> usize {
        self.vocab.len()
    }

    pub fn merge_count(&self) -> usize {
        self.merges.len()
    }

    /// Text -> token ids. Registered specials match verbatim (leftmost first, earlier
    /// registration wins ties); every other segment goes through pre-tokenizer + BPE.
    /// `add_eos` appends the EOS id when one exists (C++ default is `true`).
    pub fn encode(&self, text: &str, add_eos: bool) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut pos = 0usize;
        while pos < text.len() {
            let mut best: Option<(usize, usize)> = None;
            for (idx, (sp, _)) in self.specials.iter().enumerate() {
                let tail = text.get(pos..).unwrap_or("");
                if let Some(rel) = tail.find(sp.as_str()) {
                    let p = pos + rel;
                    if best.is_none_or(|(bp, _)| p < bp) {
                        best = Some((p, idx));
                    }
                }
            }
            let Some((best_pos, best_idx)) = best else {
                self.encode_segment(text.get(pos..).unwrap_or(""), &mut ids);
                break;
            };
            if best_pos > pos {
                self.encode_segment(text.get(pos..best_pos).unwrap_or(""), &mut ids);
            }
            let Some((sp, id)) = self.specials.get(best_idx) else {
                break;
            };
            ids.push(*id);
            pos = best_pos + sp.len();
        }
        if add_eos {
            if let Some(eos) = self.eos_id {
                ids.push(eos);
            }
        }
        ids
    }

    fn encode_segment(&self, seg: &str, ids: &mut Vec<u32>) {
        if seg.is_empty() {
            return;
        }
        for chunk in gpt2_pre_tokenize(seg) {
            self.encode_chunk(chunk, ids);
        }
    }

    fn encode_chunk(&self, chunk: &[u8], ids: &mut Vec<u32>) {
        // Each byte becomes one BPE symbol (its GPT-2 char).
        let symbols: Vec<String> = chunk
            .iter()
            .map(|&b| {
                self.byte2str
                    .get(usize::from(b))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        for piece in bpe_merge(&self.merges, symbols) {
            if let Some(&id) = self.vocab.get(&piece) {
                ids.push(id);
                continue;
            }
            // Unknown piece: fall back to per-byte lookups (ASCII bytes only can match).
            for b in piece.bytes().filter(u8::is_ascii) {
                if let Some(&id) = self.vocab.get(char::from(b).to_string().as_str()) {
                    ids.push(id);
                }
            }
        }
    }

    /// Token ids -> text. Inverse of the byte-level mapping; specials are emitted verbatim.
    pub fn decode(&self, ids: &[u32]) -> String {
        let mut unbyte: HashMap<char, u8> = HashMap::with_capacity(256);
        for (b, s) in self.byte2str.iter().enumerate() {
            if let (Some(ch), Ok(b)) = (s.chars().next(), u8::try_from(b)) {
                unbyte.insert(ch, b);
            }
        }
        let mut bytes: Vec<u8> = Vec::new();
        for &id in ids {
            let Some(token) = self.id_to_str.get(id as usize) else {
                continue;
            };
            for ch in token.chars() {
                match unbyte.get(&ch) {
                    Some(&b) => bytes.push(b),
                    None => {
                        let mut buf = [0u8; 4];
                        bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Repeatedly merges the adjacent pair with the lowest rank (bpe.h `bpe_merge`).
fn bpe_merge(merges: &HashMap<String, u32>, symbols: Vec<String>) -> Vec<String> {
    let mut work = symbols;
    while work.len() > 1 {
        let mut best: Option<(u32, usize)> = None;
        for i in 0..work.len() - 1 {
            let key = format!("{} {}", work[i], work[i + 1]);
            if let Some(&rank) = merges.get(&key) {
                if best.is_none_or(|(r, _)| rank < r) {
                    best = Some((rank, i));
                }
            }
        }
        let Some((_, pos)) = best else { break };
        let right = work.remove(pos + 1);
        work[pos].push_str(&right);
    }
    work
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    /// Byte-level spelling of a plain-ASCII string (space becomes U+0120 'Ġ').
    fn bl(s: &str) -> String {
        let enc = build_byte_encoder();
        s.bytes().map(|b| enc[usize::from(b)].clone()).collect()
    }

    fn chunks(text: &str) -> Vec<String> {
        gpt2_pre_tokenize(text)
            .into_iter()
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect()
    }

    fn tok(tokens: &[&str], merges: &[&str]) -> Tokenizer {
        let t: Vec<String> = tokens.iter().map(|s| s.to_string()).collect();
        let m: Vec<String> = merges.iter().map(|s| s.to_string()).collect();
        Tokenizer::from_tokens_and_merges(&t, &m)
    }

    #[test]
    fn byte_encoder_matches_gpt2_table() {
        let enc = build_byte_encoder();
        assert_eq!(enc.len(), 256);
        assert_eq!(enc[usize::from(b'a')], "a");
        assert_eq!(enc[usize::from(b' ')], "\u{0120}");
        assert_eq!(enc[0], "\u{0100}");
        assert_eq!(enc[usize::from(0xA1u8)], "\u{00A1}");
        assert_eq!(enc[0xAD], "\u{0143}");
    }

    #[test]
    fn pre_tokenizer_splits_words_and_leading_space() {
        assert_eq!(chunks("Hello world"), ["Hello", " world"]);
        assert_eq!(chunks("end."), ["end", "."]);
        assert_eq!(chunks("hi!\n"), ["hi", "!\n"]);
        assert_eq!(chunks("!!!"), ["!!!"]);
        assert_eq!(chunks(" !"), [" !"]);
    }

    #[test]
    fn pre_tokenizer_contractions() {
        assert_eq!(chunks("don't"), ["don", "'t"]);
        assert_eq!(chunks("I'm"), ["I", "'m"]);
        assert_eq!(chunks("we'LL"), ["we", "'LL"]);
        // Suffix followed by a letter is not a contraction.
        assert_eq!(chunks("'sx"), ["'sx"]);
        assert_eq!(chunks("\u{2019}re"), ["\u{2019}re"]);
    }

    #[test]
    fn pre_tokenizer_digits_split_per_digit() {
        assert_eq!(chunks("123"), ["1", "2", "3"]);
        assert_eq!(chunks("a 1"), ["a", " ", "1"]);
    }

    #[test]
    fn pre_tokenizer_whitespace_runs() {
        assert_eq!(chunks("a  b"), ["a", " ", " b"]);
        assert_eq!(chunks("a  "), ["a", "  "]);
        assert_eq!(chunks("a\n\nb"), ["a", "\n\n", "b"]);
        assert_eq!(chunks("a \n"), ["a", " \n"]);
    }

    #[test]
    fn pre_tokenizer_non_ascii_letters() {
        assert_eq!(chunks("café au"), ["café", " au"]);
        assert_eq!(chunks("日本語 テキスト"), ["日本語", " テキスト"]);
    }

    #[test]
    fn bpe_merges_follow_rank_order() {
        // "abc": (a,b) has rank 1 and (b,c) rank 0, so b+c merges first.
        let t = tok(&["a", "b", "c", "bc", "ab"], &["b c", "a b"]);
        assert_eq!(t.encode("abc", false), [0, 3]);
        let t = tok(&["a", "b", "c", "bc", "ab", "abc"], &["a b", "ab c"]);
        assert_eq!(t.encode("abc", false), [5]);
    }

    #[test]
    fn bpe_unknown_pieces_are_dropped() {
        let t = tok(&["a"], &[]);
        assert_eq!(t.encode("ax", false), [0]);
        assert!(t.encode("x", false).is_empty());
    }

    #[test]
    fn bpe_space_prefixed_word_uses_byte_level_space() {
        let t = tok(&["a", &bl(" "), "Ġa"], &[]);
        assert_eq!(t.encode(" a", false), [1, 0]);
        let t = tok(&["a", &bl(" "), &bl(" a")], &[&format!("{} a", bl(" "))]);
        assert_eq!(t.encode(" a", false), [2]);
    }

    #[test]
    fn specials_match_verbatim_and_eos_appends() {
        let mut t = tok(&["a", "b", "<|endoftext|>"], &[]);
        assert_eq!(t.eos_id(), Some(2));
        t.add_special("<|im_start|>", 7);
        assert_eq!(t.encode("a<|endoftext|>b", false), [0, 2, 1]);
        assert_eq!(t.encode("<|im_start|>ab", true), [7, 0, 1, 2]);
        assert_eq!(t.encode("", true), [2]);
        assert!(t.encode("", false).is_empty());
    }

    #[test]
    fn specials_leftmost_then_earliest_registered() {
        let mut t = tok(&["a"], &[]);
        t.add_special("<|x|>", 10);
        t.add_special("<|x|>y", 11);
        // Both start at the same position; the earlier registration wins,
        // and the trailing "y" is not in vocab so it produces nothing.
        assert_eq!(t.encode("<|x|>y", false), [10]);
    }

    #[test]
    fn empty_and_duplicate_specials_are_rejected() {
        let mut t = tok(&["a"], &[]);
        assert!(!t.add_special("", 3));
        assert!(t.add_special("<|s|>", 3));
        assert!(!t.add_special("<|s|>", 4));
    }

    #[test]
    fn decode_inverts_encode() {
        let t = tok(&["a", &bl(" "), "b", "ab"], &["a b"]);
        let ids = t.encode("ab ab", false);
        assert_eq!(t.decode(&ids), "ab ab");
    }

    #[test]
    fn kotlin_token_splits_byte_level() {
        // Kotlin BPETokenizerTest.testTokenSplits, restated for byte-level BPE:
        // "hello world!" -> "hello" | " world" | "!", where the leading space is 'Ġ'.
        let hello_merges = ["h e", "he l", "hel l", "hell o"];
        let world_merges = [
            format!("{} w", bl(" ")),
            format!("{}w o", bl(" ")),
            format!("{}wo r", bl(" ")),
            format!("{}wor l", bl(" ")),
            format!("{}worl d", bl(" ")),
        ];
        let mut merges: Vec<String> = hello_merges.iter().map(|s| s.to_string()).collect();
        merges.extend(world_merges.iter().cloned());
        let tokens = vec!["hello".to_string(), bl(" world"), "!".to_string()];
        let t = Tokenizer::from_tokens_and_merges(&tokens, &merges);
        assert_eq!(t.encode("hello world!", false), [0, 1, 2]);
    }
}
