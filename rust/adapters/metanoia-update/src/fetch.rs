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
    #[error("invalid download range or size")]
    InvalidRange,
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

pub(crate) fn github_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() < 8
            && crate::plan::is_trusted_url(attempt.url().as_str(), false)
        {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

fn client() -> Result<reqwest::blocking::Client, FetchError> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // Idle timeout per read; no overall cap so big files finish.
        .timeout(Duration::from_secs(60))
        .redirect(github_redirects())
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
    download_sized(url, part, limits, 0, progress)
}

fn range_total(header: &str, existing: u64, length: Option<u64>) -> Option<u64> {
    let (range, total) = header.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let total = total.parse::<u64>().ok()?;
    (existing > 0
        && start.parse::<u64>().ok()? == existing
        && existing < total
        && end.parse::<u64>().ok()? == total - 1
        && length.is_none_or(|n| n == total - existing))
    .then_some(total)
}

pub(crate) fn download_sized(
    url: &str,
    part: &Path,
    limits: Limits,
    size: u64,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), FetchError> {
    let existing = match std::fs::metadata(part) {
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    let mut req = client()?
        .get(url)
        .header("Accept", "application/octet-stream")
        .header("Accept-Encoding", "identity");
    if existing > 0 {
        req = req.header("Range", format!("bytes={existing}-"));
    }
    let mut resp = req.send().map_err(|e| FetchError::Net(e.to_string()))?;
    let status = resp.status().as_u16();
    let (mut done, total) = match status {
        206 => {
            let total = resp
                .headers()
                .get("Content-Range")
                .and_then(|h| h.to_str().ok())
                .and_then(|h| range_total(h, existing, resp.content_length()))
                .ok_or(FetchError::InvalidRange)?;
            (existing, total)
        }
        200 => (0, resp.content_length().unwrap_or(size)),
        416 if existing > 0 && (size == 0 || existing == size) => {
            // Caller must still verify the local file.
            progress(existing, existing);
            return Ok(());
        }
        416 => return Err(FetchError::InvalidRange),
        other => return Err(FetchError::Status(other)),
    };
    if size != 0 && total != size {
        return Err(FetchError::InvalidRange);
    }
    let mut file = if done == 0 {
        File::create(part)?
    } else {
        OpenOptions::new().append(true).open(part)?
    };
    if size > 0 {
        progress(done, total);
    }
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
        if total > 0 && n as u64 > total - done {
            return Err(FetchError::InvalidRange);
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
    if total != 0 && done != total {
        return Err(FetchError::Net("incomplete response".into()));
    }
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
    match download(url, part, limits, progress).and_then(|()| verify(part, expected)) {
        Ok(()) => Ok(()),
        Err(FetchError::Checksum { .. } | FetchError::InvalidRange) => {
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
