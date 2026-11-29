//! Splits text into synthesis units: whole sentences packed up to a maximum
//! length, falling back to word and then character splits for overlong text.
//!
//! The Kotlin and Zig sources in this repo do not contain a splitter; callers
//! pass pre-split verses. This module defines the rule set used by the Rust
//! backends.

/// Default maximum characters per synthesis unit.
pub const DEFAULT_MAX_CHARS: usize = 300;

const CLOSERS: &[char] = &['"', '\'', '\u{201d}', '\u{2019}', ')', ']', '\u{00bb}'];

/// Collapses whitespace runs to single spaces and splits into sentences.
///
/// A sentence ends at `.`, `!` or `?` followed (after optional closing quotes
/// or brackets) by whitespace or the end of the text. `3.14` does not split.
pub fn split_sentences(text: &str) -> Vec<String> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut sentences = Vec::new();
    let mut current = String::new();
    let mut pending_end = false;
    for c in normalized.chars() {
        if c == ' ' && pending_end {
            push_trimmed(&mut sentences, &mut current);
            pending_end = false;
            continue;
        }
        if CLOSERS.contains(&c) {
            current.push(c);
            continue;
        }
        if c != ' ' {
            pending_end = matches!(c, '.' | '!' | '?');
        }
        current.push(c);
    }
    push_trimmed(&mut sentences, &mut current);
    sentences
}

/// Splits `text` into units of at most `max_chars` characters (minimum 1).
///
/// Sentences are packed greedily. A sentence longer than the limit is split
/// on word boundaries; a single word longer than the limit is split on
/// character boundaries.
pub fn split_units(text: &str, max_chars: usize) -> Vec<String> {
    let max = max_chars.max(1);
    let mut pieces: Vec<String> = Vec::new();
    for sentence in split_sentences(text) {
        if sentence.chars().count() <= max {
            pieces.push(sentence);
        } else {
            pieces.extend(split_long(&sentence, max));
        }
    }

    let mut units = Vec::new();
    let mut current = String::new();
    for piece in pieces {
        if current.is_empty() {
            current = piece;
        } else if current.chars().count() + 1 + piece.chars().count() <= max {
            current.push(' ');
            current.push_str(&piece);
        } else {
            units.push(std::mem::take(&mut current));
            current = piece;
        }
    }
    if !current.is_empty() {
        units.push(current);
    }
    units
}

fn split_long(sentence: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for word in sentence.split(' ') {
        let mut word = word.to_owned();
        while word.chars().count() > max {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            let head: String = word.chars().take(max).collect();
            word = word.chars().skip(max).collect();
            out.push(head);
        }
        if current.is_empty() {
            current = word;
        } else if current.chars().count() + 1 + word.chars().count() <= max {
            current.push(' ');
            current.push_str(&word);
        } else {
            out.push(std::mem::take(&mut current));
            current = word;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn push_trimmed(out: &mut Vec<String>, current: &mut String) {
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_owned());
    }
    current.clear();
}
