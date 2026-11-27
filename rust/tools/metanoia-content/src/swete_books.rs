//! Book mapping for the Swete run: running heads (Greek book name, optional letter for numbered books)
//! to our canon work ids, and the assignment of scan leaves to books (`docs/SWETE_OCR.md`).
//!
//! Swete's running head carries the Greek name of the book in capitals (`ΓΕΝΕΣΙΣ`, `ΒΑΣΙΛΕΙΩΝ Γ`) next to the
//! chapter (roman) and verse numbers. OCR garbles them (`ΤΈΝΕΣΙΣ`, `ΛΔΛΕΥΕΙΤΙΚΟΝ`), so the name is matched
//! fuzzily against the table below. Book boundaries are the leaves where the matched book changes; the leaf
//! just before a new book's first head (its title page, no running head) is claimed when its top text matches.

use crate::swete::{edit_distance, nfd, OcrPage};

/// One printed book (or part of a book) of Swete's edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookDef {
    /// Canon work id (as in `ORTHODOX_ORDER`); works missing there use their own id and `grp`.
    pub canon: &'static str,
    /// Display title.
    pub title: &'static str,
    /// Accent-free capital Greek name as printed in the running head (one or two words, joined).
    pub head: &'static str,
    /// Disambiguating letter printed after the name (`Α`..`Δ`) for numbered books.
    pub letter: Option<char>,
    /// `works.grp` for works not in the canon table.
    pub grp: &'static str,
    /// Swete prints a second text of this book (double text); see `docs/SWETE_OCR.md` section 7.
    pub double_text: Option<&'static str>,
}

const fn b(
    canon: &'static str,
    title: &'static str,
    head: &'static str,
    letter: Option<char>,
    double_text: Option<&'static str>,
) -> BookDef {
    BookDef {
        canon,
        title,
        head,
        letter,
        grp: "anagignoskomena",
        double_text,
    }
}

/// All books Swete prints, in his volume order.
pub const BOOKS: &[BookDef] = &[
    b("Genesis", "Genesis", "ΓΕΝΕΣΙΣ", None, None),
    b("Exodus", "Exodus", "ΕΞΟΔΟΣ", None, None),
    b("Leviticus", "Leviticus", "ΛΕΥΕΙΤΙΚΟΝ", None, None),
    b("Numbers", "Numbers", "ΑΡΙΘΜΟΙ", None, None),
    b("Deuteronomy", "Deuteronomy", "ΔΕΥΤΕΡΟΝΟΜΙΟΝ", None, None),
    b(
        "Joshua",
        "Joshua",
        "ΙΗΣΟΥΣ",
        None,
        Some("A text below the B text"),
    ),
    b("Judges", "Judges", "ΚΡΙΤΑΙ", None, Some("A and B texts")),
    b("Ruth", "Ruth", "ΡΟΥΘ", None, None),
    b(
        "1Samuel",
        "1 Samuel (1 Kingdoms)",
        "ΒΑΣΙΛΕΙΩΝ",
        Some('Α'),
        None,
    ),
    b(
        "2Samuel",
        "2 Samuel (2 Kingdoms)",
        "ΒΑΣΙΛΕΙΩΝ",
        Some('Β'),
        None,
    ),
    b(
        "1Kings",
        "1 Kings (3 Kingdoms)",
        "ΒΑΣΙΛΕΙΩΝ",
        Some('Γ'),
        None,
    ),
    b(
        "2Kings",
        "2 Kings (4 Kingdoms)",
        "ΒΑΣΙΛΕΙΩΝ",
        Some('Δ'),
        None,
    ),
    b(
        "1Chronicles",
        "1 Chronicles",
        "ΠΑΡΑΛΕΙΠΟΜΕΝΩΝ",
        Some('Α'),
        None,
    ),
    b(
        "2Chronicles",
        "2 Chronicles",
        "ΠΑΡΑΛΕΙΠΟΜΕΝΩΝ",
        Some('Β'),
        None,
    ),
    b("1Esdras", "1 Esdras", "ΕΣΔΡΑΣ", Some('Α'), None),
    // Swete's Esdras B is Ezra and Nehemiah in one book (chapters 1-10, 11-23); split in assembly.
    b(
        "Ezra",
        "Ezra-Nehemiah (2 Esdras)",
        "ΕΣΔΡΑΣ",
        Some('Β'),
        None,
    ),
    b("Esther", "Esther", "ΕΣΘΗΡ", None, None),
    b(
        "Judith",
        "Judith",
        "ΙΟΥΔΙΘ",
        None,
        Some("B text and A text"),
    ),
    b("Tobit", "Tobit", "ΤΩΒΙΤ", None, Some("B/A text and S text")),
    b("Psalms", "Psalms", "ΨΑΛΜΟΙ", None, None),
    b("Odes", "Odes", "ΩΔΑΙ", None, None),
    b("Job", "Job", "ΙΩΒ", None, None),
    b("Proverbs", "Proverbs", "ΠΑΡΟΙΜΙΑΙ", None, None),
    b("Ecclesiastes", "Ecclesiastes", "ΕΚΚΛΗΣΙΑΣΤΗΣ", None, None),
    b("SongofSolomon", "Song of Solomon", "ΑΣΜΑ", None, None),
    b("Wisdom", "Wisdom of Solomon", "ΣΟΦΙΑΣΑΛΩΜΩΝΤΟΣ", None, None),
    b("Sirach", "Sirach", "ΣΟΦΙΑΣΕΙΡΑΧ", None, None),
    b(
        "PsalmsofSolomon",
        "Psalms of Solomon",
        "ΨΑΛΜΟΙΣΟΛΟΜΩΝΤΟΣ",
        None,
        None,
    ),
    b("Hosea", "Hosea", "ΩΣΗΕ", None, None),
    b("Amos", "Amos", "ΑΜΩΣ", None, None),
    b("Micah", "Micah", "ΜΙΧΑΙΑΣ", None, None),
    b("Joel", "Joel", "ΙΩΗΛ", None, None),
    b("Obadiah", "Obadiah", "ΑΒΔΙΟΥ", None, None),
    b("Jonah", "Jonah", "ΙΩΝΑΣ", None, None),
    b("Nahum", "Nahum", "ΝΑΟΥΜ", None, None),
    b("Habakkuk", "Habakkuk", "ΑΜΒΑΚΟΥΜ", None, None),
    b("Zephaniah", "Zephaniah", "ΣΟΦΟΝΙΑΣ", None, None),
    b("Haggai", "Haggai", "ΑΓΓΑΙΟΣ", None, None),
    b("Zechariah", "Zechariah", "ΖΑΧΑΡΙΑΣ", None, None),
    b("Malachi", "Malachi", "ΜΑΛΑΧΙΑΣ", None, None),
    b("Isaiah", "Isaiah", "ΗΣΑΙΑΣ", None, None),
    b("Jeremiah", "Jeremiah", "ΙΕΡΕΜΙΑΣ", None, None),
    b("Baruch", "Baruch", "ΒΑΡΟΥΧ", None, None),
    b("Lamentations", "Lamentations", "ΘΡΗΝΟΙ", None, None),
    b(
        "LetterofJeremiah",
        "Letter of Jeremiah",
        "ΕΠΙΣΤΟΛΗΙΕΡΕΜΙΟΥ",
        None,
        None,
    ),
    b("Ezekiel", "Ezekiel", "ΙΕΖΕΚΙΗΛ", None, None),
    b(
        "Daniel",
        "Daniel",
        "ΔΑΝΙΗΛ",
        None,
        Some("Theodotion text below the Old Greek"),
    ),
    b(
        "Susanna",
        "Susanna",
        "ΣΟΥΣΑΝΝΑ",
        None,
        Some("Theodotion text"),
    ),
    b(
        "Bel",
        "Bel and the Dragon",
        "ΒΗΛ",
        None,
        Some("Theodotion text"),
    ),
    b("1Maccabees", "1 Maccabees", "ΜΑΚΚΑΒΑΙΩΝ", Some('Α'), None),
    b("2Maccabees", "2 Maccabees", "ΜΑΚΚΑΒΑΙΩΝ", Some('Β'), None),
    b("3Maccabees", "3 Maccabees", "ΜΑΚΚΑΒΑΙΩΝ", Some('Γ'), None),
    b("4Maccabees", "4 Maccabees", "ΜΑΚΚΑΒΑΙΩΝ", Some('Δ'), None),
];

/// Canonical order: pseudepigrapha-like works that are not in `ORTHODOX_ORDER` keep Swete's `grp`.
pub fn book_for_canon(canon: &str) -> Option<&'static BookDef> {
    BOOKS.iter().find(|b| b.canon == canon)
}

/// Accent-free capital Greek letters only (ς -> Σ); everything else is dropped.
pub fn norm_head(s: &str) -> String {
    nfd(s)
        .chars()
        .filter(|c| !('\u{0300}'..='\u{036F}').contains(c))
        .flat_map(char::to_uppercase)
        .map(|c| if c == 'Ϲ' || c == 'ς' { 'Σ' } else { c })
        .filter(|c| ('Α'..='Ω').contains(c))
        .collect()
}

/// Running head read from the top of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadRead {
    /// Matched book index into [`BOOKS`] (`None` when no name matched).
    pub book: Option<usize>,
    /// Edit distance of the best match (lower is better).
    pub dist: usize,
    /// The matched name came from a large title line rather than the small running head.
    pub from_title: bool,
}

fn allowed_distance(len: usize) -> usize {
    (len / 4).max(1)
}

/// Best matching name for the concatenation of 1..=2 consecutive Greek words, ignoring a trailing
/// single-letter token (used for `letter`).
fn match_name(words: &[String]) -> Option<(usize, usize, Option<char>)> {
    let mut best: Option<(usize, usize, Option<char>)> = None;
    for start in 0..words.len().min(3) {
        for take in 1..=2usize {
            if start + take > words.len() {
                continue;
            }
            let joined: String = words[start..start + take].concat();
            if joined.chars().count() < 3 {
                continue;
            }
            let letter = words
                .get(start + take)
                .and_then(|w| (w.chars().count() == 1).then(|| w.chars().next()))
                .flatten()
                .filter(|c| matches!(c, 'Α' | 'Β' | 'Γ' | 'Δ'));
            for (i, def) in BOOKS.iter().enumerate() {
                if def.head.chars().count() > joined.chars().count() + 4 {
                    continue;
                }
                let d = edit_distance(&joined, def.head);
                if d > allowed_distance(def.head.chars().count()) {
                    continue;
                }
                // Prefer the right letter for numbered books, then the smaller distance.
                let letter_penalty = match (def.letter, letter) {
                    (Some(a), Some(b)) if a == b => 0,
                    (Some(_), _) => 1,
                    (None, _) => 0,
                };
                let score = d * 4 + letter_penalty;
                if best.is_none_or(|(_, bs, _)| score < bs) {
                    best = Some((i, score, letter));
                }
            }
        }
    }
    best
}

/// Words (Greek capitals, 3+ letters or a single sigla letter) of the page's first lines, left to right.
fn band_words(page: &OcrPage, max_top_frac: f32, min_height: i32) -> Vec<String> {
    let limit = (page.height as f32 * max_top_frac) as i32;
    let mut ws: Vec<(i32, String)> = page
        .words
        .iter()
        .filter(|w| w.top < limit && w.height >= min_height)
        .map(|w| (w.left, norm_head(&w.text)))
        .filter(|(_, n)| !n.is_empty())
        .collect();
    ws.sort_by_key(|w| w.0);
    ws.into_iter().map(|w| w.1).collect()
}

/// Read the running head (or, failing that, a title line) of a page.
pub fn read_head(page: &OcrPage) -> HeadRead {
    // The running head sits in the top ~7% of the page; a title line is larger and lower (up to ~25%).
    let head_words = band_words(page, 0.075, 0);
    if let Some((i, score, letter)) = match_name(&head_words) {
        let book = refine_letter(i, letter);
        return HeadRead {
            book: Some(book),
            dist: score / 4,
            from_title: false,
        };
    }
    // Title pages only print the name large, with `ΚΟΣΜΟΥ`-style sub-lines; accept only strong matches.
    let mut heights: Vec<i32> = page.words.iter().map(|w| w.height).collect();
    heights.sort_unstable();
    let median = heights.get(heights.len() / 2).copied().unwrap_or(30);
    let title_words: Vec<String> = band_words(page, 0.25, median * 14 / 10)
        .into_iter()
        .filter(|w| w.chars().count() >= 3)
        .collect();
    match match_name(&title_words) {
        Some((i, score, letter)) if score / 4 <= 1 => HeadRead {
            book: Some(refine_letter(i, letter)),
            dist: score / 4,
            from_title: true,
        },
        _ => HeadRead {
            book: None,
            dist: usize::MAX,
            from_title: false,
        },
    }
}

/// For numbered books pick the entry whose letter matches the one read (default: the first of the name).
fn refine_letter(i: usize, letter: Option<char>) -> usize {
    let head = BOOKS[i].head;
    if BOOKS[i].letter.is_none() {
        return i;
    }
    match letter {
        Some(l) => BOOKS
            .iter()
            .position(|d| d.head == head && d.letter == Some(l))
            .unwrap_or(i),
        None => i,
    }
}

/// A contiguous run of leaves belonging to one book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSpan {
    /// Index into [`BOOKS`].
    pub book: usize,
    pub first_leaf: u32,
    pub last_leaf: u32,
    /// Leaves in the span whose head named this book (the rest are inherited).
    pub head_hits: usize,
}

/// Assign leaves to books. `reads` are `(leaf, head)` in leaf order. A leaf without a head inherits the
/// previous book; isolated misreads (a different book for a single leaf between two leaves of the same
/// book) are smoothed away. Leaves before the first match belong to no book.
pub fn assign_books(reads: &[(u32, HeadRead)]) -> Vec<BookSpan> {
    let mut label: Vec<Option<usize>> = reads.iter().map(|(_, h)| h.book).collect();
    // Smooth single-leaf outliers: A B A -> A A A.
    for i in 1..label.len().saturating_sub(1) {
        if let (Some(p), Some(c), Some(n)) = (label[i - 1], label[i], label[i + 1]) {
            if p == n && c != p && reads[i].1.dist >= 1 {
                label[i] = Some(p);
            }
        }
    }
    // A book change must be confirmed by a following leaf naming the same book (or be the last leaf).
    let mut cur: Option<usize> = None;
    let mut spans: Vec<BookSpan> = Vec::new();
    for i in 0..label.len() {
        let leaf = reads[i].0;
        let confirmed = match label[i] {
            Some(b) if Some(b) != cur => {
                let ahead = label[i + 1..].iter().take(6).flatten().next();
                ahead.is_none_or(|a| *a == b) || reads[i].1.from_title
            }
            _ => false,
        };
        if confirmed {
            cur = label[i];
            // The title leaf (no head) just before a book's first running head belongs to the new book.
            let start = if !reads[i].1.from_title && i > 0 && label[i - 1].is_none() {
                reads[i - 1].0
            } else {
                leaf
            };
            if let Some(last) = spans.last_mut() {
                last.last_leaf = start.saturating_sub(1).max(last.first_leaf);
            }
            spans.push(BookSpan {
                book: cur.unwrap_or(0),
                first_leaf: start,
                last_leaf: leaf,
                head_hits: 0,
            });
        }
        if let (Some(span), Some(c)) = (spans.last_mut(), cur) {
            span.last_leaf = leaf;
            if label[i] == Some(c) {
                span.head_hits += 1;
            }
        }
    }
    // A span needs at least two running-head hits (or three leaves); weaker spans are misreads of the
    // surrounding book and are folded back into it. Neighbouring spans of the same book are merged.
    let mut out: Vec<BookSpan> = Vec::new();
    for sp in spans {
        let weak = sp.head_hits < 2 && sp.last_leaf - sp.first_leaf < 2;
        match out.last_mut() {
            Some(prev) if weak || prev.book == sp.book => {
                prev.last_leaf = sp.last_leaf;
                prev.head_hits += if weak { 0 } else { sp.head_hits };
            }
            _ => out.push(sp),
        }
    }
    out
}
