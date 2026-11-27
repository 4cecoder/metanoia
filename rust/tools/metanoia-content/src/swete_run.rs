//! Orchestration of the Swete OCR run: per-leaf download from archive.org (polite rate limit, resume),
//! `sips`/`magick` preprocessing and `tesseract grc --psm 4`, with a bounded worker pool and a progress log.
//! See `docs/SWETE_OCR.md`. Everything here shells out to the same tools the docs describe; nothing is
//! pulled from any digital edition.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{io_err, Result};

/// The three scanned volumes: (volume number, archive.org identifier, leaf count).
pub const VOLUMES: [(u32, &str, u32); 3] = [
    (1, "oldtestamentingr01swetuoft", 868),
    (2, "oldtestamentingr02swetuoft", 904),
    (3, "theoldtestamenti03swetuoft", 936),
];

/// Archive identifier of a volume number.
pub fn volume_id(vol: u32) -> Option<&'static str> {
    VOLUMES.iter().find(|v| v.0 == vol).map(|v| v.1)
}

/// File stem of one leaf, e.g. `oldtestamentingr01swetuoft_0033`.
pub fn leaf_stem(scan_id: &str, leaf: u32) -> String {
    format!("{scan_id}_{leaf:04}")
}

/// Run configuration.
#[derive(Debug, Clone)]
pub struct RunConfig {
    pub scan_id: String,
    /// Directory holding `raw/`, `pre/`, `ocr/` (scratch).
    pub work_dir: PathBuf,
    pub tessdata: PathBuf,
    pub first: u32,
    pub last: u32,
    /// Parallel workers (each runs one tesseract with a single thread).
    pub jobs: usize,
    /// Minimum spacing between two archive.org requests (all workers together).
    pub delay_ms: u64,
    pub log: PathBuf,
}

/// Outcome counters of a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunStats {
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
}

struct Shared {
    cfg: RunConfig,
    next: AtomicUsize,
    done: AtomicUsize,
    skipped: AtomicUsize,
    failed: AtomicUsize,
    last_request: Mutex<Instant>,
    log: Mutex<fs::File>,
    started: Instant,
    total: usize,
}

impl Shared {
    fn log(&self, msg: &str) {
        let secs = chrono_free_stamp();
        if let Ok(mut f) = self.log.lock() {
            let _ = writeln!(f, "{secs} {msg}");
        }
    }

    fn throttle(&self) {
        let gap = Duration::from_millis(self.cfg.delay_ms);
        let wait = {
            let Ok(mut last) = self.last_request.lock() else {
                return;
            };
            let now = Instant::now();
            let at = (*last + gap).max(now);
            *last = at;
            at.saturating_duration_since(now)
        };
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}

/// Seconds since the epoch, as a cheap log timestamp without a date crate.
fn chrono_free_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{secs}")
}

fn tool_ok(cmd: &mut Command) -> bool {
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// True when the bytes start like a JPEG 2000 JP2 file.
pub fn looks_like_jp2(head: &[u8]) -> bool {
    head.len() >= 12 && head[4..8] == *b"jP  " || head.starts_with(&[0xFF, 0x4F, 0xFF, 0x51])
}

fn download_leaf(sh: &Shared, leaf: u32, dest: &Path) -> bool {
    let id = &sh.cfg.scan_id;
    let url =
        format!("https://archive.org/download/{id}/{id}_jp2.zip/{id}_jp2%2F{id}_{leaf:04}.jp2");
    for attempt in 1..=4u64 {
        sh.throttle();
        let tmp = dest.with_extension("part");
        let ok = tool_ok(
            Command::new("curl")
                .args([
                    "-sSL",
                    "--fail",
                    "--max-time",
                    "180",
                    "-A",
                    "metanoia-swete-ocr/1.0 (research; polite single-page fetches)",
                    "-o",
                ])
                .arg(&tmp)
                .arg(&url),
        );
        let good = ok
            && fs::read(&tmp)
                .map(|b| b.len() > 10_000 && looks_like_jp2(&b))
                .unwrap_or(false);
        if good && fs::rename(&tmp, dest).is_ok() {
            return true;
        }
        let _ = fs::remove_file(&tmp);
        std::thread::sleep(Duration::from_secs(5 * attempt));
    }
    false
}

/// Process one leaf end to end. Returns `Ok(true)` when work was done, `Ok(false)` when skipped.
fn process_leaf(sh: &Shared, leaf: u32) -> std::result::Result<bool, String> {
    let c = &sh.cfg;
    let stem = leaf_stem(&c.scan_id, leaf);
    let tsv = c.work_dir.join("ocr").join(format!("{stem}_grc.tsv"));
    if tsv.exists() {
        return Ok(false);
    }
    let pre = c.work_dir.join("pre").join(format!("{stem}.png"));
    if !pre.exists() {
        let raw = c.work_dir.join("raw").join(format!("{stem}.jp2"));
        let png = c.work_dir.join("raw").join(format!("{stem}.png"));
        if !download_leaf(sh, leaf, &raw) {
            return Err("download failed".into());
        }
        if !tool_ok(
            Command::new("sips")
                .args(["-s", "format", "png"])
                .arg(&raw)
                .arg("--out")
                .arg(&png),
        ) {
            return Err("sips failed".into());
        }
        let pre_tmp = pre.with_extension("tmp.png");
        if !tool_ok(
            Command::new("magick")
                .arg(&png)
                .args(["-colorspace", "Gray", "-normalize", "-level", "20%,80%"])
                .arg(&pre_tmp),
        ) {
            return Err("magick failed".into());
        }
        fs::rename(&pre_tmp, &pre).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&raw);
        let _ = fs::remove_file(&png);
    }
    let base = c.work_dir.join("ocr").join(format!("{stem}_grc.tmp"));
    let ok = tool_ok(
        Command::new("tesseract")
            .arg(&pre)
            .arg(&base)
            .args(["-l", "grc", "--psm", "4", "tsv"])
            .env("TESSDATA_PREFIX", &c.tessdata)
            .env("OMP_THREAD_LIMIT", "1"),
    );
    let out = base.with_extension("tmp.tsv");
    if !ok || !out.exists() {
        return Err("tesseract failed".into());
    }
    fs::rename(&out, &tsv).map_err(|e| e.to_string())?;
    Ok(true)
}

fn worker(sh: &Arc<Shared>) {
    loop {
        let i = sh.next.fetch_add(1, Ordering::SeqCst);
        let leaf = sh.cfg.first + i as u32;
        if leaf > sh.cfg.last {
            return;
        }
        let t0 = Instant::now();
        let res = process_leaf(sh, leaf);
        let (tag, counter) = match &res {
            Ok(true) => ("ok", &sh.done),
            Ok(false) => ("skip", &sh.skipped),
            Err(_) => ("FAIL", &sh.failed),
        };
        counter.fetch_add(1, Ordering::SeqCst);
        let finished = sh.done.load(Ordering::SeqCst)
            + sh.skipped.load(Ordering::SeqCst)
            + sh.failed.load(Ordering::SeqCst);
        let worked = sh.done.load(Ordering::SeqCst).max(1) as f64;
        let per = sh.started.elapsed().as_secs_f64() / worked;
        let remaining = sh.total.saturating_sub(finished) as f64;
        let eta_min = per * remaining / 60.0;
        let extra = res.as_ref().err().cloned().unwrap_or_default();
        sh.log(&format!(
            "{} leaf {leaf:04} {tag} {:.1}s [{finished}/{}] eta~{eta_min:.0}min {extra}",
            sh.cfg.scan_id,
            t0.elapsed().as_secs_f64(),
            sh.total
        ));
    }
}

/// Run the pool over leaves `first..=last` (resumable: finished leaves are skipped).
pub fn run(cfg: RunConfig) -> Result<RunStats> {
    for d in ["raw", "pre", "ocr"] {
        let p = cfg.work_dir.join(d);
        fs::create_dir_all(&p).map_err(io_err(&p))?;
    }
    if let Some(parent) = cfg.log.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&cfg.log)
        .map_err(io_err(&cfg.log))?;
    let total = (cfg.last.saturating_sub(cfg.first) + 1) as usize;
    let jobs = cfg.jobs.max(1);
    let sh = Arc::new(Shared {
        next: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        skipped: AtomicUsize::new(0),
        failed: AtomicUsize::new(0),
        last_request: Mutex::new(Instant::now()),
        log: Mutex::new(log),
        started: Instant::now(),
        total,
        cfg,
    });
    sh.log(&format!(
        "start {} leaves {}..={} jobs={} delay={}ms",
        sh.cfg.scan_id, sh.cfg.first, sh.cfg.last, jobs, sh.cfg.delay_ms
    ));
    let handles: Vec<_> = (0..jobs)
        .map(|_| {
            let sh = Arc::clone(&sh);
            std::thread::spawn(move || worker(&sh))
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    let stats = RunStats {
        done: sh.done.load(Ordering::SeqCst),
        skipped: sh.skipped.load(Ordering::SeqCst),
        failed: sh.failed.load(Ordering::SeqCst),
    };
    sh.log(&format!("finish {} {stats:?}", sh.cfg.scan_id));
    Ok(stats)
}
