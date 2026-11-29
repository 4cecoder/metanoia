//! Robinson-Pierpont 2018 (rp2018-2023, byztxt/byzantine-majority-text, CC0)
//! importer for the NT witness `grc-rp2018`.
//!
//! Inputs (an extracted `editions/rp2018-2023/` directory):
//! - `csv/accented/no-variants/<CODE>.csv`: accented Greek text, one verse per
//!   row (`chapter,verse,text`). This is the witness text.
//! - `csv/strongs/with-parsing/<CODE>.csv`: unaccented words, each followed by
//!   its Strong's number and `{morphology}`, e.g. `ιησου 2424 {N-GSM}`. This
//!   gives the tokens. The files carry no lemma column.
//!
//! Verses with empty text (LUK 17:36, ACT 8:37, ACT 15:34, ACT 24:7 are blank
//! in the edition) are skipped.

use std::collections::HashMap;
use std::path::Path;

use crate::corpus::{self, Token, VerseRecord, WitnessCounts, WitnessSpec};
use crate::error::{io_err, ContentError, Result};

/// RP book code -> canonical work (the 27 NT books, standard NT numbering).
pub const RP_BOOKS: &[(&str, &str)] = &[
    ("MAT", "Matthew"),
    ("MAR", "Mark"),
    ("LUK", "Luke"),
    ("JOH", "John"),
    ("ACT", "Acts"),
    ("ROM", "Romans"),
    ("1CO", "1Corinthians"),
    ("2CO", "2Corinthians"),
    ("GAL", "Galatians"),
    ("EPH", "Ephesians"),
    ("PHP", "Philippians"),
    ("COL", "Colossians"),
    ("1TH", "1Thessalonians"),
    ("2TH", "2Thessalonians"),
    ("1TI", "1Timothy"),
    ("2TI", "2Timothy"),
    ("TIT", "Titus"),
    ("PHM", "Philemon"),
    ("HEB", "Hebrews"),
    ("JAM", "James"),
    ("1PE", "1Peter"),
    ("2PE", "2Peter"),
    ("1JO", "1John"),
    ("2JO", "2John"),
    ("3JO", "3John"),
    ("JUD", "Jude"),
    ("REV", "Revelation"),
];

/// The RP2018 witness row.
pub fn rp_spec() -> WitnessSpec {
    WitnessSpec {
        id: "grc-rp2018".to_string(),
        name: "Robinson-Pierpont Byzantine text (RP2018)".to_string(),
        language: "grc".to_string(),
        script: "Grek".to_string(),
        edition: "rp2018-2023 (Robinson-Pierpont 2018 with 2023 adjustments), byztxt/byzantine-majority-text".to_string(),
        source_url: "https://github.com/byztxt/byzantine-majority-text/tree/master/editions/rp2018-2023"
            .to_string(),
        license: "CC0".to_string(),
        attribution: "Robinson and Pierpont, Byzantine text (RP 2018 with 2023 adjustments); \
            repository and data released to the public domain under CC0 by byztxt/byzantine-majority-text."
            .to_string(),
    }
}

/// Parse RFC 4180-style CSV: quoted fields, `""` escapes, embedded commas and newlines.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => in_quotes = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Parse one `strongs/with-parsing` verse line into tokens. A number after a
/// word is its G-number; a `{...}` group is that word's morphology.
pub fn parse_tagged_line(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for piece in text.split_whitespace() {
        if let Some(inner) = piece.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
            if let Some(last) = out.last_mut() {
                last.morph = Some(inner.to_string());
            }
        } else if !piece.is_empty() && piece.chars().all(|c| c.is_ascii_digit()) {
            if let Some(last) = out.last_mut() {
                if last.strongs.is_none() {
                    last.strongs = Some(format!("G{piece}"));
                }
            }
        } else {
            out.push(Token {
                surface: piece.to_string(),
                lemma: None,
                morph: None,
                strongs: None,
                gloss: None,
            });
        }
    }
    out
}

/// Outcome of an RP import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpReport {
    pub counts: WitnessCounts,
    /// Books whose CSV files were missing.
    pub missing_books: Vec<String>,
    /// Verses with text but no tokens line.
    pub verses_without_tokens: usize,
}

fn read_csv(path: &Path) -> Result<Vec<Vec<String>>> {
    let raw = std::fs::read(path).map_err(io_err(path))?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    Ok(parse_csv(&text))
}

fn verse_key(row: &[String]) -> Option<(u32, u32)> {
    let chapter = row.first()?.trim().parse().ok()?;
    let verse = row.get(1)?.trim().parse().ok()?;
    Some((chapter, verse))
}

/// Import the RP2018 NT from an extracted `editions/rp2018-2023` directory into the v2 DB at `db_path`.
pub fn import_rp(edition_dir: &Path, db_path: &Path) -> Result<RpReport> {
    if !edition_dir.is_dir() {
        return Err(ContentError::NotADirectory(
            edition_dir.display().to_string(),
        ));
    }
    let text_dir = edition_dir.join("csv/accented/no-variants");
    let tag_dir = edition_dir.join("csv/strongs/with-parsing");
    let mut records = Vec::new();
    let mut missing_books = Vec::new();
    let mut verses_without_tokens = 0;

    for (code, work) in RP_BOOKS {
        let text_path = text_dir.join(format!("{code}.csv"));
        let tag_path = tag_dir.join(format!("{code}.csv"));
        if !text_path.is_file() || !tag_path.is_file() {
            missing_books.push((*code).to_string());
            continue;
        }
        let mut tokens_by_verse: HashMap<(u32, u32), Vec<Token>> = HashMap::new();
        for row in read_csv(&tag_path)?.iter().skip(1) {
            if let (Some(key), Some(line)) = (verse_key(row), row.get(2)) {
                tokens_by_verse.insert(key, parse_tagged_line(line));
            }
        }
        for row in read_csv(&text_path)?.iter().skip(1) {
            let (Some((chapter, verse)), Some(raw)) = (verse_key(row), row.get(2)) else {
                continue;
            };
            let text = raw.replace('\u{00B6}', " ");
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            let tokens = tokens_by_verse
                .remove(&(chapter, verse))
                .unwrap_or_default();
            if tokens.is_empty() {
                verses_without_tokens += 1;
            }
            records.push(VerseRecord {
                work: (*work).to_string(),
                chapter,
                verse,
                native_ref: format!("{work} {chapter}:{verse}"),
                text,
                tokens,
            });
        }
    }

    let mut conn = corpus::open_v2(db_path)?;
    let counts = corpus::replace_witness(&mut conn, &rp_spec(), &records)?;
    Ok(RpReport {
        counts,
        missing_books,
        verses_without_tokens,
    })
}
