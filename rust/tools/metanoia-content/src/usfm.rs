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

/// Drop footnotes/xrefs, unwrap `\w` Strong's annotations, drop character-style
/// markers (keeping `\c` and `\v`), then drop stray `\+wh` tokens.
fn strip_inline(text: &str) -> String {
    let t = re!(r"\\f\s*\+?[\s\S]*?\\f\*").replace_all(text, "");
    let t = re!(r"\\x\s*\+?[\s\S]*?\\x\*").replace_all(&t, "");
    let t = re!(r"\\\+?w\s*([^|]*)\|[^\\]*?\\\+?w\*").replace_all(&t, "${1}");
    let t = re!(r"\\w\s+([^\s|]+)\|[^\\]*?\\w\*").replace_all(&t, "${1}");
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
    let cleaned = strip_inline(raw);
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
