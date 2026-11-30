//! Resumable, rate-limitable downloads with SHA-256 verification. Blocking; run off the UI thread.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("network: {0}")]
    Net(String),
    #[error("HTTP {0}")]
    Status(u16),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("checksum mismatch (expected {expected}, got {actual})")]
    Checksum { expected: String, actual: String },
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Limits {
    /// Cap in bytes per second (None = as fast as the link allows).
    pub bytes_per_sec: Option<u64>,
}

fn client() -> Result<reqwest::blocking::Client, FetchError> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // Idle timeout per read; no overall cap so big files finish.
        .timeout(None)
        .no_proxy()
        .user_agent("metanoia-update")
        .build()
        .map_err(|e| FetchError::Net(e.to_string()))
}

/// GETs a small text body (checksum files).
pub fn get_text(url: &str) -> Result<String, FetchError> {
    let r = client()?
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|e| FetchError::Net(e.to_string()))?;
    if !r.status().is_success() {
        return Err(FetchError::Status(r.status().as_u16()));
    }
    r.text().map_err(|e| FetchError::Net(e.to_string()))
}

/// Downloads `url` into `part`, resuming from its current length. `progress(done, total)` is
/// called per chunk (`total` 0 when unknown). On return `part` holds the full body.
pub fn download(
    url: &str,
    part: &Path,
    limits: Limits,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), FetchError> {
    let existing = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut req = client()?.get(url);
    if existing > 0 {
        req = req.header("Range", format!("bytes={existing}-"));
    }
    let mut resp = req.send().map_err(|e| FetchError::Net(e.to_string()))?;
    let status = resp.status().as_u16();
    let (mut file, mut done) = match status {
        206 => (OpenOptions::new().append(true).open(part)?, existing),
        200 => (File::create(part)?, 0), // server ignored Range: start over
        // Range not satisfiable: the part is already complete (or junk; the checksum decides).
        416 => {
            progress(existing, existing);
            return Ok(());
        }
        other => return Err(FetchError::Status(other)),
    };
    let total = resp.content_length().map_or(0, |n| n + done);
    let started = Instant::now();
    let session_start = done;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| FetchError::Net(e.to_string()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
        if let Some(rate) = limits.bytes_per_sec.filter(|r| *r > 0) {
            let due = Duration::from_secs_f64((done - session_start) as f64 / rate as f64);
            if let Some(wait) = due.checked_sub(started.elapsed()) {
                std::thread::sleep(wait);
            }
        }
    }
    file.flush()?;
    Ok(())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Checks `path` against `expected` (hex, any case).
pub fn verify(path: &Path, expected: &str) -> Result<(), FetchError> {
    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(FetchError::Checksum {
            expected: expected.to_ascii_lowercase(),
            actual,
        })
    }
}

/// Download + verify. A corrupt resumed part is discarded and fetched once more from scratch.
pub fn download_verified(
    url: &str,
    part: &Path,
    expected: &str,
    limits: Limits,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), FetchError> {
    download(url, part, limits, progress)?;
    match verify(part, expected) {
        Ok(()) => Ok(()),
        Err(FetchError::Checksum { .. }) => {
            let _ = std::fs::remove_file(part);
            download(url, part, limits, progress)?;
            let r = verify(part, expected);
            if r.is_err() {
                let _ = std::fs::remove_file(part);
            }
            r
        }
        Err(e) => Err(e),
    }
}
