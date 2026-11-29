//! Post-processing for our own OCR transcription of Swete's Septuagint
//! (`docs/SWETE_OCR.md`).
//!
//! Input: tesseract `tsv` or `hocr` output for scan pages of
//! H. B. Swete, *The Old Testament in Greek* (public domain, archive.org).
//! Output: per-verse rows for the corpus v2 witness `grc-swete` (CC0, ours),
//! the critical apparatus kept apart as raw variant data, and a low-confidence
//! word list for proofreading.
//!
//! The transcription comes only from the public-domain scans plus this code.
//! Digital editions (eBible grclxx, eliranwong, CCAT) are never read by the
//! pipeline itself. The optional QA helpers ([`cer`], [`usfm_verse_sets`])
//! may be pointed at such a file in a scratch directory to *measure* error
//! rates; they return numbers and mismatch lists only and never feed text back
//! into the transcription.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::error::{io_err, ContentError, Result};
use crate::swete_align::{align, Alignment, Costs, LineObs, PageAnchor};

/// Witness id of the transcription.
pub const WITNESS_ID: &str = "grc-swete";

/// One OCR word with its box and confidence (0..=100).
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub block: u32,
    pub par: u32,
    pub line: u32,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub conf: f32,
    pub text: String,
}

impl OcrWord {
    fn right(&self) -> i32 {
        self.left + self.width
    }
}

/// One scanned page of OCR output.
#[derive(Debug, Clone)]
pub struct OcrPage {
    pub label: String,
    pub width: i32,
    pub height: i32,
    pub words: Vec<OcrWord>,
    /// Margin-strip re-OCR readings (digit-focused second pass, `swete_margin`); empty when not run.
    pub margin: Vec<MarginReading>,
}

/// One margin-strip reading: a short text read from a crop beside one text line.
#[derive(Debug, Clone, PartialEq)]
pub struct MarginReading {
    /// True for the right margin strip, false for the left.
    pub right_side: bool,
    /// Vertical centre of the text line the strip was cut for (page pixels).
    pub cy: i32,
    pub text: String,
    pub conf: f32,
}

fn bad(msg: impl Into<String>) -> ContentError {
    ContentError::Json {
        path: "swete-ocr".into(),
        message: msg.into(),
    }
}

/// Parse tesseract TSV (`tesseract in out tsv`). Only word rows (level 5) with text are kept.
pub fn parse_tsv(label: &str, input: &str) -> Result<OcrPage> {
    let (mut width, mut height) = (0, 0);
    let mut words = Vec::new();
    for (n, row) in input.lines().enumerate() {
        if n == 0 && row.starts_with("level") {
            continue;
        }
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 11 {
            continue;
        }
        let num = |i: usize| cols[i].trim().parse::<i32>().unwrap_or(0);
        match cols[0].trim() {
            "1" => {
                width = num(8);
                height = num(9);
            }
            "5" => {
                let text = cols.get(11).copied().unwrap_or("").trim().to_string();
                if text.is_empty() {
                    continue;
                }
                words.push(OcrWord {
                    block: num(2) as u32,
                    par: num(3) as u32,
                    line: num(4) as u32,
                    left: num(6),
                    top: num(7),
                    width: num(8),
                    height: num(9),
                    conf: cols[10].trim().parse::<f32>().unwrap_or(0.0),
                    text,
                });
            }
            _ => {}
        }
    }
    if width <= 0 || height <= 0 {
        return Err(bad(format!("{label}: TSV has no page row (level 1)")));
    }
    Ok(OcrPage {
        label: label.to_string(),
        width,
        height,
        words,
        margin: Vec::new(),
    })
}

fn unescape_html(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Parse tesseract hOCR. Lines come from `ocr_line` spans, words from `ocrx_word` spans.
pub fn parse_hocr(label: &str, input: &str) -> Result<OcrPage> {
    let page_re = re!(r"class='ocr_page'[^>]*bbox (\d+) (\d+) (\d+) (\d+)");
    let tok_re = re!(
        r"(?s)class=.ocr_line.[^>]*>|<span class=.ocrx_word.[^>]*title=.bbox (\d+) (\d+) (\d+) (\d+); x_wconf (-?\d+)[^>]*>(.*?)</span>"
    );
    let Some(p) = page_re.captures(input) else {
        return Err(bad(format!("{label}: hOCR has no ocr_page bbox")));
    };
    let g = |c: &regex::Captures<'_>, i: usize| c[i].parse::<i32>().unwrap_or(0);
    let (width, height) = (g(&p, 3), g(&p, 4));
    let tag_re = re!(r"<[^>]*>");
    let mut words = Vec::new();
    let mut line = 0u32;
    for c in tok_re.captures_iter(input) {
        if c.get(1).is_none() {
            line += 1;
            continue;
        }
        let (l, t, r, b) = (g(&c, 1), g(&c, 2), g(&c, 3), g(&c, 4));
        let text = unescape_html(tag_re.replace_all(&c[6], "").trim());
        if text.is_empty() {
            continue;
        }
        words.push(OcrWord {
            block: 1,
            par: 1,
            line,
            left: l,
            top: t,
            width: r - l,
            height: b - t,
            conf: c[5].parse::<f32>().unwrap_or(0.0),
            text,
        });
    }
    Ok(OcrPage {
        label: label.to_string(),
        width,
        height,
        words,
        margin: Vec::new(),
    })
}

// ---------------------------------------------------------------- script helpers

fn is_greek_letter(c: char) -> bool {
    (('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c))
        && c.is_alphabetic()
}

fn is_combining(c: char) -> bool {
    ('\u{0300}'..='\u{036F}').contains(&c)
}

fn is_latin_letter(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn nfc(s: &str) -> String {
    use unicode_normalization_alignments::UnicodeNormalization;
    s.nfc().map(|(c, _)| c).collect()
}

/// NFD (decompose) used by validation and folding.
pub(crate) fn nfd(s: &str) -> String {
    use unicode_normalization_alignments::UnicodeNormalization;
    s.nfd().map(|(c, _)| c).collect()
}

/// Latin letters that look like a Greek letter in this typeface.
fn latin_to_greek(c: char) -> Option<char> {
    Some(match c {
        'o' => 'ο',
        'v' => 'ν',
        'x' => 'χ',
        'a' => 'α',
        'e' => 'ε',
        'i' => 'ι',
        'u' => 'υ',
        'p' => 'ρ',
        'k' => 'κ',
        'y' => 'γ',
        'A' => 'Α',
        'B' => 'Β',
        'E' => 'Ε',
        'Z' => 'Ζ',
        'H' => 'Η',
        'I' => 'Ι',
        'K' => 'Κ',
        'M' => 'Μ',
        'N' => 'Ν',
        'O' => 'Ο',
        'P' => 'Ρ',
        'T' => 'Τ',
        'Y' => 'Υ',
        'X' => 'Χ',
        _ => return None,
    })
}

fn roman_value(s: &str) -> Option<u32> {
    // Greek look-alikes of roman capitals (Ι, Χ) are accepted; accents are ignored.
    let mut total = 0u32;
    let mut prev = 0u32;
    let letters: Vec<char> = nfd(s)
        .chars()
        .filter(|c| !is_combining(*c))
        .map(|c| match c {
            'Ι' => 'I',
            'Χ' => 'X',
            'Ν' => 'N',
            other => other,
        })
        .collect();
    if letters.is_empty() || letters.len() > 7 {
        return None;
    }
    for c in letters.iter().rev() {
        let v = match c {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            'L' => 50,
            'C' => 100,
            _ => return None,
        };
        if v < prev {
            total = total.checked_sub(v)?;
        } else {
            total += v;
            prev = v;
        }
    }
    (total > 0).then_some(total)
}

/// Value of a Greek alphabetic numeral such as `ΚΓ'` (psalm headings).
pub fn greek_numeral_value(s: &str) -> Option<u32> {
    let mut total = 0;
    let mut n = 0;
    for c in nfd(s).chars().filter(|c| !is_combining(*c)) {
        if "′ʹ'’΄᾽".contains(c) {
            continue;
        }
        total += match c.to_uppercase().next().unwrap_or(c) {
            'Α' => 1,
            'Β' => 2,
            'Γ' => 3,
            'Δ' => 4,
            'Ε' => 5,
            'Ϛ' => 6,
            'Ζ' => 7,
            'Η' => 8,
            'Θ' => 9,
            'Ι' => 10,
            'Κ' => 20,
            'Λ' => 30,
            'Μ' => 40,
            'Ν' => 50,
            'Ξ' => 60,
            'Ο' => 70,
            'Π' => 80,
            'Ϟ' => 90,
            'Ρ' => 100,
            _ => return None,
        };
        n += 1;
    }
    (n > 0 && total > 0).then_some(total)
}

fn is_heading_numeral(text: &str) -> bool {
    let stripped: String = nfd(text).chars().filter(|c| !is_combining(*c)).collect();
    re!(r"^[ΑΒΓΔΕϚΖΗΘΙΚΛΜΝΞΟΠϞΡΣΤ]{1,4}['’′ʹ΄᾽]$").is_match(&stripped)
}

// ---------------------------------------------------------------- validation

/// Problems found by [`validate_word`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WordIssue {
    /// A combining mark with no valid base, or a second accent/breathing on one letter.
    BadCombining,
    /// An accent, breathing, iota subscript or diaeresis on a letter that cannot carry it.
    MarkOnWrongLetter,
    /// Latin letters mixed into a Greek word (after look-alike fixing).
    LatinMixed,
    /// A character that does not belong in running Greek text (digit, quote, symbol).
    StrayChar,
    /// Final sigma inside a word or plain sigma at the end.
    SigmaPosition,
}

/// Check a (NFC) Greek word for polytonic well-formedness.
pub fn validate_word(word: &str) -> Vec<WordIssue> {
    let mut issues = Vec::new();
    let mut base: Option<char> = None;
    let (mut accents, mut breathings, mut subs, mut diae) = (0, 0, 0, 0);
    let marks_on_base = |issues: &mut Vec<WordIssue>, b: Option<char>, a, br, s, d| {
        let Some(b) = b else { return };
        let lower = b.to_lowercase().next().unwrap_or(b);
        let vowel = "αεηιουω".contains(lower);
        if a > 1 || br > 1 || s > 1 || d > 1 || (br > 0 && d > 0) {
            issues.push(WordIssue::BadCombining);
        }
        if (a > 0 && !vowel)
            || (br > 0 && !vowel && lower != 'ρ')
            || (s > 0 && !"αηω".contains(lower))
            || (d > 0 && !"ιυ".contains(lower))
        {
            issues.push(WordIssue::MarkOnWrongLetter);
        }
    };
    for c in nfd(word).chars() {
        if is_combining(c) {
            match c {
                '\u{0301}' | '\u{0300}' | '\u{0342}' => accents += 1,
                '\u{0313}' | '\u{0314}' => breathings += 1,
                '\u{0345}' => subs += 1,
                '\u{0308}' => diae += 1,
                '\u{0304}' | '\u{0306}' => {}
                _ => issues.push(WordIssue::BadCombining),
            }
            if base.is_none() {
                issues.push(WordIssue::BadCombining);
            }
            continue;
        }
        marks_on_base(&mut issues, base, accents, breathings, subs, diae);
        (accents, breathings, subs, diae) = (0, 0, 0, 0);
        base = Some(c);
        if is_greek_letter(c) {
            continue;
        }
        if is_latin_letter(c) {
            issues.push(WordIssue::LatinMixed);
        } else if !matches!(
            c,
            '.' | ',' | '·' | ';' | ':' | '\u{2019}' | '-' | '[' | ']' | '(' | ')' | '\u{03F2}'
        ) {
            issues.push(WordIssue::StrayChar);
        }
    }
    marks_on_base(&mut issues, base, accents, breathings, subs, diae);
    let letters: Vec<char> = word.chars().filter(|c| is_greek_letter(*c)).collect();
    if let Some(pos) = letters.iter().position(|c| *c == 'ς') {
        if pos + 1 != letters.len() {
            issues.push(WordIssue::SigmaPosition);
        }
    }
    if letters.last() == Some(&'σ') && letters.len() > 1 {
        issues.push(WordIssue::SigmaPosition);
    }
    issues.sort_by_key(|i| format!("{i:?}"));
    issues.dedup();
    issues
}

/// Result of cleaning one OCR word.
#[derive(Debug, Clone, PartialEq)]
pub struct CleanWord {
    pub text: String,
    pub fixes: Vec<&'static str>,
    pub issues: Vec<WordIssue>,
}

/// Normalise one OCR token: strip OCR quote junk, unify apostrophes, fix Latin look-alikes by script
/// context, repair sigma position, NFC, then validate.
pub fn clean_word(raw: &str) -> CleanWord {
    let mut fixes = Vec::new();
    let mut s: String = raw
        .chars()
        .filter(|c| !matches!(c, '“' | '”' | '«' | '»' | '‘' | '„' | '"'))
        .map(|c| match c {
            '\u{1FBD}' | '\u{02BC}' | '\u{1FBF}' | '\u{0027}' | '\u{2018}' | '\u{1FFD}' => {
                '\u{2019}'
            }
            '\u{1FBE}' => 'ι',
            other => other,
        })
        .collect();
    // Greek ano teleia / question mark normalise through NFC; make the dot variants explicit.
    s = s.replace('\u{0387}', "\u{00B7}").replace('\u{037E}', ";");
    let (greek, latin) = s.chars().fold((0, 0), |(g, l), c| {
        (
            g + usize::from(is_greek_letter(c)),
            l + usize::from(is_latin_letter(c)),
        )
    });
    let all_mappable = s
        .chars()
        .filter(|c| is_latin_letter(*c))
        .all(|c| latin_to_greek(c).is_some());
    if latin > 0 && all_mappable && (greek > 0 || latin >= 3) {
        s = s.chars().map(|c| latin_to_greek(c).unwrap_or(c)).collect();
        fixes.push("latin-lookalike");
    }
    let before = s.clone();
    s = nfc(&s);
    if s != before {
        fixes.push("nfc");
    }
    // Sigma position: medial sigma form is σ, final is ς.
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, c) in chars.iter().enumerate() {
        let next_is_letter = chars[i + 1..].iter().any(|n| is_greek_letter(*n));
        let c = match (*c, next_is_letter) {
            ('ς', true) => 'σ',
            ('σ', false) if i > 0 && chars[..i].iter().any(|p| is_greek_letter(*p)) => 'ς',
            (other, _) => other,
        };
        out.push(c);
    }
    if out != s {
        fixes.push("sigma");
    }
    let issues = validate_word(&out);
    CleanWord {
        text: out,
        fixes,
        issues,
    }
}

// ---------------------------------------------------------------- layout

/// Layout knobs (fractions of page size).
#[derive(Debug, Clone)]
pub struct LayoutOptions {
    /// Lines whose centre is above this fraction of the page height are the running head.
    pub header_frac: f32,
    /// Lines whose top is below this fraction are the footer (page number, signature mark).
    pub footer_frac: f32,
    /// Apparatus starts after the largest vertical gap, which must be this many times the typical line pitch.
    pub gap_ratio: f32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            header_frac: 0.095,
            footer_frac: 0.945,
            gap_ratio: 1.3,
        }
    }
}

#[derive(Debug, Clone)]
struct Group {
    words: Vec<OcrWord>,
    top: i32,
    bottom: i32,
}

impl Group {
    fn cy(&self) -> i32 {
        (self.top + self.bottom) / 2
    }
    fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
    fn mean_conf(&self) -> f32 {
        if self.words.is_empty() {
            return 0.0;
        }
        self.words.iter().map(|w| w.conf).sum::<f32>() / self.words.len() as f32
    }
}

fn group_lines(page: &OcrPage) -> Vec<Group> {
    let mut map: BTreeMap<(u32, u32, u32), Vec<OcrWord>> = BTreeMap::new();
    for w in &page.words {
        map.entry((w.block, w.par, w.line))
            .or_default()
            .push(w.clone());
    }
    let mut groups: Vec<Group> = map
        .into_values()
        .map(|mut words| {
            words.sort_by_key(|w| w.left);
            let top = words.iter().map(|w| w.top).min().unwrap_or(0);
            let bottom = words.iter().map(|w| w.top + w.height).max().unwrap_or(0);
            Group { words, top, bottom }
        })
        .collect();
    groups.sort_by_key(Group::cy);
    groups
}

/// A group is "wordy" when it holds real Greek words (>= 3 letters) that make up most of its letters.
/// Accent specks and rule fragments tesseract reports as extra lines fail this.
fn is_wordy(g: &Group) -> bool {
    let mut in_words = 0usize;
    let mut total = 0usize;
    let mut real = 0usize;
    for w in &g.words {
        let n = w.text.chars().filter(|c| c.is_alphabetic()).count();
        total += n;
        if w.text.chars().filter(|c| is_greek_letter(*c)).count() >= 3 {
            real += 1;
            in_words += n;
        }
    }
    real >= 1 && total > 0 && in_words * 10 >= total * 6
}

/// Where a body line's margin material sits.
#[derive(Debug, Clone, Default)]
struct Margins {
    verse_numbers: Vec<u32>,
    /// Numerals read with low confidence by the main pass (dropped when the strip re-OCR read the line).
    weak: Vec<u32>,
    chapter_roman: Option<u32>,
    /// The roman token read as digits (`II` as 11): the verse reading when it is not the next chapter.
    roman_alt: Option<u32>,
    sigla: Vec<String>,
    /// A strip re-OCR reading (or its absence) was merged for this line.
    reocr: bool,
}

#[derive(Debug, Clone)]
struct BodyLine {
    cy: i32,
    words: Vec<OcrWord>,
    margins: Margins,
}

/// Header found in the running head, e.g. `I 15` on a verso (first verse starting on the page)
/// or `II 16` on a recto (last verse starting on the page).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunningHead {
    /// `None` when the roman numeral was misread; the verse is still checked.
    pub chapter: Option<u32>,
    pub verse: u32,
    /// True when the reference sits on the left of the page (first verse beginning on the page).
    pub left: bool,
}

/// An apparatus line kept as raw variant data.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApparatusLine {
    pub page: String,
    pub text: String,
    pub mean_conf: f32,
}

#[derive(Debug, Clone)]
struct PageLayout {
    label: String,
    head: Option<RunningHead>,
    body: Vec<BodyLine>,
    heading_lines: Vec<(i32, String)>,
    apparatus: Vec<ApparatusLine>,
    dropped_noise_lines: usize,
}

fn parse_running_head(g: &Group, page_w: i32) -> Option<RunningHead> {
    let mut roman = None;
    let mut num = None;
    let mut cx = 0;
    for w in &g.words {
        let t = w.text.trim_matches(|c: char| !c.is_alphanumeric());
        if t.chars().all(|c| c.is_ascii_digit()) && !t.is_empty() {
            num = t.parse::<u32>().ok();
            cx = w.left;
        } else if let Some(v) = roman_value(t) {
            roman = Some(v);
        }
    }
    Some(RunningHead {
        chapter: roman,
        verse: num?,
        left: cx < page_w / 2,
    })
}

/// Text-column geometry of one page, measured from word boxes: the margin columns are whatever lies
/// outside the text column (numerals and sigla left, sigla right, numerals right on verso pages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageGeometry {
    pub text_left: i32,
    pub text_right: i32,
    /// Words whose right edge is at or left of this x are in the left margin column.
    pub left_zone_right: i32,
    /// Words whose left edge is at or right of this x are in the right margin column.
    pub right_zone_left: i32,
    /// False when too few text lines were found and the fixed fractions of the page width were used.
    pub detected: bool,
    /// Median pitch between text lines (px).
    pub pitch: i32,
}

/// Detect the text column and margin columns of a page from its word boxes.
pub fn page_geometry(page: &OcrPage) -> PageGeometry {
    let groups = group_lines(page);
    let (mut lefts, mut rights, mut cys) = (Vec::new(), Vec::new(), Vec::new());
    // Only the upper part of the page: the apparatus below runs the full width and would skew the edges.
    let (y0, y1) = (page.height / 10, page.height * 62 / 100);
    for g in groups
        .iter()
        .filter(|g| is_wordy(g) && g.words.len() >= 4 && g.cy() > y0 && g.cy() < y1)
    {
        let real: Vec<&OcrWord> = g
            .words
            .iter()
            .filter(|w| w.text.chars().filter(|c| is_greek_letter(*c)).count() >= 3)
            .collect();
        if let (Some(f), Some(l)) = (real.first(), real.last()) {
            lefts.push(f.left);
            rights.push(l.right());
            cys.push(g.cy());
        }
    }
    cys.sort_unstable();
    let mut gaps: Vec<i32> = cys
        .windows(2)
        .map(|p| p[1] - p[0])
        .filter(|d| *d > 15)
        .collect();
    gaps.sort_unstable();
    let pitch = gaps.get(gaps.len() / 2).copied().unwrap_or(60);
    let w = page.width;
    let wf = w as f32;
    // Verse pages are ragged: take the outer edges (10th and 90th percentile) rather than a mode.
    let pct = |v: &[i32], q: usize| {
        let mut v = v.to_vec();
        v.sort_unstable();
        v.get((v.len().saturating_sub(1)) * q / 100).copied()
    };
    match (pct(&lefts, 10), pct(&rights, 90)) {
        (Some(l), Some(r)) if lefts.len() >= 6 && r > l + w / 3 => PageGeometry {
            text_left: l,
            text_right: r,
            left_zone_right: l - (wf * 0.002) as i32,
            right_zone_left: r + (wf * 0.003) as i32,
            detected: true,
            pitch,
        },
        _ => PageGeometry {
            text_left: (wf * 0.13) as i32,
            text_right: (wf * 0.90) as i32,
            left_zone_right: (wf * 0.13) as i32,
            right_zone_left: (wf * 0.90) as i32,
            detected: false,
            pitch,
        },
    }
}

/// Split one page into running head, body (with margin material), apparatus and footer.
fn layout_page(page: &OcrPage, opts: &LayoutOptions) -> PageLayout {
    let h = page.height as f32;
    let w = page.width;
    let geom = page_geometry(page);
    let mut groups = group_lines(page);
    let mut head = None;
    let mut heading_lines = Vec::new();
    let mut dropped = 0;
    // Running head.
    if let Some(first) = groups.first() {
        if (first.cy() as f32) < h * opts.header_frac {
            head = parse_running_head(first, w);
            groups.remove(0);
        } else if let Some(i) = groups
            .iter()
            .position(|g| (g.cy() as f32) < h * opts.header_frac && g.words.len() >= 2)
        {
            head = parse_running_head(&groups[i], w);
            groups.remove(i);
        }
    }
    // Footer and noise.
    let mut kept: Vec<Group> = Vec::new();
    let mut leftovers: Vec<Group> = Vec::new();
    for g in groups {
        if (g.top as f32) > h * opts.footer_frac {
            continue;
        }
        let isolated_heading = g.words.len() == 1 && is_heading_numeral(&g.words[0].text);
        if isolated_heading {
            heading_lines.push((g.cy(), g.words[0].text.clone()));
            continue;
        }
        if is_wordy(&g)
            || g.words.iter().any(|w| {
                w.text.chars().all(|c| c.is_ascii_digit()) && w.conf > 80.0 && g.words.len() == 1
            })
        {
            kept.push(g);
        } else {
            dropped += 1;
            leftovers.push(g);
        }
    }
    // Merge groups that tesseract split across one visual line; drop near-duplicate groups
    // (tesseract sometimes reports the same line twice, the second time with a worse reading).
    let mut merged: Vec<Group> = Vec::new();
    let pitch = {
        let mut gaps: Vec<i32> = kept.windows(2).map(|p| p[1].cy() - p[0].cy()).collect();
        gaps.sort_unstable();
        gaps.get(gaps.len() / 2).copied().unwrap_or(60).max(20)
    };
    for g in kept {
        match merged.last_mut() {
            Some(prev) if (g.cy() - prev.cy()).abs() * 100 < pitch * 35 => {
                let overlapping = |a: &Group, b: &Group| {
                    a.words
                        .iter()
                        .filter(|w| {
                            b.words
                                .iter()
                                .any(|o| o.left < w.right() && w.left < o.right())
                        })
                        .count()
                };
                let small = prev.words.len().min(g.words.len()).max(1);
                if small >= 3 && overlapping(prev, &g) * 2 > small {
                    if g.mean_conf() > prev.mean_conf() {
                        *prev = g;
                    }
                } else {
                    prev.words.extend(g.words);
                    prev.words.sort_by_key(|w| w.left);
                    prev.top = prev.top.min(g.top);
                    prev.bottom = prev.bottom.max(g.bottom);
                }
            }
            _ => merged.push(g),
        }
    }
    // Apparatus: after the first vertical gap in the lower part of the page that is clearly wider than
    // the line pitch and is not just a removed heading line.
    let mut split_at = merged.len();
    for i in 1..merged.len() {
        let delta = (merged[i].cy() - merged[i - 1].cy()) as f32;
        let heading_inside = heading_lines
            .iter()
            .any(|(y, _)| *y > merged[i - 1].cy() && *y < merged[i].cy());
        if merged[i].cy() as f32 > h * 0.4
            && delta >= opts.gap_ratio * pitch as f32
            && !heading_inside
        {
            split_at = i;
            break;
        }
    }
    let apparatus: Vec<ApparatusLine> = merged[split_at..]
        .iter()
        .map(|g| ApparatusLine {
            page: page.label.clone(),
            text: nfc(&g.text()),
            mean_conf: g.mean_conf(),
        })
        .collect();
    // Verso pages print numerals in the right margin, recto pages in the left. The running head says
    // which side we are on; without one, count candidate margin tokens on each side.
    let numerals_right = match &head {
        Some(hd) => hd.left,
        None => {
            let right = merged[..split_at]
                .iter()
                .filter(|g| {
                    g.words.last().is_some_and(|l| {
                        l.left >= geom.right_zone_left && l.text.chars().count() <= 3
                    })
                })
                .count();
            let left = merged[..split_at]
                .iter()
                .filter(|g| {
                    g.words
                        .first()
                        .is_some_and(|f| f.right() <= geom.left_zone_right)
                })
                .count();
            right > left
        }
    };
    let mut body: Vec<BodyLine> = merged[..split_at]
        .iter()
        .map(|g| extract_margins(g, &geom, numerals_right))
        .collect();
    // Margin numerals are small and tesseract often reports them as their own "line", which the noise
    // filter drops. Salvage numerals, roman chapter numerals and sigla from those groups and attach
    // them to the nearest body line.
    for g in &leftovers {
        for word in &g.words {
            let in_left = word.right() <= geom.left_zone_right;
            let in_right = numerals_right && word.left >= geom.right_zone_left;
            if !in_left && !in_right {
                continue;
            }
            let Some(m) = classify_margin(&word.text, in_left) else {
                continue;
            };
            if m == MarginTok::UnknownVerse {
                continue;
            }
            let Some(target) = body
                .iter_mut()
                .min_by_key(|b| (b.cy - (word.top + word.height / 2)).abs())
                .filter(|b| {
                    ((b.cy - (word.top + word.height / 2)).abs() as f32) < 0.8 * pitch as f32
                })
            else {
                continue;
            };
            match m {
                MarginTok::Verse(n) => target.margins.verse_numbers.push(n),
                MarginTok::Chapter(c, alt) => {
                    target.margins.chapter_roman = Some(c);
                    target.margins.roman_alt = alt;
                }
                MarginTok::Siglum => target.margins.sigla.push(word.text.clone()),
                MarginTok::UnknownVerse => {}
            }
        }
    }
    // Merge the margin-strip re-OCR readings (one strip per text line and side).
    for r in &page.margin {
        let Some(target) = body
            .iter_mut()
            .min_by_key(|b| (b.cy - r.cy).abs())
            .filter(|b| (b.cy - r.cy).abs() * 2 < pitch)
        else {
            continue;
        };
        for text in r.text.split_whitespace() {
            match classify_margin(text, !r.right_side) {
                Some(MarginTok::Verse(n)) if r.conf >= 50.0 || n > 9 => {
                    target.margins.verse_numbers.push(n);
                    // Only a confident strip reading overrides the weak numerals of the main pass.
                    target.margins.reocr |= r.conf >= 60.0;
                    target.margins.weak.retain(|w| *w != n);
                }
                Some(MarginTok::Chapter(c, alt)) => {
                    target.margins.chapter_roman = Some(c);
                    target.margins.roman_alt = alt;
                }
                _ => {}
            }
        }
    }
    for b in &mut body {
        if b.margins.reocr {
            // The strip reading is authoritative; keep main-pass numerals only when they were confident.
            let weak = b.margins.weak.clone();
            b.margins.verse_numbers.retain(|n| !weak.contains(n));
        }
        b.margins.verse_numbers.sort_unstable();
        b.margins.verse_numbers.dedup();
    }
    PageLayout {
        label: page.label.clone(),
        head,
        body,
        heading_lines,
        apparatus,
        dropped_noise_lines: dropped,
    }
}

fn is_siglum(t: &str) -> bool {
    let t = t.trim();
    !t.is_empty()
        && t.chars().count() <= 2
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || matches!(c, '§' | '¶' | 'Α' | 'Β' | 'Ε' | 'Δ'))
}

/// Margin value of a token printed in the margin column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarginTok {
    Verse(u32),
    /// A verse number the OCR could not read (garbled digits); the verse is inferred from the sequence.
    UnknownVerse,
    Chapter(u32, Option<u32>),
    Siglum,
}

/// Swete prints margin numerals with old-style forms: a small `ι`/capital `I` for 1 and an `o` for 0
/// (`ιο` = 10, `ιι` = 11). OCR also reads them as `τ`, `l`, `|`. Maps such a token to its digits.
fn oldstyle_value(t: &str) -> Option<u32> {
    let mut digits = String::new();
    for c in nfd(t).chars().filter(|c| !is_combining(*c)) {
        digits.push(match c {
            '0'..='9' => c,
            'ι' | 'Ι' | 'I' | 'l' | '|' | 'i' | 'τ' | '!' => '1',
            'o' | 'O' | 'ο' | 'Ο' => '0',
            _ => return None,
        });
    }
    if digits.is_empty() || digits.len() > 3 {
        return None;
    }
    if digits.starts_with('0') && digits.len() > 1 {
        return None;
    }
    digits.parse().ok()
}

fn classify_margin(t: &str, left_side: bool) -> Option<MarginTok> {
    let trimmed = t.trim_matches(|c: char| !c.is_alphanumeric() && c != '§' && c != '¶');
    if trimmed.chars().count() > 4 {
        return None;
    }
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return trimmed.parse().ok().map(MarginTok::Verse);
    }
    if is_romanish(trimmed) && !trimmed.is_empty() {
        let alt = oldstyle_value(trimmed).filter(|_| {
            nfd(trimmed)
                .chars()
                .filter(|c| !is_combining(*c))
                .all(|c| matches!(c, 'I' | 'Ι'))
        });
        return roman_value(trimmed).map(|r| MarginTok::Chapter(r, alt));
    }
    if let Some(v) = oldstyle_value(trimmed) {
        if trimmed.chars().count() >= 2 || trimmed.chars().any(|c| "ιlτ|i".contains(c)) {
            return Some(if v == 0 {
                MarginTok::UnknownVerse
            } else {
                MarginTok::Verse(v)
            });
        }
        if v == 0 {
            return Some(MarginTok::UnknownVerse);
        }
    }
    if is_siglum(trimmed) || trimmed.starts_with('§') || trimmed.starts_with('¶') {
        return Some(MarginTok::Siglum);
    }
    if !left_side && trimmed.chars().count() <= 3 {
        // Garbled numeral in the right margin (tau for 1, etc.): keep the digits if any.
        let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
        let digit_like = trimmed.chars().all(|c| "τιΙοΟlI|".contains(c));
        if digits.is_empty() && !digit_like {
            return None;
        }
        return Some(digits.parse().map_or(MarginTok::UnknownVerse, |n: u32| {
            if trimmed.chars().all(|c| c.is_ascii_digit()) {
                MarginTok::Verse(n)
            } else {
                MarginTok::UnknownVerse
            }
        }));
    }
    None
}

/// Peel verse numerals, chapter numerals and manuscript sigla off the margin columns of a line.
/// Swete prints the text column between roughly 0.13 and 0.90 of the page width; numerals and
/// sigla sit outside it (left on recto pages, right on verso pages, sigla on either side).
fn extract_margins(g: &Group, geom: &PageGeometry, numerals_right: bool) -> BodyLine {
    let mut words = g.words.clone();
    let mut margins = Margins::default();
    let put = |m: MarginTok, text: &str, conf: f32, margins: &mut Margins| match m {
        MarginTok::Verse(n) => {
            margins.verse_numbers.push(n);
            if conf < 85.0 {
                margins.weak.push(n);
            }
        }
        MarginTok::UnknownVerse => margins.verse_numbers.push(0),
        MarginTok::Chapter(c, alt) => {
            margins.chapter_roman = Some(c);
            margins.roman_alt = alt;
        }
        MarginTok::Siglum => margins.sigla.push(text.to_string()),
    };
    // Left margin column.
    while words.len() >= 2 {
        let first = &words[0];
        let gap = words[1].left - first.right();
        if first.right() > geom.left_zone_right || gap < first.height / 2 {
            break;
        }
        let Some(m) = classify_margin(&first.text, true) else {
            break;
        };
        put(m, &first.text.clone(), first.conf, &mut margins);
        words.remove(0);
    }
    // Right margin column (verso pages only carry numerals there; on recto pages only sigla).
    while words.len() >= 2 {
        let last = &words[words.len() - 1];
        if last.left < geom.right_zone_left {
            break;
        }
        let Some(m) = classify_margin(&last.text, !numerals_right) else {
            break;
        };
        if !numerals_right && m != MarginTok::Siglum {
            break;
        }
        put(m, &last.text.clone(), last.conf, &mut margins);
        words.pop();
    }
    margins.verse_numbers.sort_unstable();
    BodyLine {
        cy: g.cy(),
        words,
        margins,
    }
}

fn is_romanish(t: &str) -> bool {
    !t.is_empty()
        && nfd(t)
            .chars()
            .filter(|c| !is_combining(*c))
            .all(|c| matches!(c, 'I' | 'V' | 'X' | 'L' | 'C' | 'Ι' | 'Χ'))
}

// ---------------------------------------------------------------- tokens and verse segmentation

#[derive(Debug, Clone)]
struct Tok {
    text: String,
    conf: f32,
    page: usize,
    bbox: [i32; 4],
    digit_prefix: Option<u32>,
    junk_prefix: bool,
    /// A superscript verse number read as a letter fused to the front of the word ("ὁκαὶ").
    fused: bool,
}

#[derive(Debug, Clone)]
struct TextLine {
    page: usize,
    toks: Vec<Tok>,
    margins: Margins,
    /// Greek-numeral heading (psalm number) printed just above this line.
    heading_before: bool,
}

fn tokenize_line(page: usize, bl: &BodyLine) -> Vec<Tok> {
    let mut toks: Vec<Tok> = Vec::new();
    let mut pending_digits: Option<u32> = None;
    for w in &bl.words {
        let raw = w.text.as_str();
        let digits: String = raw
            .chars()
            .map(|c| match c {
                '⁰' => '0',
                '¹' => '1',
                '²' => '2',
                '³' => '3',
                '⁴' => '4',
                '⁵' => '5',
                '⁶' => '6',
                '⁷' => '7',
                '⁸' => '8',
                '⁹' => '9',
                o => o,
            })
            .collect();
        let lead_digits: String = digits.chars().take_while(char::is_ascii_digit).collect();
        let rest = &digits[lead_digits.len()..];
        if !lead_digits.is_empty() && rest.chars().all(|c| !c.is_alphanumeric()) {
            pending_digits = lead_digits.parse().ok();
            continue;
        }
        let lead_digit_val = lead_digits.parse::<u32>().ok().or(pending_digits.take());
        let rest_for_junk = if lead_digits.is_empty() { raw } else { rest };
        let junk_prefix = rest_for_junk
            .chars()
            .next()
            .is_some_and(|c| !is_greek_letter(c) && !matches!(c, '[' | '(' | '<' | '\u{2019}'));
        let body: String = if lead_digits.is_empty() {
            raw.to_string()
        } else {
            rest.to_string()
        };
        let body = body
            .trim_start_matches(|c: char| !is_greek_letter(c) && !matches!(c, '[' | '('))
            .to_string();
        let allowed_alone = matches!(
            body.as_str(),
            "." | "," | "·" | ";" | ":" | "\u{0387}" | "\u{037E}"
        );
        if body.is_empty() {
            continue;
        }
        if !body.chars().any(is_greek_letter) && !allowed_alone {
            continue;
        }
        let fused = {
            let n = body.chars().count();
            (4..=6).contains(&n) && (body.ends_with("καὶ") || body.ends_with("Καὶ"))
        };
        toks.push(Tok {
            text: body,
            conf: w.conf,
            page,
            bbox: [w.left, w.top, w.width, w.height],
            digit_prefix: lead_digit_val,
            junk_prefix,
            fused,
        });
    }
    toks
}

/// Row for one verse.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerseRow {
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    pub native_ref: String,
    pub text: String,
    /// `ocr` (needs review), `auto-checked`, `proofread`, `verified`.
    pub status: String,
    pub mean_conf: f32,
    pub pages: Vec<String>,
    pub flags: Vec<String>,
    /// True when the verse runs off the processed pages (first or last verse of the run).
    pub partial: bool,
    /// Editorial marks on single words: bracketed lacunae and editorial signs (see [`TokenFlag`]).
    #[serde(default)]
    pub token_flags: Vec<TokenFlag>,
}

/// An editorial mark on one word of a verse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenFlag {
    /// Index in the verse text split on single spaces.
    pub word_index: usize,
    /// `lacuna-open` / `lacuna-close` / `lacuna-inside` for bracketed text, `editorial` for `§ † ¶ ⟦⟧`.
    pub kind: String,
}

/// A word the proofreader must look at first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LowConfWord {
    pub chapter: u32,
    pub verse: u32,
    pub page: String,
    pub text: String,
    pub conf: f32,
    pub reasons: Vec<String>,
    /// Index of the word in the verse text split on single spaces.
    #[serde(default)]
    pub word_index: usize,
    /// Word box `[left, top, width, height]` on the page image (pixels).
    #[serde(default)]
    pub bbox: [i32; 4],
}

/// Run options.
#[derive(Debug, Clone)]
pub struct PostOptions {
    pub work: String,
    pub scan_id: String,
    /// First verse that begins on the first page. `None`: take it from a verso running head, else 1:1.
    pub start: Option<(u32, u32)>,
    pub low_conf: f32,
    pub layout: LayoutOptions,
    /// Soft structural prior: verse count per chapter (from a verse-structure reference; counts only, never
    /// text). Used to place chapter boundaries and reject implausible numerals. Empty = no prior.
    pub verse_counts: BTreeMap<u32, u32>,
}

impl Default for PostOptions {
    fn default() -> Self {
        Self {
            work: String::new(),
            scan_id: String::new(),
            start: None,
            low_conf: 85.0,
            layout: LayoutOptions::default(),
            verse_counts: BTreeMap::new(),
        }
    }
}

/// Everything [`post_process`] produces.
#[derive(Debug, Clone)]
pub struct PostOutput {
    pub verses: Vec<VerseRow>,
    pub apparatus: Vec<ApparatusLine>,
    pub lowconf: Vec<LowConfWord>,
    /// Text before the first verse marker (book title etc.), per page.
    pub leading_fragments: Vec<String>,
    /// Running-head checks that disagreed with our segmentation.
    pub head_mismatches: Vec<String>,
    pub dropped_noise_lines: usize,
}

struct Builder<'a> {
    opts: &'a PostOptions,
    labels: Vec<String>,
    verses: Vec<VerseRow>,
    cur: Option<usize>,
    words: Vec<(Tok, CleanWord)>,
    lowconf: Vec<LowConfWord>,
    flags: Vec<String>,
}

impl Builder<'_> {
    fn open(&mut self, chapter: u32, verse: u32, flag: Option<&str>) {
        self.close();
        self.verses.push(VerseRow {
            work: self.opts.work.clone(),
            chapter,
            verse,
            native_ref: format!("{chapter}:{verse}"),
            text: String::new(),
            status: "ocr".into(),
            mean_conf: 0.0,
            pages: Vec::new(),
            flags: flag.map(str::to_string).into_iter().collect(),
            partial: false,
            token_flags: Vec::new(),
        });
        self.cur = Some(self.verses.len() - 1);
        self.words.clear();
        self.flags.clear();
    }

    fn push(&mut self, mut tok: Tok) {
        // A superscript verse number at the start of a verse is often fused to the first word
        // ("ὁκαὶ" for 6 + καὶ) or read as a stray 1-2 letter word. Strip it and flag the verse.
        if self.words.is_empty() {
            let n = tok.text.chars().count();
            if n > 3 && (tok.text.ends_with("καὶ") || tok.text.ends_with("Καὶ")) && n <= 6 {
                let keep = if tok.text.ends_with("Καὶ") {
                    "Καὶ"
                } else {
                    "καὶ"
                };
                tok.text = keep.to_string();
                self.flag_current("marker-stripped");
            } else if n <= 2 && tok.conf < 80.0 && tok.digit_prefix.is_none() {
                self.flag_current("marker-stripped");
                return;
            }
        }
        let cw = clean_word(&tok.text);
        self.words.push((tok, cw));
    }

    fn flag_current(&mut self, flag: &str) {
        if let Some(i) = self.cur {
            self.verses[i].flags.push(flag.to_string());
        }
    }

    fn close(&mut self) {
        let Some(i) = self.cur.take() else { return };
        let mut text = String::new();
        let mut conf_sum = 0.0;
        let mut pages: BTreeSet<usize> = BTreeSet::new();
        let mut flags: BTreeSet<String> = self.verses[i].flags.iter().cloned().collect();
        let mut token_flags: Vec<TokenFlag> = Vec::new();
        let mut bracket_depth = 0i32;
        let mut n_words = 0usize;
        for (tok, cw) in &self.words {
            let punct_only = cw.text.chars().all(|c| !c.is_alphanumeric());
            if !text.is_empty() && !punct_only {
                text.push(' ');
            }
            if text.is_empty() || !punct_only {
                n_words += 1;
            }
            let word_index = n_words.saturating_sub(1);
            text.push_str(&cw.text);
            // Bracketed lacunae (`[τοῖ]ς`) and editorial signs become token flags.
            let opens = cw.text.matches(['[', '⟦']).count() as i32;
            let closes = cw.text.matches([']', '⟧']).count() as i32;
            if opens > 0 {
                token_flags.push(TokenFlag {
                    word_index,
                    kind: "lacuna-open".into(),
                });
            }
            if closes > 0 {
                token_flags.push(TokenFlag {
                    word_index,
                    kind: "lacuna-close".into(),
                });
            }
            if opens == 0 && closes == 0 && bracket_depth > 0 {
                token_flags.push(TokenFlag {
                    word_index,
                    kind: "lacuna-inside".into(),
                });
            }
            bracket_depth = (bracket_depth + opens - closes).max(0);
            if cw.text.contains(['§', '†', '¶']) {
                token_flags.push(TokenFlag {
                    word_index,
                    kind: "editorial".into(),
                });
            }
            conf_sum += tok.conf;
            pages.insert(tok.page);
            let mut reasons: Vec<String> = cw.issues.iter().map(|i| format!("{i:?}")).collect();
            reasons.extend(
                cw.fixes
                    .iter()
                    .filter(|f| **f == "latin-lookalike")
                    .map(|f| (*f).to_string()),
            );
            if tok.conf < self.opts.low_conf {
                reasons.push(format!("conf<{}", self.opts.low_conf));
            }
            if !reasons.is_empty() {
                for r in &reasons {
                    flags.insert(r.clone());
                }
                self.lowconf.push(LowConfWord {
                    chapter: self.verses[i].chapter,
                    verse: self.verses[i].verse,
                    page: self.labels[tok.page].clone(),
                    text: cw.text.clone(),
                    conf: tok.conf,
                    reasons,
                    word_index,
                    bbox: tok.bbox,
                });
            }
        }
        if token_flags.iter().any(|t| t.kind.starts_with("lacuna")) {
            flags.insert("lacuna".into());
        }
        if token_flags.iter().any(|t| t.kind == "editorial") {
            flags.insert("editorial-mark".into());
        }
        let n = self.words.len().max(1) as f32;
        let v = &mut self.verses[i];
        v.text = text;
        v.mean_conf = conf_sum / n;
        v.token_flags = token_flags;
        v.pages = pages.into_iter().map(|p| self.labels[p].clone()).collect();
        v.flags = flags.into_iter().collect();
        v.status = if v.flags.is_empty() && !v.text.is_empty() {
            "auto-checked".into()
        } else {
            "ocr".into()
        };
        self.words.clear();
    }
}

fn ends_sentence(t: &str) -> bool {
    t.ends_with(['.', '·', ':', ';', '\u{0387}', '\u{037E}'])
}

/// Choose the token index where verse `n` begins on this line.
fn boundary(
    line: &TextLine,
    n: u32,
    min_idx: usize,
    prev_end: Option<&str>,
) -> (usize, Option<&'static str>) {
    let toks = &line.toks;
    if let Some(i) = toks
        .iter()
        .enumerate()
        .position(|(i, t)| i >= min_idx && t.digit_prefix == Some(n))
    {
        return (i, None);
    }
    if let Some(i) = toks
        .iter()
        .enumerate()
        .position(|(i, t)| i > min_idx && i > 0 && t.junk_prefix)
    {
        return (i, Some("boundary-inferred-junk"));
    }
    if min_idx == 0 && prev_end.is_none_or(ends_sentence) {
        return (0, None);
    }
    if let Some(i) = (1..toks.len()).find(|&i| i >= min_idx && ends_sentence(&toks[i - 1].text)) {
        return (i, Some("boundary-inferred-punct"));
    }
    (
        min_idx.min(toks.len().saturating_sub(1)),
        Some("boundary-forced"),
    )
}

/// Parse a scan run into verses. Pages must be given in book order.
pub fn post_process(pages: &[OcrPage], opts: &PostOptions) -> PostOutput {
    post_process_with(pages, opts, &BTreeMap::new())
}

/// [`post_process`] with a second structural prior (verse counts of another versification, counts only):
/// a chapter may end at either count without penalty. Swete's chapter division follows neither exactly.
pub fn post_process_with(
    pages: &[OcrPage],
    opts: &PostOptions,
    alt_counts: &BTreeMap<u32, u32>,
) -> PostOutput {
    let layouts: Vec<PageLayout> = pages.iter().map(|p| layout_page(p, &opts.layout)).collect();
    let mut lines: Vec<TextLine> = Vec::new();
    let mut apparatus = Vec::new();
    let mut dropped = 0;
    for (pi, l) in layouts.iter().enumerate() {
        apparatus.extend(l.apparatus.iter().cloned());
        dropped += l.dropped_noise_lines;
        let mut headings: Vec<i32> = l.heading_lines.iter().map(|(y, _)| *y).collect();
        headings.sort_unstable();
        for bl in &l.body {
            let heading_before = headings.iter().any(|y| *y < bl.cy) && {
                let used = lines.iter().rev().take_while(|t| t.page == pi).count();
                // A heading belongs to the first body line below it.
                let prev_cy = if used == 0 {
                    i32::MIN
                } else {
                    l.body[used - 1].cy
                };
                headings.iter().any(|y| *y > prev_cy && *y < bl.cy)
            };
            lines.push(TextLine {
                page: pi,
                toks: tokenize_line(pi, bl),
                margins: bl.margins.clone(),
                heading_before,
            });
        }
    }
    // Hyphenation joins across lines (and pages).
    for i in 0..lines.len().saturating_sub(1) {
        let ends_hyphen = lines[i]
            .toks
            .last()
            .is_some_and(|t| t.text.ends_with(['-', '‐', '¬']) && t.text.chars().count() > 1);
        if !ends_hyphen {
            continue;
        }
        let next_ok = lines[i + 1].toks.first().is_some_and(|t| {
            t.digit_prefix.is_none() && t.text.chars().next().is_some_and(is_greek_letter)
        });
        if next_ok {
            let next = lines[i + 1].toks.remove(0);
            if let Some(last) = lines[i].toks.last_mut() {
                let stem = last.text.trim_end_matches(['-', '‐', '¬']).to_string();
                last.text = format!("{stem}{}", next.text);
                last.conf = last.conf.min(next.conf);
            }
        }
    }

    let labels: Vec<String> = layouts.iter().map(|l| l.label.clone()).collect();
    let mut b = Builder {
        opts,
        labels,
        verses: Vec::new(),
        cur: None,
        words: Vec::new(),
        lowconf: Vec::new(),
        flags: Vec::new(),
    };
    let head0 = layouts.first().and_then(|l| l.head.clone());
    let (mut chapter, mut verse) = match (opts.start, &head0) {
        (Some((c, v)), _) => (c, v.saturating_sub(1)),
        (None, Some(h)) if h.left => (h.chapter.unwrap_or(1), h.verse.saturating_sub(1)),
        _ => (1, 0),
    };
    let mut leading: Vec<String> = Vec::new();
    let mut leading_cur = String::new();
    let mut prev_end: Option<String> = None;
    let mut first_open = true;
    let mut chapter_without_roman = false;
    let mut seen_per_page: BTreeMap<usize, Vec<(u32, u32)>> = BTreeMap::new();
    let mut anchored_page: Option<usize> = None;
    let mut anchors: Vec<String> = Vec::new();

    // Whole-book alignment (when a structural prior exists): plan the verse starts of every line.
    let plan: Option<Alignment> = (!opts.verse_counts.is_empty()).then(|| {
        let obs: Vec<LineObs> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| LineObs {
                page: l.page,
                after_stop: i == 0
                    || lines[i - 1]
                        .toks
                        .last()
                        .is_none_or(|t| ends_sentence(&t.text)),
                nums: l.margins.verse_numbers.clone(),
                weak: l.margins.weak.clone(),
                roman: l.margins.chapter_roman,
                roman_alt: l.margins.roman_alt,
                heading_before: l.heading_before,
                ncand: l
                    .toks
                    .iter()
                    .filter(|t| t.digit_prefix.is_some() || t.junk_prefix || t.fused)
                    .count(),
            })
            .collect();
        let anchors: Vec<Option<PageAnchor>> = layouts
            .iter()
            .map(|l| {
                l.head
                    .as_ref()
                    .filter(|h| h.verse >= 1)
                    .map(|h| PageAnchor {
                        chapter: h.chapter,
                        verse: h.verse,
                        first: h.left,
                    })
            })
            .collect();
        let al = align(
            &obs,
            &anchors,
            &opts.verse_counts,
            alt_counts,
            (chapter, verse),
            &Costs::default(),
        );
        if std::env::var_os("SWETE_DEBUG_ALIGN").is_some() {
            let tag = |p: usize| {
                layouts[p]
                    .label
                    .rsplit('_')
                    .next()
                    .unwrap_or("")
                    .to_string()
            };
            for (i, (o, st)) in obs.iter().zip(&al.starts).enumerate() {
                let text: Vec<&str> = lines[i]
                    .toks
                    .iter()
                    .take(4)
                    .map(|t| t.text.as_str())
                    .collect();
                eprintln!(
                    "L{i} {} nums={:?} weak={:?} rom={:?}/{:?} hd={} cand={} -> {:?} | {}",
                    tag(o.page),
                    o.nums,
                    o.weak,
                    o.roman,
                    o.roman_alt,
                    o.heading_before,
                    o.ncand,
                    st,
                    text.join(" ")
                );
            }
            for (p, a) in anchors.iter().enumerate() {
                eprintln!("HEAD {} {:?}", tag(p), a);
            }
        }
        al
    });

    for (li, line) in lines.iter().enumerate() {
        let mut first_at_line_start = false;
        // Running-head anchor: a verso head names the first verse that starts on the page. When our count lags
        // behind it (numerals lost on the previous page), jump forward so the numerals here are accepted.
        if plan.is_none() && anchored_page != Some(line.page) {
            anchored_page = Some(line.page);
            if let Some(h) = layouts[line.page]
                .head
                .as_ref()
                .filter(|h| h.left && h.verse >= 1)
            {
                let len = opts.verse_counts.get(&chapter).copied().unwrap_or(u32::MAX);
                let same_chapter = h.chapter.is_none_or(|c| c == chapter);
                if same_chapter && h.verse > verse + 1 && h.verse <= verse + 8 && h.verse <= len {
                    verse = h.verse - 1;
                    anchors.push(format!(
                        "{}: anchored to head {chapter}:{}",
                        layouts[line.page].label, h.verse
                    ));
                } else if h.chapter == Some(chapter + 1)
                    && h.verse <= 3
                    && opts
                        .verse_counts
                        .get(&chapter)
                        .is_some_and(|n| verse + 2 >= *n)
                {
                    chapter += 1;
                    verse = h.verse - 1;
                    b.close();
                    anchors.push(format!(
                        "{}: anchored to head {chapter}:{}",
                        layouts[line.page].label, h.verse
                    ));
                }
            }
        }
        let mut starts: Vec<(usize, u32, u32, Option<&'static str>)> = Vec::new();
        if let Some(plan) = &plan {
            // Planned by the alignment: heading starts and roman chapter starts open at the line start,
            // the other starts are placed on tokens (numeral match, inline marker, sentence end).
            let before_chapter = chapter;
            let mut rest: Vec<(u32, u32)> = Vec::new();
            for &(c, v) in &plan.starts[li] {
                if v == 0 {
                    chapter = c;
                    verse = 0;
                    b.close();
                    b.open(c, 0, Some("chapter-from-heading"));
                    first_open = false;
                    seen_per_page.entry(line.page).or_default().push((c, 0));
                } else {
                    rest.push((c, v));
                }
            }
            if let Some(&(c, 1)) = rest.first() {
                if c != before_chapter && line.margins.chapter_roman == Some(c) {
                    chapter = c;
                    verse = 1;
                    b.open(c, 1, None);
                    first_open = false;
                    seen_per_page.entry(line.page).or_default().push((c, 1));
                    rest.remove(0);
                    first_at_line_start = true;
                }
            }
            let cands: Vec<usize> = line
                .toks
                .iter()
                .enumerate()
                .filter(|(i, t)| {
                    (t.digit_prefix.is_some() || t.junk_prefix || t.fused)
                        && !(*i == 0 && first_at_line_start)
                })
                .map(|(i, _)| i)
                .collect();
            let lead = rest.len().saturating_sub(cands.len());
            let mut used = 0usize;
            let mut last_idx: Option<usize> = if first_at_line_start { Some(0) } else { None };
            let mut cur_chapter = chapter;
            for (k, (c, n)) in rest.iter().copied().enumerate() {
                let (idx, mut flag) = if k < lead {
                    boundary(line, n, last_idx.map_or(0, |i| i + 1), prev_end.as_deref())
                } else {
                    let i = cands[used];
                    used += 1;
                    (i, None)
                };
                let has_numeral =
                    line.margins.verse_numbers.contains(&n) || line.margins.roman_alt == Some(n);
                if flag.is_none() && !has_numeral && k < lead {
                    flag = Some("verse-inferred");
                }
                if c != cur_chapter {
                    flag = flag.or(Some("chapter-inferred"));
                    cur_chapter = c;
                }
                starts.push((idx.max(last_idx.map_or(0, |i| i + 1)), c, n, flag));
                last_idx = Some(idx.max(last_idx.map_or(0, |i| i + 1)));
            }
        } else {
            // Chapter changes.
            let mut forced_start_at_line = None;
            if line.heading_before {
                chapter += 1;
                verse = 0;
                b.open(chapter, 0, Some("chapter-from-heading"));
                first_open = false;
                seen_per_page
                    .entry(line.page)
                    .or_default()
                    .push((chapter, 0));
            } else if let Some(r) = line.margins.chapter_roman {
                // With a structural prior a roman numeral only opens a chapter near the end of the current one;
                // earlier it is a verse numeral printed in capitals (`II` = 11).
                let plausible = opts
                    .verse_counts
                    .get(&chapter)
                    .is_none_or(|n| verse + 2 >= *n);
                if r == chapter + 1 && plausible {
                    chapter = r;
                    verse = 1;
                    b.open(chapter, 1, None);
                    first_open = false;
                    forced_start_at_line = Some(1);
                    seen_per_page
                        .entry(line.page)
                        .or_default()
                        .push((chapter, 1));
                }
            }
            // A margin numeral 1 deep inside a chapter can only be a chapter start whose roman numeral the
            // OCR missed. With a structural prior the chapter must also have reached its expected length
            // (spurious `1` readings from strips are common); without one, any numeral 1 after verse 3 counts.
            let chapter_len = opts.verse_counts.get(&chapter).copied();
            let at_chapter_end = chapter_len.is_some_and(|n| verse + 1 >= n);
            let one_means_chapter = match chapter_len {
                Some(_) => at_chapter_end,
                None => verse >= 3,
            };
            let numeral_one = line.margins.verse_numbers.contains(&1)
                || (chapter_len.is_some() && line.margins.roman_alt == Some(1));
            // Verse 1 of the next chapter lost: the next numerals are 2 or 3 right after the chapter end.
            let lost_one = at_chapter_end
                && verse >= chapter_len.unwrap_or(u32::MAX)
                && line
                    .margins
                    .verse_numbers
                    .iter()
                    .any(|n| (2..=3).contains(n))
                && !line.margins.verse_numbers.iter().any(|n| *n > verse);
            if forced_start_at_line.is_none() && one_means_chapter && (numeral_one || lost_one) {
                chapter += 1;
                verse = if lost_one && !numeral_one { 1 } else { 0 };
                b.close();
                chapter_without_roman = true;
            }
            // Verse boundaries on this line, in order.
            let mut starts_old: Vec<(usize, u32, Option<&'static str>)> = Vec::new();
            let mut tmp_verse = verse;
            // Inline marker candidates: superscript numerals read as digits, junk or a letter fused to the word.
            let cands: Vec<usize> = line
                .toks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.digit_prefix.is_some() || t.junk_prefix || t.fused)
                .map(|(i, _)| i)
                .collect();
            let mut numerals: Vec<u32> = line
                .margins
                .verse_numbers
                .iter()
                .copied()
                .filter(|n| *n > 0 && forced_start_at_line != Some(*n))
                .collect();
            if numerals.is_empty() {
                // Unreadable numerals only count when the line has no readable one.
                numerals.extend(
                    line.margins
                        .verse_numbers
                        .iter()
                        .filter(|n| **n == 0)
                        .take(1),
                );
            }
            // A roman token that is not the next chapter is a verse numeral printed in capitals (II = 11).
            if let (Some(_), Some(alt)) = (line.margins.chapter_roman, line.margins.roman_alt) {
                if forced_start_at_line.is_none() || alt != 1 {
                    numerals.push(alt);
                    numerals.sort_unstable();
                }
            }
            let cap = opts.verse_counts.get(&chapter).copied().unwrap_or(u32::MAX);
            // Numerals the sequence can accept (forward, small step, within the chapter's expected length).
            let mut accepted: Vec<u32> = Vec::new();
            let try_accept = |n: u32, tmp: u32| n > tmp && n <= tmp + 3 && n <= cap.max(tmp + 1);
            for &n in &numerals {
                let n = if n == 0 { tmp_verse + 1 } else { n };
                if try_accept(n, tmp_verse) {
                    accepted.push(n);
                    tmp_verse = n;
                }
            }
            if accepted.is_empty() {
                // A leading digit lost to a bracket or a speck (15 read as 5): repair against the sequence.
                for &n in numerals.iter().filter(|n| **n > 0) {
                    let suffix = n.to_string();
                    if let Some(m) = (tmp_verse + 1..=tmp_verse + 3)
                        .find(|m| m.to_string().ends_with(&suffix) && try_accept(*m, tmp_verse))
                    {
                        accepted.push(m);
                        break;
                    }
                }
            }
            tmp_verse = verse;
            // Surplus numerals (more numerals than inline markers) begin at the line start.
            let lead = accepted.len().saturating_sub(cands.len());
            let mut used = 0usize;
            let mut last_idx: Option<usize> = None;
            for (k, n) in accepted.iter().copied().enumerate() {
                let (idx, mut flag) = if k < lead {
                    boundary(line, n, last_idx.map_or(0, |i| i + 1), prev_end.as_deref())
                } else {
                    let i = cands[used];
                    used += 1;
                    (i, None)
                };
                if n != tmp_verse + 1 {
                    flag = flag.or(Some("verse-gap"));
                }
                starts_old.push((idx, n, flag));
                last_idx = Some(idx);
                tmp_verse = n;
            }
            // Remaining inline markers without a margin numeral: accept the likely ones as the next verse.
            for &i in &cands[used..] {
                let t = &line.toks[i];
                let after_stop = if i == 0 {
                    prev_end.as_deref().is_none_or(ends_sentence)
                } else {
                    ends_sentence(&line.toks[i - 1].text)
                };
                let strong = t.fused
                    || t.digit_prefix == Some(tmp_verse + 1)
                    || (t.junk_prefix && after_stop);
                if strong
                    && last_idx.is_none_or(|l| i > l)
                    && !(i == 0 && forced_start_at_line.is_some())
                {
                    tmp_verse += 1;
                    starts_old.push((i, tmp_verse, Some("verse-inferred")));
                    last_idx = Some(i);
                }
            }
            starts = starts_old
                .into_iter()
                .map(|(i, n, f)| (i, chapter, n, f))
                .collect();
        }
        starts.sort_by_key(|s| s.0);
        for (i, tok) in line.toks.iter().enumerate() {
            while let Some((idx, ch, n, flag)) = starts.first().copied() {
                if idx != i {
                    break;
                }
                starts.remove(0);
                verse = n;
                chapter = ch;
                let flag = if n == 1 && chapter_without_roman {
                    chapter_without_roman = false;
                    Some("chapter-inferred")
                } else {
                    flag
                };
                b.open(chapter, n, flag);
                if first_open {
                    first_open = false;
                    if let Some(open_row) = b.verses.last_mut() {
                        open_row.flags.push("run-start".into());
                    }
                }
                seen_per_page
                    .entry(line.page)
                    .or_default()
                    .push((chapter, n));
            }
            prev_end = Some(tok.text.clone());
            if b.cur.is_some() {
                b.push(tok.clone());
            } else {
                if !leading_cur.is_empty() {
                    leading_cur.push(' ');
                }
                leading_cur.push_str(&tok.text);
            }
        }
        for (_, ch, n, flag) in starts {
            verse = n;
            chapter = ch;
            b.open(chapter, n, flag.or(Some("boundary-forced")));
            seen_per_page
                .entry(line.page)
                .or_default()
                .push((chapter, n));
        }
    }
    b.close();
    if !leading_cur.is_empty() {
        leading.push(leading_cur);
    }

    // Verse 0 (psalm titles) are kept only when non-empty; empty rows are dropped.
    let mut verses: Vec<VerseRow> = b
        .verses
        .into_iter()
        .filter(|v| !(v.verse == 0 && v.text.is_empty()))
        .collect();
    // Mark run edges as partial.
    if let Some(v) = verses.last_mut() {
        v.partial = true;
    }
    if let Some(v) = verses.first_mut() {
        if opts.start.is_none() || v.flags.iter().any(|f| f == "run-start") && opts.start.is_none()
        {
            v.partial = true;
        }
    }
    // Running-head cross-checks.
    let mut head_mismatches = Vec::new();
    for (pi, l) in layouts.iter().enumerate() {
        let (Some(h), Some(seen)) = (&l.head, seen_per_page.get(&pi)) else {
            continue;
        };
        let got = if h.left {
            seen.iter().min()
        } else {
            seen.iter().max()
        };
        let ok = got.is_some_and(|g| g.1 == h.verse && h.chapter.is_none_or(|c| c == g.0));
        if !ok {
            head_mismatches.push(format!(
                "{}: running head {}:{} ({}), segmentation {}",
                l.label,
                h.chapter.map_or("?".to_string(), |c| c.to_string()),
                h.verse,
                if h.left { "first" } else { "last" },
                got.map_or("none".to_string(), |g| format!("{}:{}", g.0, g.1))
            ));
        }
    }
    head_mismatches.extend(anchors);
    PostOutput {
        verses,
        apparatus,
        lowconf: b.lowconf,
        leading_fragments: leading,
        head_mismatches,
        dropped_noise_lines: dropped,
    }
}

// ---------------------------------------------------------------- outputs

/// Provenance for the witness row.
pub fn witness_attribution(scan_id: &str) -> String {
    format!("Transcribed by Metanoia from Swete (PD scans: archive.org/{scan_id})")
}

/// Write `verses.jsonl`, `apparatus.jsonl`, `lowconf.tsv` into `dir`.
pub fn write_outputs(out: &PostOutput, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    let w = |name: &str, body: String| -> Result<()> {
        std::fs::write(dir.join(name), body).map_err(io_err(&dir.join(name)))
    };
    let mut verses = String::new();
    for v in &out.verses {
        verses.push_str(&serde_json::to_string(v)?);
        verses.push('\n');
    }
    w("verses.jsonl", verses)?;
    let mut app = String::new();
    for a in &out.apparatus {
        app.push_str(&serde_json::to_string(a)?);
        app.push('\n');
    }
    w("apparatus.jsonl", app)?;
    let mut low = String::from("chapter\tverse\tpage\tconf\ttext\treasons\n");
    for l in &out.lowconf {
        let _ = writeln!(
            low,
            "{}\t{}\t{}\t{:.0}\t{}\t{}",
            l.chapter,
            l.verse,
            l.page,
            l.conf,
            l.text,
            l.reasons.join(",")
        );
    }
    w("lowconf.tsv", low)?;
    let mut low_json = String::new();
    for l in &out.lowconf {
        low_json.push_str(&serde_json::to_string(l)?);
        low_json.push('\n');
    }
    w("lowconf.jsonl", low_json)
}

/// Write a corpus-v2-shaped SQLite file: witness `grc-swete` with `ships = 0` plus a `swete_proof`
/// side table holding per-verse status. The four v2 tables are created with the v2 column names
/// (see `corpus::DDL_V2`); this module does not depend on the corpus module so it can be used
/// while that module changes.
pub fn write_corpus_db(out: &PostOutput, opts: &PostOptions, path: &Path) -> Result<()> {
    write_corpus_db_multi(
        &[DbEntry {
            work: opts.work.clone(),
            title: opts.work.clone(),
            grp: "prototype".into(),
            sub: String::new(),
            output: out,
        }],
        std::slice::from_ref(&opts.scan_id),
        path,
    )
}

/// One work (or one sub-witness of a work) to write into the corpus database.
#[derive(Debug, Clone)]
pub struct DbEntry<'a> {
    /// Canonical work id (`Genesis`, `1Kings`, ...).
    pub work: String,
    pub title: String,
    /// `works.grp` for works missing from the canon table.
    pub grp: String,
    /// `units.sub`: empty for the base text, a tag (`B`, `Th`, ...) for a second printed text.
    pub sub: String,
    pub output: &'a PostOutput,
}

/// Provenance for a witness built from several scans.
pub fn witness_attribution_multi(scan_ids: &[String]) -> String {
    let ids: Vec<String> = scan_ids
        .iter()
        .map(|s| format!("archive.org/{s}"))
        .collect();
    format!(
        "Transcribed by Metanoia from Swete (PD scans: {})",
        ids.join(", ")
    )
}

/// Write a corpus-v2-shaped database for any number of works: witness `grc-swete` (`ships = 0`,
/// `CC0-1.0`), `works`, `units`, `texts`, the proofreading status table and an empty `proof_log`.
pub fn write_corpus_db_multi(
    entries: &[DbEntry<'_>],
    scan_ids: &[String],
    path: &Path,
) -> Result<()> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS works (id TEXT PRIMARY KEY, title TEXT NOT NULL, grp TEXT NOT NULL, canons TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS witnesses (id TEXT PRIMARY KEY, name TEXT NOT NULL, language TEXT NOT NULL, script TEXT NOT NULL,
           edition TEXT NOT NULL, source_url TEXT NOT NULL, license TEXT NOT NULL, attribution TEXT NOT NULL, ships INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS units (id INTEGER PRIMARY KEY, work TEXT NOT NULL REFERENCES works(id), chapter INTEGER NOT NULL,
           verse INTEGER NOT NULL, sub TEXT NOT NULL DEFAULT '', UNIQUE (work, chapter, verse, sub));
         CREATE TABLE IF NOT EXISTS texts (witness_id TEXT NOT NULL REFERENCES witnesses(id), unit_id INTEGER NOT NULL REFERENCES units(id),
           native_ref TEXT NOT NULL, text TEXT NOT NULL, rtl INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (witness_id, unit_id));
         CREATE TABLE IF NOT EXISTS swete_proof (witness_id TEXT NOT NULL, unit_id INTEGER NOT NULL, status TEXT NOT NULL
           CHECK (status IN ('ocr','auto-checked','proofread','verified')), mean_conf REAL NOT NULL, pages TEXT NOT NULL,
           flags TEXT NOT NULL, partial INTEGER NOT NULL, PRIMARY KEY (witness_id, unit_id));
         CREATE TABLE IF NOT EXISTS proof_log (id INTEGER PRIMARY KEY, witness_id TEXT NOT NULL, unit_id INTEGER NOT NULL,
           ts TEXT NOT NULL, reviewer TEXT NOT NULL, action TEXT NOT NULL, word_index INTEGER, from_text TEXT NOT NULL,
           to_text TEXT NOT NULL, status_before TEXT NOT NULL, status_after TEXT NOT NULL, note TEXT NOT NULL DEFAULT '');",
    )?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO witnesses VALUES (?1, ?2, 'grc', 'Grek', ?3, ?4, 'CC0-1.0', ?5, 0)",
        params![
            WITNESS_ID,
            "Swete LXX (Metanoia transcription, draft)",
            "H. B. Swete, The Old Testament in Greek according to the Septuagint (Cambridge, 1887-1930); DRAFT, not proofread",
            scan_ids
                .first()
                .map_or_else(String::new, |s| format!("https://archive.org/details/{s}")),
            witness_attribution_multi(scan_ids),
        ],
    )?;
    for e in entries {
        tx.execute(
            "INSERT OR IGNORE INTO works (id, title, grp, canons) VALUES (?1, ?2, ?3, '')",
            params![e.work, e.title, e.grp],
        )?;
        for v in &e.output.verses {
            tx.execute(
                "INSERT OR IGNORE INTO units (work, chapter, verse, sub) VALUES (?1, ?2, ?3, ?4)",
                params![e.work, v.chapter, v.verse, e.sub],
            )?;
            let unit: i64 = tx.query_row(
                "SELECT id FROM units WHERE work = ?1 AND chapter = ?2 AND verse = ?3 AND sub = ?4",
                params![e.work, v.chapter, v.verse, e.sub],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO texts (witness_id, unit_id, native_ref, text, rtl) VALUES (?1, ?2, ?3, ?4, 0)",
                params![WITNESS_ID, unit, v.native_ref, v.text],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO swete_proof VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    WITNESS_ID,
                    unit,
                    v.status,
                    f64::from(v.mean_conf),
                    v.pages.join(","),
                    v.flags.join(","),
                    i64::from(v.partial)
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Levenshtein distance over chars.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Character error rate of `ours` against `reference` (edit distance / reference length).
pub fn cer(ours: &str, reference: &str) -> f64 {
    let n = reference.chars().count().max(1);
    edit_distance(ours, reference) as f64 / n as f64
}

/// Letters only, lower-cased, accents/breathings/punctuation removed, one sigma.
pub fn fold_letters(s: &str) -> String {
    nfd(s)
        .chars()
        .filter(|c| !is_combining(*c) && c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

/// `\c` / `\v` structure of a USFM text: chapter -> verses that carry text. For QA only.
pub fn usfm_verse_sets(usfm: &str) -> BTreeMap<u32, BTreeMap<u32, String>> {
    let mut out: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
    let mut chapter = 0u32;
    let mut verse: Option<u32> = None;
    for line in usfm.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("\\c ") {
            chapter = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            verse = None;
        } else if let Some(rest) = line.strip_prefix("\\v ") {
            let mut it = rest.splitn(2, ' ');
            let num: String = it
                .next()
                .unwrap_or("")
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            verse = num.parse().ok();
            if let Some(v) = verse {
                out.entry(chapter)
                    .or_default()
                    .entry(v)
                    .or_default()
                    .push_str(it.next().unwrap_or(""));
            }
        } else if let (Some(v), true) = (verse, line.starts_with('\\') && line.len() > 2) {
            // continuation paragraph markers such as `\q1 text`
            let text = line.split_once(' ').map_or("", |(_, t)| t);
            if !text.is_empty() && !line.starts_with("\\c") {
                let e = out.entry(chapter).or_default().entry(v).or_default();
                e.push(' ');
                e.push_str(text);
            }
        }
    }
    out
}

/// Chapter-level QA numbers against a private reference.
#[derive(Debug, Clone, Serialize)]
pub struct QaReport {
    pub chapters: Vec<u32>,
    pub ref_chars: usize,
    pub cer_strict: f64,
    pub cer_folded: f64,
    /// Mean over our verses of the folded CER against the best-matching reference verse of the same
    /// chapter: measures OCR quality independently of verse-boundary mistakes.
    pub cer_best_match_folded: f64,
    /// Same, strict (accents, breathings, punctuation included).
    pub cer_best_match_strict: f64,
    /// Fraction of our verses whose best-matching reference verse carries the same verse number.
    pub verse_identity_agreement: f64,
    pub verse_count_ours: BTreeMap<u32, usize>,
    pub verse_count_brenton: BTreeMap<u32, usize>,
    pub verse_count_mismatches: Vec<String>,
}

/// Compare our verses for `chapters` with a reference USFM (CER) and a Brenton USFM (verse structure).
pub fn qa_report(
    out: &PostOutput,
    chapters: &[u32],
    reference_usfm: Option<&str>,
    brenton_usfm: Option<&str>,
) -> QaReport {
    let ours_ch = |c: u32| -> Vec<&VerseRow> {
        out.verses
            .iter()
            .filter(|v| v.chapter == c && v.verse > 0 && !v.partial)
            .collect()
    };
    let mut ours_text = String::new();
    let mut ref_text = String::new();
    let refs = reference_usfm.map(usfm_verse_sets);
    for c in chapters {
        for v in ours_ch(*c) {
            ours_text.push_str(&v.text);
            ours_text.push(' ');
            if let Some(r) = refs
                .as_ref()
                .and_then(|r| r.get(c))
                .and_then(|m| m.get(&v.verse))
            {
                ref_text.push_str(r);
                ref_text.push(' ');
            }
        }
    }
    let norm = |s: &str| nfc(s.trim());
    let (ours_n, ref_n) = (norm(&ours_text), norm(&ref_text));
    let mut verse_count_ours = BTreeMap::new();
    let mut verse_count_brenton = BTreeMap::new();
    let mut mismatches = Vec::new();
    let bren = brenton_usfm.map(usfm_verse_sets);
    for c in chapters {
        let ours: BTreeSet<u32> = ours_ch(*c).iter().map(|v| v.verse).collect();
        verse_count_ours.insert(*c, ours.len());
        if let Some(bm) = bren.as_ref().and_then(|b| b.get(c)) {
            let theirs: BTreeSet<u32> = bm.keys().copied().collect();
            verse_count_brenton.insert(*c, theirs.len());
            if ours != theirs {
                let missing: Vec<_> = theirs.difference(&ours).collect();
                let extra: Vec<_> = ours.difference(&theirs).collect();
                mismatches.push(format!(
                    "chapter {c}: ours {} vs Brenton {} verses; missing {missing:?}, extra {extra:?}",
                    ours.len(),
                    theirs.len()
                ));
            }
        }
    }
    let (mut sum_f, mut sum_s, mut n, mut same) = (0.0, 0.0, 0usize, 0usize);
    if let Some(r) = &refs {
        for c in chapters {
            let Some(rm) = r.get(c) else { continue };
            for v in ours_ch(*c) {
                let (of, os) = (fold_letters(&v.text), nfc(&v.text));
                let mut best: Option<(f64, f64, u32)> = None;
                for (rv, rt) in rm {
                    let cf = cer(&of, &fold_letters(rt));
                    if best.is_none_or(|b| cf < b.0) {
                        best = Some((cf, cer(&os, &nfc(rt.trim())), *rv));
                    }
                }
                if let Some((cf, cs, rv)) = best {
                    sum_f += cf;
                    sum_s += cs;
                    n += 1;
                    same += usize::from(rv == v.verse);
                }
            }
        }
    }
    let nn = n.max(1) as f64;
    QaReport {
        cer_best_match_folded: sum_f / nn,
        cer_best_match_strict: sum_s / nn,
        verse_identity_agreement: same as f64 / nn,
        chapters: chapters.to_vec(),
        ref_chars: ref_n.chars().count(),
        cer_strict: cer(&ours_n, &ref_n),
        cer_folded: cer(&fold_letters(&ours_n), &fold_letters(&ref_n)),
        verse_count_ours,
        verse_count_brenton,
        verse_count_mismatches: mismatches,
    }
}

/// Raw OCR text of the body zone of each page (before post-processing), for the CER "before" column:
/// words of the body lines in reading order, margin material included, nothing cleaned.
pub fn raw_body_text(pages: &[OcrPage], opts: &LayoutOptions) -> String {
    let mut s = String::new();
    for p in pages {
        let l = layout_page(p, opts);
        for bl in &l.body {
            for w in &bl.words {
                s.push_str(&w.text);
                s.push(' ');
            }
        }
    }
    s
}

/// Raw whole-page words (header, noise, apparatus, footer included): the naive baseline.
pub fn raw_page_text(pages: &[OcrPage]) -> String {
    let mut s = String::new();
    for p in pages {
        for g in group_lines(p) {
            s.push_str(&g.text());
            s.push(' ');
        }
    }
    s
}

/// Folded CER of the raw OCR text (body zone, and whole page) against the reference for the same chapters.
/// Returns `(raw_body, raw_page)`. QA only.
pub fn qa_raw_cer(
    out: &PostOutput,
    chapters: &[u32],
    reference_usfm: &str,
    raw_body: &str,
    raw_page: &str,
) -> (f64, f64) {
    let refs = usfm_verse_sets(reference_usfm);
    let mut ref_text = String::new();
    for v in out
        .verses
        .iter()
        .filter(|v| chapters.contains(&v.chapter) && v.verse > 0 && !v.partial)
    {
        if let Some(r) = refs.get(&v.chapter).and_then(|m| m.get(&v.verse)) {
            ref_text.push_str(r);
            ref_text.push(' ');
        }
    }
    let r = fold_letters(&ref_text);
    (
        cer(&fold_letters(raw_body), &r),
        cer(&fold_letters(raw_page), &r),
    )
}

/// Vertical centres of the body text lines of a page (header, footer and apparatus excluded), for the
/// margin-strip pass.
pub fn body_line_centres(page: &OcrPage) -> Vec<i32> {
    layout_page(page, &LayoutOptions::default())
        .body
        .iter()
        .map(|b| b.cy)
        .collect()
}

/// Verses per chapter of a USFM file: structure only, the text is discarded.
pub fn verse_counts_from_usfm(usfm: &str) -> BTreeMap<u32, u32> {
    usfm_verse_sets(usfm)
        .into_iter()
        .map(|(c, v)| (c, v.keys().filter(|n| **n > 0).count() as u32))
        .collect()
}
