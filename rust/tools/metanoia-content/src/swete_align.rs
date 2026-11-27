//! Dynamic-programming verse alignment for the Swete run (`docs/SWETE_OCR.md` section 13).
//!
//! The greedy numeral-by-numeral count of `swete::post_process` loses its place after one lost chapter
//! start and never recovers. Here the whole book is one alignment problem. The state is the last verse
//! that has started, `(chapter, verse)`; every body line either starts no verse, or one to a few, in
//! canonical order (next verse of the chapter, or verse 1 of the next chapter). The cost of a plan is
//! the sum of
//!
//! * how well the starts on each line agree with the margin numerals read there (strip re-OCR plus main
//!   pass, weak readings count less), the roman chapter numeral and Greek-numeral psalm headings,
//! * how far each chapter's length is from the structural prior (counts only, never text), and
//! * how well the state at each page boundary agrees with Swete's running head, which names the first
//!   verse starting on a verso and the last verse starting on a recto.
//!
//! The minimum-cost plan is found by a beamed Viterbi pass, so one wrong or missing numeral can no longer
//! shift everything after it: the next page head pulls the count back.

use std::collections::{BTreeMap, HashMap};

/// What the margin and layout of one body line says about verse starts.
#[derive(Debug, Clone, Default)]
pub struct LineObs {
    pub page: usize,
    /// Margin numerals read (0 = a numeral the OCR could not read).
    pub nums: Vec<u32>,
    /// Numerals read with low confidence (subset of `nums`).
    pub weak: Vec<u32>,
    pub roman: Option<u32>,
    /// The roman token read as verse digits (`II` = 11).
    pub roman_alt: Option<u32>,
    /// A Greek-numeral heading (psalm number) is printed just above this line.
    pub heading_before: bool,
    /// Inline marker candidates on the line (superscripts read as digits, junk or fused letters).
    pub ncand: usize,
    /// The previous line ends a sentence (a verse may begin here without a marker).
    pub after_stop: bool,
}

/// Running head of a page: first verse starting on a verso, last verse starting on a recto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageAnchor {
    pub chapter: Option<u32>,
    pub verse: u32,
    /// `true`: first verse starting on the page; `false`: last.
    pub first: bool,
}

/// Tunable costs.
#[derive(Debug, Clone, Copy)]
pub struct Costs {
    pub miss_with_marker: f64,
    pub miss: f64,
    pub spurious: f64,
    pub head_verse: f64,
    pub head_chapter: f64,
    /// Per verse still missing at the end of the book (the book must be consumed).
    pub unconsumed: f64,
    pub beam: f64,
    pub max_states: usize,
}

impl Default for Costs {
    fn default() -> Self {
        Self {
            miss_with_marker: 0.8,
            miss: 2.0,
            spurious: 1.3,
            head_verse: 4.0,
            head_chapter: 1.5,
            unconsumed: 3.0,
            beam: 1.0e9,
            max_states: 100_000,
        }
    }
}

/// Plan for the lines: verse starts `(chapter, verse)` per line in order (verse 0 = psalm title after a
/// heading), plus the total cost.
#[derive(Debug, Clone, Default)]
pub struct Alignment {
    pub starts: Vec<Vec<(u32, u32)>>,
    pub cost: f64,
}

const MAX_STARTS: usize = 4;
const SLACK: u32 = 3;

struct Space {
    /// Largest expected verse count per chapter index (0 = before the first chapter).
    len: Vec<u32>,
    /// The two expected counts per chapter (primary prior, alternative prior).
    lens: Vec<(u32, u32)>,
    base: Vec<usize>,
    cv: Vec<(u32, u32)>,
}

impl Space {
    fn new(counts: &BTreeMap<u32, u32>, alt: &BTreeMap<u32, u32>) -> Self {
        let cmax = counts.keys().max().copied().unwrap_or(1) + 2;
        let last = counts.values().next_back().copied().unwrap_or(30);
        let mut len = vec![0u32; cmax as usize + 1];
        let mut lens = vec![(0u32, 0u32); cmax as usize + 1];
        for c in 1..=cmax {
            let p = counts.get(&c).copied().unwrap_or(last);
            let a = alt.get(&c).copied().unwrap_or(p);
            lens[c as usize] = (p, a);
            len[c as usize] = p.max(a);
        }
        let mut base = Vec::new();
        let mut cv = Vec::new();
        for c in 0..=cmax {
            base.push(cv.len());
            for v in 0..=len[c as usize] + SLACK {
                cv.push((c, v));
            }
        }
        Self {
            len,
            lens,
            base,
            cv,
        }
    }
    fn id(&self, c: u32, v: u32) -> Option<usize> {
        let c = c as usize;
        (c < self.len.len() && v <= self.len[c] + SLACK).then(|| self.base[c] + v as usize)
    }
    fn cmax(&self) -> u32 {
        self.len.len() as u32 - 1
    }
}

fn len_cost1(v: u32, l: u32) -> f64 {
    match v.abs_diff(l) {
        0 => 0.0,
        1 => 2.2,
        2 => 4.0,
        3 => 5.5,
        d => 7.0 + 1.5 * (d - 4).min(60) as f64,
    }
}

/// Cost of ending chapter `c` after verse `v`: distance to the nearer of the two expected counts.
fn len_cost(sp: &Space, c: u32, v: u32) -> f64 {
    let (p, a) = sp.lens[c as usize];
    len_cost1(v, p).min(len_cost1(v, a))
}

/// All plans of 0..=MAX_STARTS consecutive starts from `from` (ids) with their transition costs.
fn expand(
    sp: &Space,
    from: usize,
    allow_heading: bool,
    seq: &mut Vec<usize>,
    cost: f64,
    out: &mut Vec<(Vec<usize>, f64)>,
) {
    out.push((seq.clone(), cost));
    if seq.len() >= MAX_STARTS || cost > 9.0 {
        return;
    }
    let (c, v) = sp.cv[seq.last().copied().unwrap_or(from)];
    let l = sp.len[c as usize];
    let mut next: Vec<(u32, u32, f64)> = Vec::new();
    if v + 1 <= l + SLACK {
        next.push((c, v + 1, if v < l { 0.0 } else { 1.5 * (v + 1 - l) as f64 }));
    }
    if v > 0 && c < sp.cmax() {
        next.push((c + 1, 1, len_cost(sp, c, v)));
        if allow_heading {
            next.push((c + 1, 0, 0.5 * len_cost(sp, c, v)));
        }
    } else if v == 0 && c == 0 {
        next.push((1, 1, 0.0));
        if allow_heading {
            next.push((1, 0, 0.0));
        }
    }
    for (nc, nv, tc) in next {
        if let Some(id) = sp.id(nc, nv) {
            if nv == 0 && !allow_heading {
                continue;
            }
            seq.push(id);
            expand(sp, from, allow_heading, seq, cost + tc, out);
            seq.pop();
        }
    }
}

/// Agreement of the starts chosen on a line with what the line shows.
fn obs_cost(sp: &Space, line: &LineObs, prev: usize, seq: &[usize], k: &Costs) -> f64 {
    let mut cost = 0.0;
    let mut nums: Vec<u32> = line.nums.clone();
    let mut weak: Vec<u32> = line.weak.clone();
    let mut roman_used = false;
    let mut alt_used = false;
    let mut unreadable_used = false;
    let mut unmatched = 0usize;
    let mut heading_used = false;
    let mut pc = sp.cv[prev].0;
    for &id in seq {
        let (c, v) = sp.cv[id];
        let chapter_start = c != pc;
        pc = c;
        if v == 0 {
            heading_used = true;
            continue;
        }
        if let Some(pos) = nums.iter().position(|n| *n == v) {
            nums.remove(pos);
            if let Some(w) = weak.iter().position(|n| *n == v) {
                weak.remove(w);
                cost += 0.3;
            }
        } else if chapter_start && v == 1 && line.roman == Some(c) && !roman_used {
            roman_used = true;
        } else if !alt_used && line.roman_alt == Some(v) {
            alt_used = true;
            cost += 0.5;
        } else if !unreadable_used && nums.contains(&0) {
            unreadable_used = true;
            cost += 0.6;
        } else {
            unmatched += 1;
            cost += if unmatched <= line.ncand {
                k.miss_with_marker
            } else if line.after_stop && unmatched == 1 {
                k.miss * 0.6
            } else {
                k.miss
            };
        }
    }
    for n in nums.iter().filter(|n| **n > 0) {
        cost += if weak.contains(n) { 0.3 } else { k.spurious };
    }
    if let Some(r) = line.roman {
        if !roman_used && Some(r) != line.roman_alt.filter(|_| alt_used) {
            cost += if r == pc + 1 || r == sp.cv[prev].0 + 1 {
                1.0
            } else {
                0.3
            };
        }
    }
    if line.heading_before && !heading_used {
        cost += 4.0;
    }
    cost
}

/// Mismatch of one candidate (the verse that starts first on the page) with the head.
fn head_cost(sp: &Space, a: PageAnchor, cand: (u32, u32), k: &Costs) -> f64 {
    let _ = sp;
    let mut c = 0.0;
    if cand.1 != a.verse {
        c += k.head_verse;
    }
    if a.chapter.is_some_and(|ch| ch != cand.0) {
        c += k.head_chapter;
    }
    c
}

/// Cost of a state, taken before a page's first line, against the page's "first verse" head.
fn first_anchor_cost(sp: &Space, a: PageAnchor, state: usize, k: &Costs) -> f64 {
    let (c, v) = sp.cv[state];
    let mut best = f64::INFINITY;
    // Candidates for the next verse to start: the next of the chapter, the first of the next chapter.
    best = best.min(head_cost(sp, a, (c, v + 1), k));
    if c < sp.cmax() {
        best = best.min(head_cost(sp, a, (c + 1, 1), k) + len_cost(sp, c, v) * 0.3);
        if v == 0 && c > 0 {
            best = best.min(head_cost(sp, a, (c, 1), k));
        }
    }
    best
}

/// Align the lines of a book.
///
/// `anchors[p]` is the running head of page `p` (if parsed), `counts` the structural prior (verses per
/// chapter), `init` the last verse that started before the first line (`(c, v-1)` of the first verse).
pub fn align(
    lines: &[LineObs],
    anchors: &[Option<PageAnchor>],
    counts: &BTreeMap<u32, u32>,
    alt: &BTreeMap<u32, u32>,
    init: (u32, u32),
    k: &Costs,
) -> Alignment {
    let sp = Space::new(counts, alt);
    let n = lines.len();
    if n == 0 {
        return Alignment::default();
    }
    let anchor_of = |p: usize| anchors.get(p).copied().flatten();
    let max_len = sp.len.iter().copied().max().unwrap_or(0) + SLACK;
    let usable = |a: &PageAnchor| a.verse <= max_len && (a.first || a.verse > 0);
    // Initial states.
    let mut cur: HashMap<usize, f64> = HashMap::new();
    if let Some(id) = sp.id(init.0, init.1) {
        cur.insert(id, 0.0);
    }
    if let Some(a) = anchor_of(lines[0].page).filter(|a| a.first && a.verse >= 1 && usable(a)) {
        for (id, &(c, v)) in sp.cv.iter().enumerate() {
            if v + 1 == a.verse && a.chapter.is_none_or(|ch| ch == c) && c > 0 {
                cur.entry(id).or_insert(1.0);
            }
        }
    }
    if cur.is_empty() {
        cur.insert(0, 0.0);
    }
    // The whole book must be consumed: every verse of the prior still unstarted costs.
    let remaining = |id: usize| -> f64 {
        let (c, v) = sp.cv[id];
        let cmax_prior = counts.keys().max().copied().unwrap_or(0);
        let mut r = sp.len[c as usize].saturating_sub(v) as f64;
        for cc in c + 1..=cmax_prior {
            r += sp.len[cc as usize] as f64;
        }
        r
    };
    type Back = HashMap<usize, (usize, Vec<usize>)>;
    let mut backs: Vec<Back> = Vec::with_capacity(n);
    let mut scratch: Vec<(Vec<usize>, f64)> = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        let first_on_page = li == 0 || lines[li - 1].page != line.page;
        let last_on_page = li + 1 == n || lines[li + 1].page != line.page;
        if first_on_page {
            if let Some(a) = anchor_of(line.page).filter(|a| a.first && a.verse >= 1 && usable(a)) {
                for (s, c) in cur.iter_mut() {
                    *c += first_anchor_cost(&sp, a, *s, k);
                }
            }
        }
        let mut next: HashMap<usize, f64> = HashMap::new();
        let mut back: Back = HashMap::new();
        for (&s, &c0) in &cur {
            scratch.clear();
            expand(
                &sp,
                s,
                line.heading_before,
                &mut Vec::new(),
                0.0,
                &mut scratch,
            );
            for (seq, tc) in scratch.iter() {
                let end = seq.last().copied().unwrap_or(s);
                let mut c = c0 + tc + obs_cost(&sp, line, s, seq, k);
                if last_on_page {
                    if let Some(a) = anchor_of(line.page).filter(|a| !a.first && usable(a)) {
                        c += head_cost(&sp, a, sp.cv[end], k);
                    }
                }
                if next.get(&end).is_none_or(|b| c < *b) {
                    next.insert(end, c);
                    back.insert(end, (s, seq.clone()));
                }
            }
        }
        // Beam.
        let best = next.values().copied().fold(f64::INFINITY, f64::min);
        next.retain(|_, c| *c <= best + k.beam);
        if next.len() > k.max_states {
            let mut cs: Vec<f64> = next.values().copied().collect();
            cs.sort_by(f64::total_cmp);
            let cut = cs[k.max_states - 1];
            next.retain(|_, c| *c <= cut);
        }
        back.retain(|e, _| next.contains_key(e));
        backs.push(back);
        cur = next;
    }
    let (mut st, cost) = cur
        .iter()
        .map(|(s, c)| (*s, *c + k.unconsumed * remaining(*s)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, 0.0));
    let mut starts: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
    for li in (0..n).rev() {
        if let Some((p, seq)) = backs[li].get(&st) {
            starts[li] = seq.iter().map(|id| sp.cv[*id]).collect();
            st = *p;
        }
    }
    Alignment { starts, cost }
}
