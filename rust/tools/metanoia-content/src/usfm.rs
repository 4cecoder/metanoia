//! USFM parser: a port of `parse_usfm` / `_strip_usfm_inline` in
//! `tools/bible/import_web.py` (itself a port of Fedora's `lib/usfm.js`).

use regex::Captures;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verse {
    pub verse: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    pub chapter: u32,
    pub verses: Vec<Verse>,
}

/// Start of a Strong's-annotated word group (`\w word|strong="G1"\w*`) in the
/// intermediate text. The group is `START word SEP strong END`.
const GROUP_START: char = '\u{E000}';
const GROUP_SEP: char = '\u{E001}';
const GROUP_END: char = '\u{E002}';

/// One word of a verse, with the Strong's number from its `\w` attribute when
/// the source marks one. `surface` has its outer punctuation trimmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsfmToken {
    pub surface: String,
    pub strongs: Option<String>,
}

/// A verse with its word tokens (see [`parse_usfm_tokens`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenVerse {
    pub verse: u32,
    pub text: String,
    pub tokens: Vec<UsfmToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenChapter {
    pub chapter: u32,
    pub verses: Vec<TokenVerse>,
}

/// Drop footnotes/xrefs, unwrap `\w` Strong's annotations, drop character-style
/// markers (keeping `\c` and `\v`), then drop stray `\+wh` tokens. With
/// `keep_w`, each `\w` word is wrapped in [`GROUP_START`]..[`GROUP_END`] so the
/// Strong's number survives until the tokenizer reads it.
fn strip_inline(text: &str, keep_w: bool) -> String {
    let t = re!(r"\\f\s*\+?[\s\S]*?\\f\*").replace_all(text, "");
    let t = re!(r"\\x\s*\+?[\s\S]*?\\x\*").replace_all(&t, "");
    let t = if keep_w {
        re!(r"\\\+?w\s*([^|\\]*)\|([^\\]*?)\\\+?w\*")
            .replace_all(&t, |caps: &Captures<'_>| group_markup(&caps[1], &caps[2]))
    } else {
        re!(r"\\\+?w\s*([^|\\]*)\|[^\\]*?\\\+?w\*").replace_all(&t, "${1}")
    };
    let t = if keep_w {
        re!(r"\\w\s+([^\s|]+)\|([^\\]*?)\\w\*")
            .replace_all(&t, |caps: &Captures<'_>| group_markup(&caps[1], &caps[2]))
    } else {
        re!(r"\\w\s+([^\s|]+)\|[^\\]*?\\w\*").replace_all(&t, "${1}")
    };
    let t = re!(r"(?i)\\[a-z][a-z0-9]*\*?").replace_all(&t, |caps: &Captures<'_>| {
        let tok = &caps[0];
        if re!(r"(?i)^\\(c|v)\b").is_match(tok) {
            tok.to_string()
        } else {
            String::new()
        }
    });
    let t = re!(r"\\\+wh\s*").replace_all(&t, "");
    re!(r"\\\+wh\*").replace_all(&t, "").into_owned()
}

/// Markup for one `\w` group: the word, then the `strong` attribute (empty when absent).
fn group_markup(word: &str, attrs: &str) -> String {
    let strong = re!(r#"strong="([^"]*)""#)
        .captures(attrs)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    format!("{GROUP_START}{word}{GROUP_SEP}{strong}{GROUP_END}")
}

/// Replace every Strong's group with its plain word.
fn unwrap_groups(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == GROUP_START {
            for w in chars.by_ref() {
                if w == GROUP_SEP {
                    break;
                }
                out.push(w);
            }
            for w in chars.by_ref() {
                if w == GROUP_END {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Python `str.splitlines()` semantics (\n, \r, \r\n, \v, \f, FS/GS/RS, NEL, LS, PS).
fn py_splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\r' => {
                out.push(&s[start..i]);
                start = i + 1;
                if s[i + 1..].starts_with('\n') {
                    chars.next();
                    start = i + 2;
                }
            }
            '\n' | '\u{000b}' | '\u{000c}' | '\u{001c}' | '\u{001d}' | '\u{001e}' | '\u{0085}'
            | '\u{2028}' | '\u{2029}' => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Parse one USFM book into chapters. Verses before the first `\c` are dropped,
/// `\v 35a`/`\v 35b` fold into verse 35, and unmarked continuation lines (or
/// paragraph-marker lines, minus their marker) append to the open verse.
/// Chapters without verses are dropped.
pub fn parse_usfm(raw: &str) -> Vec<Chapter> {
    parse_lines(raw, false)
        .into_iter()
        .map(|c| Chapter {
            chapter: c.chapter,
            verses: c
                .verses
                .into_iter()
                .map(|v| Verse {
                    verse: v.verse,
                    text: unwrap_groups(&v.text),
                })
                .collect(),
        })
        .collect()
}

/// Like [`parse_usfm`], but each verse also carries its word tokens. Words in
/// `\w word|strong="G1"\w*` keep their Strong's number; other words have `None`.
/// The plain `text` equals what [`parse_usfm`] returns for the same verse.
pub fn parse_usfm_tokens(raw: &str) -> Vec<TokenChapter> {
    parse_lines(raw, true)
        .into_iter()
        .map(|c| TokenChapter {
            chapter: c.chapter,
            verses: c
                .verses
                .into_iter()
                .map(|v| TokenVerse {
                    verse: v.verse,
                    tokens: tokenize(&v.text),
                    text: unwrap_groups(&v.text),
                })
                .collect(),
        })
        .collect()
}

/// Split a verse (still carrying group markup) into word tokens.
fn tokenize(text: &str) -> Vec<UsfmToken> {
    let mut out = Vec::new();
    for piece in text.split_whitespace() {
        let mut surface = String::new();
        let mut strongs: Option<String> = None;
        let mut chars = piece.chars();
        while let Some(c) = chars.next() {
            if c == GROUP_START {
                for w in chars.by_ref() {
                    if w == GROUP_SEP {
                        break;
                    }
                    surface.push(w);
                }
                let mut strong = String::new();
                for w in chars.by_ref() {
                    if w == GROUP_END {
                        break;
                    }
                    strong.push(w);
                }
                if !strong.is_empty() {
                    strongs = Some(strong);
                }
            } else {
                surface.push(c);
            }
        }
        let trimmed = surface.trim_matches(|c: char| !c.is_alphanumeric());
        if trimmed.is_empty() {
            continue;
        }
        out.push(UsfmToken {
            surface: trimmed.to_string(),
            strongs,
        });
    }
    out
}

/// Shared line walker. Verse text keeps `\w` group markup when `keep_w` is set.
fn parse_lines(raw: &str, keep_w: bool) -> Vec<Chapter> {
    let cleaned = strip_inline(raw, keep_w);
    let mut chapters: Vec<Chapter> = Vec::new();
    // (chapter index, verse index) of the open verse.
    let mut open: Option<(usize, usize)> = None;

    for raw_line in py_splitlines(&cleaned) {
        let line = raw_line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = re!(r"^\\c\s+(\d+)").captures(line) {
            let Some(chapter) = caps[1].parse::<u32>().ok() else {
                continue;
            };
            chapters.push(Chapter {
                chapter,
                verses: Vec::new(),
            });
            open = None;
            continue;
        }
        if let Some(caps) = re!(r"^\\v\s+(\d+)[a-z]?\s?(.*)$").captures(line) {
            let Some(ch_idx) = chapters.len().checked_sub(1) else {
                continue;
            };
            let Some(number) = caps[1].parse::<u32>().ok() else {
                continue;
            };
            let txt = caps[2].trim();
            let chapter = &mut chapters[ch_idx];
            match chapter.verses.iter().position(|v| v.verse == number) {
                Some(vi) => {
                    let verse = &mut chapter.verses[vi];
                    verse.text.push(' ');
                    verse.text.push_str(txt);
                    open = Some((ch_idx, vi));
                }
                None => {
                    chapter.verses.push(Verse {
                        verse: number,
                        text: txt.to_string(),
                    });
                    open = Some((ch_idx, chapter.verses.len() - 1));
                }
            }
            continue;
        }
        if let Some((ci, vi)) = open {
            let verse = &mut chapters[ci].verses[vi];
            if !line.starts_with('\\') {
                verse.text.push(' ');
                verse.text.push_str(line.trim());
            } else {
                let stripped = re!(r"^\\\S+\s*").replace(line, "");
                let stripped = stripped.trim();
                if !stripped.is_empty() {
                    verse.text.push(' ');
                    verse.text.push_str(stripped);
                }
            }
        }
    }

    for chapter in &mut chapters {
        for verse in &mut chapter.verses {
            verse.text = re!(r"\s+").replace_all(&verse.text, " ").trim().to_string();
        }
    }
    chapters.retain(|c| !c.verses.is_empty());
    chapters
}
