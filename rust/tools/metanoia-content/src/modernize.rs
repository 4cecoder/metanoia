//! Deterministic moderniser: a port of `modernize_brenton.py` (LXXE -> LXXM).
//! Rule order and case handling follow the Python exactly. Python's
//! `(?<!\w)` lookbehind is applied by hand; `\b` is Rust's Unicode `\b`.

use std::path::Path;
use std::sync::OnceLock;

use regex::{Captures, Regex};

use crate::db::{self, VerseRow};
use crate::error::{ContentError, Result};
use crate::summary::Summary;

/// Whole-word, case-insensitive replacements (Python `_WORD_MAP`).
const WORD_MAP: &[(&str, &str)] = &[
    ("thine", "your"),
    ("thy", "your"),
    ("thou", "you"),
    ("thee", "you"),
    ("ye", "you"),
    ("hast", "have"),
    ("hadst", "had"),
    ("hath", "has"),
    ("dost", "do"),
    ("doth", "does"),
    ("didst", "did"),
    ("art", "are"),
    ("wast", "were"),
    ("wert", "were"),
    ("wilt", "will"),
    ("wouldst", "would"),
    ("shalt", "shall"),
    ("shouldst", "should"),
    ("canst", "can"),
    ("couldst", "could"),
    ("mayest", "may"),
    ("mightst", "might"),
];

/// Irregular -eth forms applied as whole words (Python `_ETH_IRREGULAR`).
const ETH_IRREGULAR: &[(&str, &str)] = &[
    ("hath", "has"),
    ("doth", "does"),
    ("saith", "says"),
    ("saithe", "says"),
    ("doeth", "does"),
    ("goeth", "goes"),
    ("cometh", "comes"),
    ("becometh", "becomes"),
    ("maketh", "makes"),
    ("taketh", "takes"),
    ("giveth", "gives"),
    ("loveth", "loves"),
    ("seeth", "sees"),
    ("beholdeth", "beholds"),
    ("knoweth", "knows"),
    ("thinketh", "thinks"),
    ("seemeth", "seems"),
    ("dwelleth", "dwells"),
    ("sitteth", "sits"),
    ("standeth", "stands"),
    ("speaketh", "speaks"),
    ("heareth", "hears"),
];

/// Words the generic -eth rule must leave alone (Python false-positive set).
const ETH_FALSE_POSITIVES: &[&str] = &["beth", "meth", "seth", "gath", "bethlehem"];

fn alternation(words: impl Iterator<Item = &'static str>) -> String {
    let joined: Vec<&str> = words.collect();
    format!(r"(?i)\b({})\b", joined.join("|"))
}

fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn word_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| crate::literal_regex(&alternation(WORD_MAP.iter().map(|(k, _)| *k))))
}

fn eth_irregular_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| crate::literal_regex(&alternation(ETH_IRREGULAR.iter().map(|(k, _)| *k))))
}

/// Python `str.isupper()`: at least one cased char and no lowercase chars.
fn py_isupper(s: &str) -> bool {
    let mut cased = false;
    for c in s.chars() {
        if c.is_lowercase() {
            return false;
        }
        if c.is_uppercase() {
            cased = true;
        }
    }
    cased
}

/// Python `str.capitalize()`.
fn py_capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
        None => String::new(),
    }
}

/// Port of `_preserve_case(src, dst)`.
fn preserve_case(src: &str, dst: &str) -> String {
    if py_isupper(src) {
        dst.to_uppercase()
    } else if src.chars().next().is_some_and(char::is_uppercase) {
        py_capitalize(dst)
    } else {
        dst.to_string()
    }
}

/// Python `(?<!\w)` is a char-class check on the preceding character; Python's
/// `\w` is `str.isalnum() or '_'`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Replace each match of `pattern` that is not immediately preceded by a word character.
fn replace_unpreceded(text: &str, pattern: &Regex, dst: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in pattern.find_iter(text) {
        if text[..m.start()]
            .chars()
            .next_back()
            .is_some_and(is_word_char)
        {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        out.push_str(&preserve_case(m.as_str(), dst));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

/// Deterministic archaic -> modern rewrite for one verse.
pub fn modernize_text(text: &str) -> String {
    let mut t = replace_unpreceded(text, re!(r"(?i)'tis\b"), "it is");
    t = replace_unpreceded(&t, re!(r"(?i)'twas\b"), "it was");
    t = replace_unpreceded(&t, re!(r"(?i)'twere\b"), "it were");
    t = replace_unpreceded(&t, re!(r"(?i)'twill\b"), "it will");

    t = word_re()
        .replace_all(&t, |caps: &Captures<'_>| {
            let w = &caps[0];
            match lookup(WORD_MAP, &w.to_lowercase()) {
                Some(repl) => preserve_case(w, repl),
                None => w.to_string(),
            }
        })
        .into_owned();

    t = eth_irregular_re()
        .replace_all(&t, |caps: &Captures<'_>| {
            let w = &caps[0];
            match lookup(ETH_IRREGULAR, &w.to_lowercase()) {
                Some(repl) => preserve_case(w, repl),
                None => w.to_string(),
            }
        })
        .into_owned();

    t = re!(r"(?i)\b([A-Za-z]{2,})eth\b")
        .replace_all(&t, |caps: &Captures<'_>| {
            let w = &caps[0];
            let low = w.to_lowercase();
            if lookup(ETH_IRREGULAR, &low).is_some() || ETH_FALSE_POSITIVES.contains(&low.as_str())
            {
                return w.to_string();
            }
            let stem = &caps[1];
            if stem.chars().count() < 3 {
                return w.to_string();
            }
            let stem_low = stem.to_lowercase();
            let modern = if ["s", "sh", "ch", "x", "z", "o"]
                .iter()
                .any(|suffix| stem_low.ends_with(suffix))
            {
                format!("{stem}es")
            } else {
                format!("{stem}s")
            };
            preserve_case(w, &modern)
        })
        .into_owned();

    re!(r"\s+").replace_all(&t, " ").trim().to_string()
}

/// Build `version_out` rows from `version_in` rows (in `source`, or in `db`
/// itself when `source` is `None`). Replaces existing `version_out` rows.
pub fn modernize_db(
    db_path: &Path,
    source: Option<&Path>,
    version_in: &str,
    version_out: &str,
    version_out_name: &str,
) -> Result<Summary> {
    let src_path = source.unwrap_or(db_path);
    let input = db::verse_rows(src_path, Some(version_in))?;
    if input.is_empty() {
        return Err(ContentError::NoSourceRows {
            path: src_path.display().to_string(),
            version: version_in.to_string(),
        });
    }
    let mut summary = Summary::new(version_out, db_path.to_path_buf());
    let rows: Vec<VerseRow> = input
        .into_iter()
        .map(|r| {
            summary.add(&r.book, 1);
            VerseRow {
                text: modernize_text(&r.text),
                version: version_out.to_string(),
                ..r
            }
        })
        .collect();
    let mut conn = db::open(db_path)?;
    db::replace_version(&mut conn, version_out, version_out_name, &rows)?;
    Ok(summary)
}
