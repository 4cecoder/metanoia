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

// ---------------------------------------------------------------- ordered assignment (monotone book order)

/// Books printed in each volume, in Swete's order (canon ids; see `docs/SWETE_OCR.md` section 13).
pub fn volume_book_order(vol: u32) -> Vec<usize> {
    let canons: &[&str] = match vol {
        1 => &[
            "Genesis",
            "Exodus",
            "Leviticus",
            "Numbers",
            "Deuteronomy",
            "Joshua",
            "Judges",
            "Ruth",
            "1Samuel",
            "2Samuel",
            "1Kings",
            "2Kings",
        ],
        2 => &[
            "1Chronicles",
            "2Chronicles",
            "1Esdras",
            "Ezra",
            "Esther",
            "Judith",
            "Tobit",
            "Psalms",
            "Odes",
            "Proverbs",
            "Ecclesiastes",
            "SongofSolomon",
            "Job",
            "Wisdom",
            "Sirach",
            "PsalmsofSolomon",
        ],
        _ => &[
            "Hosea",
            "Amos",
            "Micah",
            "Joel",
            "Obadiah",
            "Jonah",
            "Nahum",
            "Habakkuk",
            "Zephaniah",
            "Haggai",
            "Zechariah",
            "Malachi",
            "Isaiah",
            "Jeremiah",
            "Baruch",
            "Lamentations",
            "LetterofJeremiah",
            "Ezekiel",
            "Daniel",
            "Susanna",
            "Bel",
            "1Maccabees",
            "2Maccabees",
            "3Maccabees",
            "4Maccabees",
        ],
    };
    canons
        .iter()
        .filter_map(|c| BOOKS.iter().position(|b| b.canon == *c))
        .collect()
}

/// What a leaf's head says, without committing to one book: the name group (all numbered books share one
/// name) plus the letter candidates and the appendix marker (`[ΑΡΡ.`, the apparatus appendix at the back).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeadInfo {
    /// Printed Greek name matched (`BOOKS[i].head`), if any.
    pub name: Option<&'static str>,
    /// Edit distance of the name match.
    pub dist: usize,
    /// Letter candidates read after the name (`Α`..`Δ`; `Τ'` and similar count as Γ).
    pub letters: Vec<char>,
    /// The head carries the appendix marker.
    pub appendix: bool,
    /// The name came from a large title line.
    pub from_title: bool,
}

fn letter_candidates(tok: &str) -> Vec<char> {
    let mut v = Vec::new();
    for c in tok.chars() {
        let m = match c {
            'Α' | 'Λ' => Some('Α'),
            'Β' => Some('Β'),
            'Γ' | 'Τ' | 'Π' => Some('Γ'),
            'Δ' => Some('Δ'),
            _ => None,
        };
        if let Some(m) = m {
            if !v.contains(&m) {
                v.push(m);
            }
        }
    }
    v
}

/// Words of the top band grouped into rows (by vertical position), top row first, each left to right.
fn band_rows(page: &OcrPage, max_top_frac: f32) -> Vec<Vec<String>> {
    let limit = (page.height as f32 * max_top_frac) as i32;
    let mut ws: Vec<(i32, i32, String)> = page
        .words
        .iter()
        .filter(|w| w.top < limit)
        .map(|w| (w.top + w.height / 2, w.left, norm_head(&w.text)))
        .filter(|(_, _, n)| !n.is_empty())
        .collect();
    ws.sort_by_key(|w| w.0);
    let mut rows: Vec<Vec<(i32, i32, String)>> = Vec::new();
    for w in ws {
        match rows.last_mut() {
            Some(r) if w.0 - r.last().map_or(0, |x| x.0) <= 30 => r.push(w),
            _ => rows.push(vec![w]),
        }
    }
    rows.into_iter()
        .map(|mut r| {
            r.sort_by_key(|w| w.1);
            r.into_iter().map(|w| w.2).collect()
        })
        .collect()
}

/// Read the head of a page as a [`HeadInfo`].
pub fn read_head_info(page: &OcrPage) -> HeadInfo {
    let rows = band_rows(page, 0.075);
    let words: Vec<String> = rows.iter().flatten().cloned().collect();
    let appendix = words
        .iter()
        .any(|w| w.chars().count() == 3 && edit_distance(w, "ΑΡΡ") <= 1);
    // Best name over single or joined word pairs, tolerant like `match_name`.
    let mut best: Option<(usize, &'static str, usize)> = None; // (word index after name, name, dist)
    let mut best_row: &[String] = &[];
    for row in rows.iter().take(3) {
        for start in 0..row.len().min(5) {
            for take in 1..=2usize {
                if start + take > row.len() {
                    continue;
                }
                let joined: String = row[start..start + take].concat();
                if joined.chars().count() < 3 {
                    continue;
                }
                for def in BOOKS {
                    if def.head.chars().count() > joined.chars().count() + 4 {
                        continue;
                    }
                    let d = edit_distance(&joined, def.head);
                    if d > allowed_distance(def.head.chars().count()) {
                        continue;
                    }
                    if best.is_none_or(|(_, _, bd)| d < bd) {
                        best = Some((start + take, def.head, d));
                        best_row = row;
                    }
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    if let Some((after, name, dist)) = best {
        // Letter candidates: the next two words only when they are short (a name never follows).
        let mut letters = Vec::new();
        for w in best_row.iter().skip(after).take(3) {
            if w.chars().count() <= 2 {
                for c in letter_candidates(w) {
                    if !letters.contains(&c) {
                        letters.push(c);
                    }
                }
            }
            if !letters.is_empty() {
                break;
            }
        }
        return HeadInfo {
            name: Some(name),
            dist,
            letters,
            appendix,
            from_title: false,
        };
    }
    let r = read_head(page);
    HeadInfo {
        name: r.book.map(|i| BOOKS[i].head),
        dist: if r.book.is_some() { r.dist } else { 0 },
        letters: r
            .book
            .and_then(|i| BOOKS[i].letter)
            .into_iter()
            .collect::<Vec<_>>(),
        appendix,
        from_title: r.from_title,
    }
}

const NEW_SPAN: f64 = 4.0;
const SKIP_BOOK: f64 = 1.5;
const BACKWARD: f64 = 14.0;

/// Cost of labelling a leaf as `book` given its head.
fn leaf_cost(h: &HeadInfo, book: usize) -> f64 {
    let def = &BOOKS[book];
    let Some(name) = h.name else {
        return 0.3;
    };
    let name_cost = if name == def.head {
        h.dist as f64 * 0.5
    } else {
        3.0
    };
    let letter_cost = match def.letter {
        Some(l) if name == def.head => {
            if h.letters.is_empty() {
                0.6
            } else if h.letters.contains(&l) {
                0.0
            } else {
                2.0
            }
        }
        _ => 0.0,
    };
    name_cost + letter_cost
}

/// Assign leaves to the books of one volume with a Viterbi pass over the book order: labels are
/// monotone (a small cost allows skipping a book, a large one going back), letters of numbered
/// books are weak evidence that the whole span outvotes, and leaves after the appendix marker are
/// back matter. `reads` are `(leaf, head)` in leaf order, `order` the volume's book indices.
pub fn assign_books_ordered(reads: &[(u32, HeadInfo)], order: &[usize]) -> Vec<BookSpan> {
    let n = reads.len();
    let m = order.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }
    // States 0..m = books, m = front matter, m+1 = back matter (absorbing).
    let front = m;
    let back = m + 1;
    let s = m + 2;
    let mut cost = vec![vec![f64::INFINITY; s]; n];
    let mut from = vec![vec![usize::MAX; s]; n];
    let obs = |h: &HeadInfo, st: usize| -> f64 {
        if st == front {
            if h.name.is_some() && h.dist <= 1 {
                4.0
            } else {
                0.2
            }
        } else if st == back {
            if h.appendix {
                0.0
            } else if h.name.is_some() {
                3.0
            } else {
                0.4
            }
        } else if h.appendix {
            2.5
        } else {
            leaf_cost(h, order[st])
        }
    };
    for st in 0..s {
        if st == front || st < m {
            let start = if st == front { 0.0 } else { 6.0 };
            cost[0][st] = start + obs(&reads[0].1, st);
        }
    }
    for i in 1..n {
        for st in 0..s {
            let o = obs(&reads[i].1, st);
            for pst in 0..s {
                let c0 = cost[i - 1][pst];
                if !c0.is_finite() {
                    continue;
                }
                let t = if pst == st {
                    0.0
                } else if pst == back {
                    continue;
                } else if st == front {
                    continue;
                } else if st == back {
                    NEW_SPAN
                } else if pst == front {
                    NEW_SPAN
                } else if st > pst {
                    NEW_SPAN + SKIP_BOOK * (st - pst - 1) as f64
                } else {
                    BACKWARD
                };
                let c = c0 + t + o;
                if c < cost[i][st] {
                    cost[i][st] = c;
                    from[i][st] = pst;
                }
            }
        }
    }
    let mut st = (0..s)
        .min_by(|a, b| cost[n - 1][*a].total_cmp(&cost[n - 1][*b]))
        .unwrap_or(0);
    let mut labels = vec![front; n];
    for i in (0..n).rev() {
        labels[i] = st;
        if i > 0 {
            st = from[i][st];
        }
    }
    let mut spans: Vec<BookSpan> = Vec::new();
    for (i, &lab) in labels.iter().enumerate() {
        if lab >= m {
            continue;
        }
        let leaf = reads[i].0;
        let hit = reads[i]
            .1
            .name
            .is_some_and(|nm| nm == BOOKS[order[lab]].head) as usize;
        match spans.last_mut() {
            Some(sp) if sp.book == order[lab] && labels[i - 1] == lab => {
                sp.last_leaf = leaf;
                sp.head_hits += hit;
            }
            _ => spans.push(BookSpan {
                book: order[lab],
                first_leaf: leaf,
                last_leaf: leaf,
                head_hits: hit,
            }),
        }
    }
    // The title leaves (headless, just before a book's first head) belong to the new book; trailing
    // headless leaves after the last head of the final span (indices, blanks) are cut off.
    for k in 0..spans.len() {
        let first = spans[k].first_leaf;
        let mut start = first;
        let idx = reads.iter().position(|r| r.0 == first).unwrap_or(0);
        let lower = if k == 0 { 0 } else { spans[k - 1].last_leaf };
        let mut j = idx;
        while j > 0 && idx - j < 2 {
            let (leaf, h) = (&reads[j - 1].0, &reads[j - 1].1);
            if *leaf <= lower || h.name.is_some() || h.appendix {
                break;
            }
            start = *leaf;
            j -= 1;
        }
        if k > 0 && start <= spans[k - 1].last_leaf {
            start = spans[k - 1].last_leaf + 1;
        }
        spans[k].first_leaf = start;
        if k > 0 {
            spans[k - 1].last_leaf = spans[k - 1].last_leaf.min(start.saturating_sub(1));
        }
    }
    // Extend each span up to the next one's start (headless leaves between), cut the final tail.
    for k in 0..spans.len() {
        if k + 1 < spans.len() {
            spans[k].last_leaf = spans[k + 1].first_leaf - 1;
        } else {
            let last_hit = reads
                .iter()
                .filter(|r| {
                    r.0 >= spans[k].first_leaf
                        && !r.1.appendix
                        && r.1.name.is_some_and(|nm| nm == BOOKS[spans[k].book].head)
                })
                .map(|r| r.0)
                .max()
                .unwrap_or(spans[k].last_leaf);
            spans[k].last_leaf = (last_hit + 1).min(spans[k].last_leaf);
        }
    }
    spans
}
