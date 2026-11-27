//! Margin-strip re-OCR for Swete pages (`docs/SWETE_OCR.md`, section 4).
//!
//! Swete prints verse and chapter numerals in tiny old-style forms in the page margins; the full-page
//! OCR drops or garbles many of them. For each text line we crop the margin strips beside it (columns
//! detected from word-box geometry, see [`crate::swete::page_geometry`]), upscale them and run a
//! single-line tesseract pass, optionally with a character whitelist. The readings go to a
//! `<stem>_margin.tsv` sidecar that [`crate::swete::post_process`] merges.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::error::{io_err, Result};
use crate::swete::{body_line_centres, page_geometry, MarginReading, OcrPage};

/// Whitelist for digit-focused reads: digits, the roman capitals, and the old-style `ι`/`ο`/`τ` forms.
pub const DIGIT_WHITELIST: &str = "0123456789IVXLιοτΙΟ";

/// One strip to cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strip {
    pub right_side: bool,
    pub cy: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Strips for one page: left and right margin column beside every body line.
pub fn plan_strips(page: &OcrPage) -> Vec<Strip> {
    let geom = page_geometry(page);
    let pitch = geom.pitch.clamp(30, 120);
    let h = pitch * 3 / 5;
    let reach = page.width * 9 / 100;
    let left_x = (geom.left_zone_right - reach).max(0);
    let left_w = geom.left_zone_right - left_x;
    let right_x = geom.right_zone_left;
    let right_w = (reach).min(page.width - right_x);
    let mut out = Vec::new();
    for cy in body_line_centres(page) {
        let y = (cy - h / 2).max(0);
        if left_w > 10 {
            out.push(Strip {
                right_side: false,
                cy,
                x: left_x,
                y,
                w: left_w,
                h,
            });
        }
        if right_w > 10 {
            out.push(Strip {
                right_side: true,
                cy,
                x: right_x,
                y,
                w: right_w,
                h,
            });
        }
    }
    out
}

/// Serialise readings as TSV (`side cy conf text`).
pub fn readings_to_tsv(r: &[MarginReading]) -> String {
    let mut s = String::from("side\tcy\tconf\ttext\n");
    for m in r {
        let _ = writeln!(
            s,
            "{}\t{}\t{:.1}\t{}",
            if m.right_side { "R" } else { "L" },
            m.cy,
            m.conf,
            m.text.replace(['\t', '\n'], " ")
        );
    }
    s
}

/// Parse the sidecar written by [`readings_to_tsv`].
pub fn parse_readings_tsv(input: &str) -> Vec<MarginReading> {
    input
        .lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<&str> = l.splitn(4, '\t').collect();
            if c.len() < 4 {
                return None;
            }
            Some(MarginReading {
                right_side: c[0] == "R",
                cy: c[1].parse().ok()?,
                conf: c[2].parse().ok()?,
                text: c[3].trim().to_string(),
            })
        })
        .collect()
}

/// Parse a tesseract TSV of an image list: words grouped by `page_num` (1-based image index).
pub fn parse_list_tsv(input: &str, n_images: usize) -> Vec<(String, f32)> {
    let mut texts: Vec<Vec<(String, f32)>> = vec![Vec::new(); n_images];
    for row in input.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" {
            continue;
        }
        let (Ok(pn), Ok(conf)) = (c[1].parse::<usize>(), c[10].parse::<f32>()) else {
            continue;
        };
        let t = c[11].trim();
        if pn >= 1 && pn <= n_images && !t.is_empty() {
            texts[pn - 1].push((t.to_string(), conf));
        }
    }
    texts
        .into_iter()
        .map(|w| {
            if w.is_empty() {
                return (String::new(), 0.0);
            }
            let conf = w.iter().map(|x| x.1).sum::<f32>() / w.len() as f32;
            (
                w.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(" "),
                conf,
            )
        })
        .collect()
}

fn ok(cmd: &mut Command) -> bool {
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Margin pass options.
#[derive(Debug, Clone)]
pub struct MarginOptions {
    pub tessdata: PathBuf,
    /// Tesseract page segmentation mode for the strips (7 = single line, 8 = single word).
    pub psm: u32,
    pub whitelist: Option<String>,
    /// Extra `(psm, whitelist)` passes whose readings are added to the sidecar (several readings per line).
    pub extra: Vec<(u32, Option<String>)>,
}

/// Cut and read the margin strips of one page. `png` is the preprocessed page image.
pub fn margin_ocr_page(
    png: &Path,
    page: &OcrPage,
    tmp: &Path,
    opts: &MarginOptions,
) -> Result<Vec<MarginReading>> {
    let strips = plan_strips(page);
    if strips.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(tmp).map_err(io_err(tmp))?;
    let mut cmd = Command::new("magick");
    cmd.arg(png);
    let mut list = String::new();
    for (i, s) in strips.iter().enumerate() {
        let file = tmp.join(format!("s_{i:03}.png"));
        cmd.args(["(", "-clone", "0", "-crop"])
            .arg(format!("{}x{}+{}+{}", s.w, s.h, s.x, s.y))
            .args([
                "+repage",
                "-resize",
                "300%",
                "-bordercolor",
                "white",
                "-border",
                "20",
                "-write",
            ])
            .arg(&file)
            .args(["+delete", ")"]);
        let _ = writeln!(list, "{}", file.display());
    }
    cmd.arg("null:");
    if !ok(&mut cmd) {
        return Err(crate::error::ContentError::FileNotFound(format!(
            "magick strip cut failed for {}",
            png.display()
        )));
    }
    let list_path = tmp.join("list.txt");
    fs::write(&list_path, list).map_err(io_err(&list_path))?;
    let mut passes: Vec<(u32, Option<String>)> = vec![(opts.psm, opts.whitelist.clone())];
    passes.extend(opts.extra.iter().cloned());
    let mut out = Vec::new();
    for (k, (psm, whitelist)) in passes.iter().enumerate() {
        let base = tmp.join(format!("out{k}"));
        let mut t = Command::new("tesseract");
        t.arg(&list_path)
            .arg(&base)
            .args(["-l", "grc", "--psm"])
            .arg(psm.to_string());
        if let Some(w) = whitelist {
            t.arg("-c").arg(format!("tessedit_char_whitelist={w}"));
        }
        t.arg("tsv")
            .env("TESSDATA_PREFIX", &opts.tessdata)
            .env("OMP_THREAD_LIMIT", "1");
        let _ = ok(&mut t);
        let tsv = fs::read_to_string(base.with_extension("tsv")).unwrap_or_default();
        let reads = parse_list_tsv(&tsv, strips.len());
        out.extend(
            strips
                .iter()
                .zip(reads)
                .filter(|(_, (t, _))| !t.is_empty())
                .map(|(s, (text, conf))| MarginReading {
                    right_side: s.right_side,
                    cy: s.cy,
                    text,
                    // Whitelisted passes report unreliable confidences; give them a neutral value.
                    conf: if whitelist.is_some() {
                        conf.max(55.0)
                    } else {
                        conf
                    },
                }),
        );
    }
    let _ = fs::remove_dir_all(tmp);
    Ok(out)
}

/// Run the margin pass over leaves `first..=last` of a work dir (resumable; writes `ocr/<stem>_margin.tsv`).
pub fn run_margin_pass(
    work_dir: &Path,
    scan_id: &str,
    first: u32,
    last: u32,
    jobs: usize,
    opts: &MarginOptions,
) -> Result<usize> {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for w in 0..jobs.max(1) {
            let (next, done) = (&next, &done);
            sc.spawn(move || loop {
                let leaf = first + next.fetch_add(1, Ordering::SeqCst) as u32;
                if leaf > last {
                    return;
                }
                let stem = crate::swete_run::leaf_stem(scan_id, leaf);
                let tsv = work_dir.join("ocr").join(format!("{stem}_grc.tsv"));
                let out = work_dir.join("ocr").join(format!("{stem}_margin.tsv"));
                let png = work_dir.join("pre").join(format!("{stem}.png"));
                if out.exists() || !tsv.exists() || !png.exists() {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&tsv) else {
                    continue;
                };
                let Ok(page) = crate::swete::parse_tsv(&stem, &text) else {
                    continue;
                };
                let tmp = work_dir.join("mtmp").join(format!("{stem}_{w}"));
                if let Ok(r) = margin_ocr_page(&png, &page, &tmp, opts) {
                    let part = out.with_extension("part");
                    if fs::write(&part, readings_to_tsv(&r)).is_ok() {
                        let _ = fs::rename(&part, &out);
                        done.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    Ok(done.load(Ordering::SeqCst))
}
