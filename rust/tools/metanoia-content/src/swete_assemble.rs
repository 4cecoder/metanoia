//! Assemble the OCR'd leaves of the three Swete volumes into per-book drafts and one `grc-swete` corpus
//! database, and measure them (`docs/SWETE_OCR.md`, sections 4 and 7).
//!
//! Steps: read every `ocr/<stem>_grc.tsv` (plus its `_margin.tsv` sidecar), read the running head of each
//! leaf, assign leaves to books ([`crate::swete_books`]), run [`crate::swete::post_process`] per book with the
//! Brenton verse counts as a soft structural prior (counts only), write per-book outputs and the combined
//! database, and compute the per-book table. The private references (eBible grclxx) are read only to
//! measure error rates and are never written anywhere.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{io_err, Result};
use crate::swete::{
    cer, fold_letters, post_process_with, usfm_verse_sets, verse_counts_from_usfm,
    write_corpus_db_multi, write_outputs, DbEntry, LayoutOptions, OcrPage, PostOptions, PostOutput,
};
use crate::swete_books::{
    assign_books_ordered, read_head_info, volume_book_order, BookSpan, BOOKS,
};
use crate::swete_margin::parse_readings_tsv;
use crate::swete_run::{leaf_stem, volume_id, VOLUMES};

/// Brenton / grclxx file code per canon work id (`02-GEN` ...).
pub fn file_code(canon: &str) -> Option<&'static str> {
    Some(match canon {
        "Genesis" => "02-GEN",
        "Exodus" => "03-EXO",
        "Leviticus" => "04-LEV",
        "Numbers" => "05-NUM",
        "Deuteronomy" => "06-DEU",
        "Joshua" => "07-JOS",
        "Judges" => "08-JDG",
        "Ruth" => "09-RUT",
        "1Samuel" => "10-1SA",
        "2Samuel" => "11-2SA",
        "1Kings" => "12-1KI",
        "2Kings" => "13-2KI",
        "1Chronicles" => "14-1CH",
        "2Chronicles" => "15-2CH",
        "Ezra" => "16-EZR",
        "Nehemiah" => "17-NEH",
        "Esther" => "43-ESG",
        "1Esdras" => "54-1ES",
        "Judith" => "42-JDT",
        "Tobit" => "41-TOB",
        "Psalms" => "20-PSA",
        "Job" => "19-JOB",
        "Proverbs" => "21-PRO",
        "Ecclesiastes" => "22-ECC",
        "SongofSolomon" => "23-SNG",
        "Wisdom" => "45-WIS",
        "Sirach" => "46-SIR",
        "Hosea" => "29-HOS",
        "Amos" => "31-AMO",
        "Micah" => "34-MIC",
        "Joel" => "30-JOL",
        "Obadiah" => "32-OBA",
        "Jonah" => "33-JON",
        "Nahum" => "35-NAM",
        "Habakkuk" => "36-HAB",
        "Zephaniah" => "37-ZEP",
        "Haggai" => "38-HAG",
        "Zechariah" => "39-ZEC",
        "Malachi" => "40-MAL",
        "Isaiah" => "24-ISA",
        "Jeremiah" => "25-JER",
        "Baruch" => "47-BAR",
        "Lamentations" => "26-LAM",
        "LetterofJeremiah" => "48-LJE",
        "Ezekiel" => "27-EZK",
        "Daniel" => "66-DAG",
        "Susanna" => "50-SUS",
        "Bel" => "51-BEL",
        "1Maccabees" => "52-1MA",
        "2Maccabees" => "53-2MA",
        "3Maccabees" => "57-3MA",
        "4Maccabees" => "59-4MA",
        _ => return None,
    })
}

/// Run configuration.
#[derive(Debug, Clone)]
pub struct AssembleConfig {
    /// Directory holding `ocr/`.
    pub work_dir: PathBuf,
    pub out_dir: PathBuf,
    /// Directory of Brenton USFM files: verse counts only (structure prior).
    pub brenton_dir: Option<PathBuf>,
    /// Private grclxx USFM directory: error measurement only.
    pub ref_dir: Option<PathBuf>,
    pub vols: Vec<u32>,
    pub low_conf: f32,
    /// Skip books already written under `out_dir/books/<canon>` (resume).
    pub only: Option<Vec<String>>,
}

/// Per-book numbers for the table in `docs/SWETE_OCR.md`.
#[derive(Debug, Clone, Serialize)]
pub struct BookReport {
    pub canon: String,
    pub title: String,
    pub vol: u32,
    pub first_leaf: u32,
    pub last_leaf: u32,
    pub pages: usize,
    pub head_hits: usize,
    pub verses: usize,
    pub chapters: usize,
    pub brenton_verses: Option<usize>,
    pub brenton_chapters: Option<usize>,
    pub chapters_equal_brenton: Option<usize>,
    pub words: usize,
    pub validator_hits: usize,
    pub lowconf_words: usize,
    pub verses_flagged: usize,
    pub lacuna_verses: usize,
    /// Private measurement against grclxx (different recension: an upper bound).
    pub cer_folded: Option<f64>,
    pub identity: Option<f64>,
    pub double_text: Option<String>,
}

fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

fn load_page(work: &Path, scan_id: &str, leaf: u32) -> Option<OcrPage> {
    let stem = leaf_stem(scan_id, leaf);
    let tsv = read(&work.join("ocr").join(format!("{stem}_grc.tsv")))?;
    let mut page = crate::swete::parse_tsv(&stem, &tsv).ok()?;
    if let Some(side) = read(&work.join("ocr").join(format!("{stem}_margin.tsv"))) {
        page.margin = parse_readings_tsv(&side);
    }
    Some(page)
}

/// Move verses of chapters above `at` into a second output, renumbering their chapters by `-at`.
fn split_output(out: PostOutput, at: u32, new_work: &str) -> (PostOutput, PostOutput) {
    let (mut a, mut b) = (out.clone(), out);
    a.verses.retain(|v| v.chapter <= at);
    a.lowconf.retain(|l| l.chapter <= at);
    b.verses.retain(|v| v.chapter > at);
    b.lowconf.retain(|l| l.chapter > at);
    for v in &mut b.verses {
        v.chapter -= at;
        v.work = new_work.to_string();
        v.native_ref = format!("{}:{}", v.chapter, v.verse);
    }
    for l in &mut b.lowconf {
        l.chapter -= at;
    }
    (a, b)
}

/// Best-match CER of our verses against the reference within a window of verse numbers, plus how often the
/// best match carries the same number. Measurement only.
fn measure(out: &PostOutput, reference: &str) -> (Option<f64>, Option<f64>) {
    let refs = usfm_verse_sets(reference);
    let (mut dist, mut chars, mut same, mut n) = (0.0f64, 0usize, 0usize, 0usize);
    for v in out.verses.iter().filter(|v| v.verse > 0 && !v.partial) {
        let Some(rm) = refs.get(&v.chapter) else {
            continue;
        };
        let ours = fold_letters(&v.text);
        let lo = v.verse.saturating_sub(2);
        let mut best: Option<(f64, u32, usize)> = None;
        for (rv, rt) in rm.range(lo..=v.verse + 2) {
            let rf = fold_letters(rt);
            let c = cer(&ours, &rf);
            if best.is_none_or(|b| c < b.0) {
                best = Some((c, *rv, rf.chars().count()));
            }
        }
        if let Some((c, rv, len)) = best {
            dist += c * len as f64;
            chars += len;
            same += usize::from(rv == v.verse);
            n += 1;
        }
    }
    if n == 0 || chars == 0 {
        return (None, None);
    }
    (Some(dist / chars as f64), Some(same as f64 / n as f64))
}

fn counts_of(out: &PostOutput) -> BTreeMap<u32, usize> {
    let mut m: BTreeMap<u32, usize> = BTreeMap::new();
    for v in out.verses.iter().filter(|v| v.verse > 0) {
        *m.entry(v.chapter).or_default() += 1;
    }
    m
}

/// Spans per volume from the running heads of every OCR'd leaf.
pub fn volume_spans(cfg: &AssembleConfig, vol: u32) -> Vec<BookSpan> {
    let Some(scan_id) = volume_id(vol) else {
        return Vec::new();
    };
    let count = VOLUMES.iter().find(|v| v.0 == vol).map_or(0, |v| v.2);
    let mut reads = Vec::new();
    for leaf in 1..=count {
        if let Some(page) = load_page(&cfg.work_dir, scan_id, leaf) {
            reads.push((leaf, read_head_info(&page)));
        }
    }
    if std::env::var_os("SWETE_DEBUG_HEADS").is_some() {
        for (leaf, h) in &reads {
            eprintln!("head {leaf} {h:?}");
        }
    }
    assign_books_ordered(&reads, &volume_book_order(vol))
}

/// Second structural prior: verse counts per chapter of the private Rahlfs-style reference (counts only,
/// never text). Swete's versification agrees with it where it differs from Brenton's (Exodus 40: 32).
fn alt_counts(cfg: &AssembleConfig, canon: &str, ezra_split: bool) -> BTreeMap<u32, u32> {
    let Some(dir) = &cfg.ref_dir else {
        return BTreeMap::new();
    };
    let counts = |c: &str| -> BTreeMap<u32, u32> {
        file_code(c)
            .and_then(|code| read(&dir.join(format!("{code}grclxx.usfm"))))
            .map(|t| verse_counts_from_usfm(&t))
            .unwrap_or_default()
    };
    let mut out = counts(canon);
    if ezra_split {
        let ezra_chapters = out.keys().max().copied().unwrap_or(10);
        for (c, n) in counts("Nehemiah") {
            out.insert(ezra_chapters + c, n);
        }
    }
    out
}

/// Run the whole assembly. Returns one report per (canon) book, in volume order.
pub fn assemble(cfg: &AssembleConfig) -> Result<Vec<BookReport>> {
    let books_dir = cfg.out_dir.join("books");
    std::fs::create_dir_all(&books_dir).map_err(io_err(&books_dir))?;
    let mut reports = Vec::new();
    let mut db_outputs: Vec<(String, String, String, String, PostOutput)> = Vec::new();
    let mut scan_ids: Vec<String> = Vec::new();
    for &vol in &cfg.vols {
        let Some(scan_id) = volume_id(vol) else {
            continue;
        };
        scan_ids.push(scan_id.to_string());
        for span in volume_spans(cfg, vol) {
            let def = &BOOKS[span.book];
            if cfg
                .only
                .as_ref()
                .is_some_and(|o| !o.iter().any(|c| c == def.canon))
            {
                continue;
            }
            let pages: Vec<OcrPage> = (span.first_leaf..=span.last_leaf)
                .filter_map(|l| load_page(&cfg.work_dir, scan_id, l))
                .collect();
            if pages.is_empty() {
                continue;
            }
            // Soft structural prior: verse counts of the Brenton book (and Nehemiah appended for Esdras B).
            let read_counts = |canon: &str| -> BTreeMap<u32, u32> {
                let (Some(dir), Some(code)) = (&cfg.brenton_dir, file_code(canon)) else {
                    return BTreeMap::new();
                };
                read(&dir.join(format!("{code}eng-Brenton.usfm")))
                    .map(|t| verse_counts_from_usfm(&t))
                    .unwrap_or_default()
            };
            let mut prior = read_counts(def.canon);
            let ezra_split = def.canon == "Ezra";
            if ezra_split {
                let ezra_chapters = prior.keys().max().copied().unwrap_or(10);
                for (c, n) in read_counts("Nehemiah") {
                    prior.insert(ezra_chapters + c, n);
                }
            }
            let psalm_like = matches!(def.canon, "Psalms" | "Odes");
            let opts = PostOptions {
                work: def.canon.to_string(),
                scan_id: scan_id.to_string(),
                start: Some(if psalm_like { (0, 0) } else { (1, 1) }),
                low_conf: cfg.low_conf,
                layout: LayoutOptions::default(),
                verse_counts: prior.clone(),
            };
            let alt = alt_counts(cfg, def.canon, ezra_split);
            let out = post_process_with(&pages, &opts, &alt);
            let parts: Vec<(String, String, PostOutput)> = if ezra_split {
                let at = prior
                    .keys()
                    .copied()
                    .filter(|c| *c <= 10)
                    .max()
                    .unwrap_or(10);
                let (e, n) = split_output(out, at, "Nehemiah");
                vec![
                    ("Ezra".into(), "Ezra".into(), e),
                    ("Nehemiah".into(), "Nehemiah".into(), n),
                ]
            } else {
                vec![(def.canon.into(), def.title.into(), out)]
            };
            for (canon, title, out) in parts {
                let dir = books_dir.join(&canon);
                write_outputs(&out, &dir)?;
                let ours = counts_of(&out);
                let brenton = read_counts(&canon);
                let measured = match (&cfg.ref_dir, file_code(&canon)) {
                    (Some(rd), Some(code)) => {
                        read(&rd.join(format!("{code}grclxx.usfm"))).map(|t| measure(&out, &t))
                    }
                    _ => None,
                };
                let eq = brenton
                    .iter()
                    .filter(|(c, n)| ours.get(c).copied() == Some(**n as usize))
                    .count();
                let words: usize = out
                    .verses
                    .iter()
                    .map(|v| v.text.split_whitespace().count())
                    .sum();
                let validator_hits = out
                    .lowconf
                    .iter()
                    .filter(|l| l.reasons.iter().any(|r| !r.starts_with("conf<")))
                    .count();
                let lowconf_words = out
                    .lowconf
                    .iter()
                    .filter(|l| l.reasons.iter().any(|r| r.starts_with("conf<")))
                    .count();
                reports.push(BookReport {
                    canon: canon.clone(),
                    title: title.clone(),
                    vol,
                    first_leaf: span.first_leaf,
                    last_leaf: span.last_leaf,
                    pages: pages.len(),
                    head_hits: span.head_hits,
                    verses: out.verses.iter().filter(|v| v.verse > 0).count(),
                    chapters: ours.len(),
                    brenton_verses: (!brenton.is_empty())
                        .then(|| brenton.values().sum::<u32>() as usize),
                    brenton_chapters: (!brenton.is_empty()).then_some(brenton.len()),
                    chapters_equal_brenton: (!brenton.is_empty()).then_some(eq),
                    words,
                    validator_hits,
                    lowconf_words,
                    verses_flagged: out.verses.iter().filter(|v| v.status == "ocr").count(),
                    lacuna_verses: out
                        .verses
                        .iter()
                        .filter(|v| v.flags.iter().any(|f| f == "lacuna"))
                        .count(),
                    cer_folded: measured.and_then(|m| m.0),
                    identity: measured.and_then(|m| m.1),
                    double_text: def.double_text.map(str::to_string),
                });
                let grp = BOOKS
                    .iter()
                    .find(|b| b.canon == canon)
                    .map_or("anagignoskomena", |b| b.grp);
                db_outputs.push((canon, title, grp.to_string(), String::new(), out));
            }
        }
    }
    let entries: Vec<DbEntry<'_>> = db_outputs
        .iter()
        .map(|(work, title, grp, sub, out)| DbEntry {
            work: work.clone(),
            title: title.clone(),
            grp: metanoia_db::corpus::order_key(work, grp)
                .1
                .label()
                .to_string(),
            sub: sub.clone(),
            output: out,
        })
        .collect();
    let db = cfg.out_dir.join("grc-swete.db");
    if db.exists() {
        std::fs::remove_file(&db).map_err(io_err(&db))?;
    }
    write_corpus_db_multi(&entries, &scan_ids, &db)?;
    let json = serde_json::to_string_pretty(&reports)?;
    let rp = cfg.out_dir.join("report.json");
    std::fs::write(&rp, json).map_err(io_err(&rp))?;
    Ok(reports)
}

/// Markdown table of the per-book numbers.
pub fn report_markdown(reports: &[BookReport]) -> String {
    let mut s = String::from(
        "| Book | Vol | Leaves | Pages | Verses | vs Brenton | Chapters = Brenton | Words | Validator hits | Low-conf words | CER (private) | Identity | Notes |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
    );
    for r in reports {
        let pct = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{:.1}%", x * 100.0));
        let _ = writeln!(
            s,
            "| {} | {} | {}-{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            r.canon,
            r.vol,
            r.first_leaf,
            r.last_leaf,
            r.pages,
            r.verses,
            r.brenton_verses.map_or("-".to_string(), |v| v.to_string()),
            match (r.chapters_equal_brenton, r.brenton_chapters) {
                (Some(a), Some(b)) => format!("{a}/{b}"),
                _ => "-".into(),
            },
            r.words,
            r.validator_hits,
            r.lowconf_words,
            pct(r.cer_folded),
            pct(r.identity),
            r.double_text
                .as_deref()
                .map_or(String::new(), |d| format!("double text: {d}")),
        );
    }
    s
}
