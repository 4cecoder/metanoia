//! Proofreading tooling for the Swete draft (`docs/SWETE_OCR.md`, section 5). No model is called here.
//!
//! - [`build_queue`] exports one record per flagged word (page id, word box, line crop, OCR text, confidence,
//!   reasons, verse context): exactly the input a vision model or a human reviewer needs.
//! - [`apply_corrections`] applies reviewed corrections (JSON) to a `grc-swete.db`, records provenance
//!   (reviewer = `human` | `human:<name>` | `model:<name>`, timestamp) in `proof_log`, and moves verses through
//!   the statuses `ocr -> auto-checked -> proofread -> verified`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{io_err, Result};
use crate::swete::{LowConfWord, VerseRow, WITNESS_ID};

/// One flagged word, ready for review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    /// Stable id `<work>/<chapter>:<verse>/<word_index>`.
    pub id: String,
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    pub word_index: usize,
    /// Scan page id (`<archive id>_<leaf>`); the leaf is the last number.
    pub page_id: String,
    /// Word box `[left, top, width, height]` on the page image.
    pub bbox: [i32; 4],
    /// Path of the line crop (full-width strip containing the word), when crops were generated.
    pub line_crop: Option<String>,
    /// Word box inside the line crop `[left, top, width, height]`.
    pub bbox_in_crop: [i32; 4],
    pub ocr_text: String,
    pub confidence: f32,
    pub reasons: Vec<String>,
    /// Full OCR verse text, so a reviewer sees the context.
    pub verse_text: String,
}

/// Vertical padding around the word box in a line crop (pixels).
pub const CROP_PAD: i32 = 28;

/// Page stem of a lowconf page label (`<stem>_grc` -> `<stem>`).
pub fn page_stem(label: &str) -> &str {
    label.strip_suffix("_grc").unwrap_or(label)
}

/// Build queue items from one book directory (`verses.jsonl`, `lowconf.jsonl`).
pub fn items_from_book(dir: &Path, work: &str) -> Result<Vec<QueueItem>> {
    let read = |name: &str| -> Result<String> {
        let p = dir.join(name);
        std::fs::read_to_string(&p).map_err(io_err(&p))
    };
    let verses: BTreeMap<(u32, u32), VerseRow> = read("verses.jsonl")?
        .lines()
        .filter_map(|l| serde_json::from_str::<VerseRow>(l).ok())
        .map(|v| ((v.chapter, v.verse), v))
        .collect();
    let mut items = Vec::new();
    for line in read("lowconf.jsonl")?.lines() {
        let Ok(w) = serde_json::from_str::<LowConfWord>(line) else {
            continue;
        };
        let text = verses
            .get(&(w.chapter, w.verse))
            .map(|v| v.text.clone())
            .unwrap_or_default();
        items.push(QueueItem {
            id: format!("{work}/{}:{}/{}", w.chapter, w.verse, w.word_index),
            work: work.to_string(),
            chapter: w.chapter,
            verse: w.verse,
            word_index: w.word_index,
            page_id: page_stem(&w.page).to_string(),
            bbox: w.bbox,
            line_crop: None,
            bbox_in_crop: [w.bbox[0], CROP_PAD, w.bbox[2], w.bbox[3]],
            ocr_text: w.text,
            confidence: w.conf,
            reasons: w.reasons,
            verse_text: text,
        });
    }
    Ok(items)
}

/// Cut one full-width line crop per item with a single `magick` call per page. `pre_dir` holds the
/// preprocessed page PNGs (`<page_id>.png`). Returns the number of crops written.
pub fn write_crops(items: &mut [QueueItem], pre_dir: &Path, crop_dir: &Path) -> Result<usize> {
    std::fs::create_dir_all(crop_dir).map_err(io_err(crop_dir))?;
    let mut by_page: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        by_page.entry(it.page_id.clone()).or_default().push(i);
    }
    let mut written = 0;
    for (page, idxs) in by_page {
        let png = pre_dir.join(format!("{page}.png"));
        if !png.exists() {
            continue;
        }
        for chunk in idxs.chunks(40) {
            let mut cmd = Command::new("magick");
            cmd.arg(&png);
            let mut files: Vec<(usize, PathBuf)> = Vec::new();
            for &i in chunk {
                let it = &items[i];
                let y = (it.bbox[1] - CROP_PAD).max(0);
                let h = it.bbox[3] + 2 * CROP_PAD;
                let name = crop_dir.join(format!(
                    "{}_{}_{}_{}.png",
                    page, it.bbox[1], it.bbox[0], it.word_index
                ));
                cmd.args(["(", "-clone", "0", "-crop"])
                    .arg(format!("x{h}+0+{y}"))
                    .args(["+repage", "-write"])
                    .arg(&name)
                    .args(["+delete", ")"]);
                files.push((i, name));
            }
            cmd.arg("null:");
            let ok = cmd
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                for (i, name) in files {
                    let it = &mut items[i];
                    it.bbox_in_crop = [
                        it.bbox[0],
                        it.bbox[1] - (it.bbox[1] - CROP_PAD).max(0),
                        it.bbox[2],
                        it.bbox[3],
                    ];
                    it.line_crop = Some(name.display().to_string());
                    written += 1;
                }
            }
        }
    }
    Ok(written)
}

/// Build the whole queue from a `books/` directory (one subdirectory per work). Lowest confidence first.
pub fn build_queue(
    books_dir: &Path,
    only: Option<&[String]>,
    max_conf: f32,
    limit: Option<usize>,
) -> Result<Vec<QueueItem>> {
    let mut items = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(books_dir)
        .map_err(io_err(books_dir))?
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().join("lowconf.jsonl").exists())
        .collect();
    dirs.sort_by_key(std::fs::DirEntry::file_name);
    for d in dirs {
        let work = d.file_name().to_string_lossy().into_owned();
        if only.is_some_and(|o| !o.contains(&work)) {
            continue;
        }
        items.extend(items_from_book(&d.path(), &work)?);
    }
    items.retain(|i| i.confidence <= max_conf || i.reasons.iter().any(|r| !r.starts_with("conf<")));
    items.sort_by(|a, b| {
        a.confidence
            .partial_cmp(&b.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if let Some(n) = limit {
        items.truncate(n);
    }
    Ok(items)
}

// ---------------------------------------------------------------- apply

/// What a correction does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Replace one word (`word_index` + `to`, optional `from` guard) or the whole verse (`text`).
    Edit,
    /// The reviewer read the verse against the image and it is right as it stands.
    Accept,
    /// Second independent human pass over a `proofread` verse.
    Verify,
}

/// One reviewed correction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub work: String,
    pub chapter: u32,
    pub verse: u32,
    #[serde(default)]
    pub sub: String,
    pub action: Action,
    #[serde(default)]
    pub word_index: Option<usize>,
    /// Expected current word (guards against stale queues).
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    /// Whole-verse replacement text.
    #[serde(default)]
    pub text: Option<String>,
    /// `human`, `human:<name>` or `model:<name>`.
    pub reviewer: String,
    /// RFC 3339 timestamp; filled in when absent.
    #[serde(default)]
    pub ts: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// Result of applying a batch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    pub applied: usize,
    pub rejected: Vec<(usize, String)>,
    /// Verses whose status changed: `(work, chapter, verse, from, to)`.
    pub status_changes: Vec<(String, u32, u32, String, String)>,
}

fn status_rank(s: &str) -> u8 {
    match s {
        "ocr" => 0,
        "auto-checked" => 1,
        "proofread" => 2,
        _ => 3,
    }
}

/// True for `human`, `human:<name>`, `model:<name>` (non-empty name).
pub fn reviewer_ok(r: &str) -> bool {
    r == "human"
        || r.strip_prefix("human:")
            .is_some_and(|n| !n.trim().is_empty())
        || r.strip_prefix("model:")
            .is_some_and(|n| !n.trim().is_empty())
}

fn is_model(r: &str) -> bool {
    r.starts_with("model:")
}

/// Current UTC time as RFC 3339 (`2026-11-26T20:15:00Z`), without a date crate.
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    rfc3339_from_secs(secs)
}

/// Civil date from epoch seconds (Howard Hinnant's algorithm).
pub fn rfc3339_from_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn apply_one(
    conn: &Connection,
    c: &Correction,
    now: &str,
) -> std::result::Result<Option<(String, String)>, String> {
    if !reviewer_ok(&c.reviewer) {
        return Err(format!(
            "invalid reviewer {:?} (use human, human:<name> or model:<name>)",
            c.reviewer
        ));
    }
    let unit: Option<i64> = conn
        .query_row(
            "SELECT id FROM units WHERE work = ?1 AND chapter = ?2 AND verse = ?3 AND sub = ?4",
            params![c.work, c.chapter, c.verse, c.sub],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let unit = unit.ok_or_else(|| format!("no unit {} {}:{}", c.work, c.chapter, c.verse))?;
    let (text, status): (String, String) = conn
        .query_row(
            "SELECT t.text, p.status FROM texts t JOIN swete_proof p
               ON p.witness_id = t.witness_id AND p.unit_id = t.unit_id
             WHERE t.witness_id = ?1 AND t.unit_id = ?2",
            params![WITNESS_ID, unit],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let model = is_model(&c.reviewer);
    let mut new_text = text.clone();
    let mut from_text = String::new();
    let mut to_text = String::new();
    let new_status: String = match c.action {
        Action::Verify => {
            if model {
                return Err("a model cannot verify a verse".into());
            }
            if status != "proofread" {
                return Err(format!("verify needs status proofread, verse is {status}"));
            }
            let first: Option<String> = conn
                .query_row(
                    "SELECT reviewer FROM proof_log WHERE witness_id = ?1 AND unit_id = ?2
                       AND status_after = 'proofread' ORDER BY id DESC LIMIT 1",
                    params![WITNESS_ID, unit],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if first.as_deref() == Some(c.reviewer.as_str()) {
                return Err("verification needs a different human than the proofreader".into());
            }
            "verified".into()
        }
        Action::Accept | Action::Edit => {
            if c.action == Action::Edit {
                if model && status_rank(&status) >= 2 {
                    return Err("a model cannot change text a human already proofread".into());
                }
                if let Some(full) = &c.text {
                    from_text = text.clone();
                    to_text = full.trim().to_string();
                    new_text = to_text.clone();
                } else {
                    let (Some(i), Some(to)) = (c.word_index, c.to.as_ref()) else {
                        return Err("edit needs word_index and to, or text".into());
                    };
                    let mut words: Vec<&str> = text.split(' ').collect();
                    let cur = *words
                        .get(i)
                        .ok_or_else(|| format!("word_index {i} out of range"))?;
                    if let Some(f) = &c.from {
                        if f != cur {
                            return Err(format!(
                                "stale correction: word {i} is {cur:?}, expected {f:?}"
                            ));
                        }
                    }
                    from_text = cur.to_string();
                    to_text = to.clone();
                    words[i] = to;
                    new_text = words.join(" ");
                }
            }
            // Status: a model moves ocr to auto-checked at most; a human proofreads.
            if model {
                if status_rank(&status) == 0 {
                    "auto-checked".into()
                } else {
                    status.clone()
                }
            } else if c.action == Action::Edit || status_rank(&status) < 2 {
                "proofread".into()
            } else {
                // A text change by a human also invalidates an earlier verification.
                status.clone()
            }
        }
    };
    conn.execute(
        "UPDATE texts SET text = ?1 WHERE witness_id = ?2 AND unit_id = ?3",
        params![new_text, WITNESS_ID, unit],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE swete_proof SET status = ?1 WHERE witness_id = ?2 AND unit_id = ?3",
        params![new_status, WITNESS_ID, unit],
    )
    .map_err(|e| e.to_string())?;
    let action = match c.action {
        Action::Edit => "edit",
        Action::Accept => "accept",
        Action::Verify => "verify",
    };
    conn.execute(
        "INSERT INTO proof_log (witness_id, unit_id, ts, reviewer, action, word_index, from_text, to_text,
                                status_before, status_after, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            WITNESS_ID,
            unit,
            c.ts.clone().unwrap_or_else(|| now.to_string()),
            c.reviewer,
            action,
            c.word_index.map(|i| i as i64),
            from_text,
            to_text,
            status,
            new_status,
            c.note
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok((new_status != status).then_some((status, new_status)))
}

/// Apply corrections to the database. Each correction is independent: a rejected one is reported and the
/// rest still apply. With `dry_run` nothing is committed.
pub fn apply_corrections(
    conn: &mut Connection,
    corrections: &[Correction],
    dry_run: bool,
) -> Result<ApplyReport> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS proof_log (id INTEGER PRIMARY KEY, witness_id TEXT NOT NULL, unit_id INTEGER NOT NULL,
           ts TEXT NOT NULL, reviewer TEXT NOT NULL, action TEXT NOT NULL, word_index INTEGER, from_text TEXT NOT NULL,
           to_text TEXT NOT NULL, status_before TEXT NOT NULL, status_after TEXT NOT NULL, note TEXT NOT NULL DEFAULT '');",
    )?;
    let now = now_rfc3339();
    let tx = conn.transaction()?;
    let mut report = ApplyReport::default();
    for (i, c) in corrections.iter().enumerate() {
        tx.execute_batch("SAVEPOINT one")?;
        match apply_one(&tx, c, &now) {
            Ok(change) => {
                tx.execute_batch("RELEASE one")?;
                report.applied += 1;
                if let Some((from, to)) = change {
                    report
                        .status_changes
                        .push((c.work.clone(), c.chapter, c.verse, from, to));
                }
            }
            Err(msg) => {
                tx.execute_batch("ROLLBACK TO one; RELEASE one")?;
                report.rejected.push((i, msg));
            }
        }
    }
    if dry_run {
        tx.rollback()?;
    } else {
        tx.commit()?;
    }
    Ok(report)
}
