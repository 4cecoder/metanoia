//! Resumable, sha256-verified one-time model downloads (pure Rust; any [`HttpClient`]).
//!
//! A file is fetched in `Range` chunks into `<name>.part`; an interrupted download resumes from
//! the part file's length. Once complete the whole file is hashed and atomically renamed to its
//! final name; a hash mismatch deletes the part file so the next attempt starts clean.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use mediagrab::download::HttpClient;
use sha2::{Digest, Sha256};

/// One file of a downloadable model, pinned by size and sha256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// Download failures.
#[derive(Debug, thiserror::Error)]
pub enum ModelDownloadError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("network: {0}")]
    Network(String),
    #[error("{name}: checksum mismatch (expected {expected}, got {actual})")]
    Checksum {
        name: String,
        expected: String,
        actual: String,
    },
}

/// Bytes requested per `Range` GET.
const CHUNK: u64 = 4 * 1024 * 1024;
const RETRIES: usize = 3;

/// Final on-disk path of `file` inside `dir`.
pub fn model_path(dir: &Path, file: &ModelFile) -> PathBuf {
    dir.join(file.name)
}

/// `true` when `file` is fully present (size check only; hashing happens at download time).
pub fn is_present(dir: &Path, file: &ModelFile) -> bool {
    fs::metadata(model_path(dir, file)).is_ok_and(|m| m.len() == file.size)
}

/// SHA-256 of the file at `path` as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Ensures `file` exists in `dir`, downloading (and resuming) as needed.
///
/// `progress(done, total)` is called after every chunk. Returns the final path.
pub fn ensure_model_file<H: HttpClient>(
    http: &H,
    dir: &Path,
    file: &ModelFile,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, ModelDownloadError> {
    fs::create_dir_all(dir)?;
    let dest = model_path(dir, file);
    if is_present(dir, file) {
        progress(file.size, file.size);
        return Ok(dest);
    }
    let part = dir.join(format!("{}.part", file.name));
    let mut have = fs::metadata(&part).map_or(0, |m| m.len());
    if have > file.size {
        fs::remove_file(&part)?;
        have = 0;
    }
    let mut out = OpenOptions::new().create(true).append(true).open(&part)?;
    progress(have, file.size);
    while have < file.size {
        let end = (have + CHUNK - 1).min(file.size - 1);
        let headers = [("Range".to_string(), format!("bytes={have}-{end}"))];
        let body = fetch(http, file.url, &headers)?;
        if body.is_empty() {
            return Err(ModelDownloadError::Network(format!(
                "{}: empty response at byte {have}",
                file.name
            )));
        }
        let want = (end - have + 1) as usize;
        // A server that ignores Range returns the whole file with 200; only accept it from 0.
        let slice = if body.len() > want && have == 0 {
            &body[..file.size.min(body.len() as u64) as usize]
        } else {
            &body[..body.len().min(want)]
        };
        out.write_all(slice)?;
        have += slice.len() as u64;
        progress(have, file.size);
    }
    out.flush()?;
    drop(out);

    let actual = sha256_file(&part)?;
    if actual != file.sha256 {
        let _ = fs::remove_file(&part);
        return Err(ModelDownloadError::Checksum {
            name: file.name.to_string(),
            expected: file.sha256.to_string(),
            actual,
        });
    }
    fs::rename(&part, &dest)?;
    Ok(dest)
}

fn fetch<H: HttpClient>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<Vec<u8>, ModelDownloadError> {
    let mut last = String::new();
    for _ in 0..=RETRIES {
        match http.get(url, headers) {
            Ok(r) if r.status == 200 || r.status == 206 => return Ok(r.body),
            Ok(r) => last = format!("HTTP {}", r.status),
            Err(e) => last = e.to_string(),
        }
    }
    Err(ModelDownloadError::Network(last))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use mediagrab::download::HttpResponse;
    use mediagrab::error::GrabError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RangeHttp {
        data: Vec<u8>,
        gets: AtomicUsize,
        fail_first: AtomicUsize,
    }

    impl HttpClient for RangeHttp {
        fn get(
            &self,
            _url: &str,
            headers: &[(String, String)],
        ) -> mediagrab::error::Result<HttpResponse> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            if self.fail_first.load(Ordering::SeqCst) > 0 {
                self.fail_first.fetch_sub(1, Ordering::SeqCst);
                return Err(GrabError::Network("flaky".into()));
            }
            let range = headers.iter().find(|(k, _)| k == "Range").unwrap();
            let spec = range.1.strip_prefix("bytes=").unwrap();
            let (s, e) = spec.split_once('-').unwrap();
            let s: usize = s.parse().unwrap();
            let e: usize = e.parse::<usize>().unwrap().min(self.data.len() - 1);
            Ok(HttpResponse {
                status: 206,
                content_type: None,
                content_length: None,
                content_range_total: Some(self.data.len() as u64),
                body: self.data[s..=e].to_vec(),
            })
        }

        fn post_json(
            &self,
            _: &str,
            _: &[(String, String)],
            _: &str,
        ) -> mediagrab::error::Result<String> {
            Err(GrabError::Network("unused".into()))
        }
    }

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn spec(data: &[u8]) -> ModelFile {
        ModelFile {
            name: "m.bin",
            url: "https://example.invalid/m.bin",
            sha256: leak(hex::encode(Sha256::digest(data))),
            size: data.len() as u64,
        }
    }

    fn payload(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn downloads_in_chunks_verifies_and_reports_progress() {
        let data = payload(CHUNK as usize * 2 + 123);
        let dir = tempfile::tempdir().unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let mut seen = Vec::new();
        let path = ensure_model_file(&http, dir.path(), &spec(&data), &mut |d, t| {
            seen.push((d, t))
        })
        .unwrap();
        assert_eq!(fs::read(path).unwrap(), data);
        assert_eq!(http.gets.load(Ordering::SeqCst), 3);
        assert_eq!(seen.first(), Some(&(0, data.len() as u64)));
        assert_eq!(seen.last(), Some(&(data.len() as u64, data.len() as u64)));
        assert!(!dir.path().join("m.bin.part").exists());
    }

    #[test]
    fn present_file_is_not_refetched() {
        let data = payload(1000);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin"), &data).unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn resumes_from_part_file() {
        let data = payload(CHUNK as usize + 500);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin.part"), &data[..CHUNK as usize]).unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let path = ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(path).unwrap(), data);
    }

    #[test]
    fn retries_transient_errors() {
        let data = payload(100);
        let dir = tempfile::tempdir().unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 2.into(),
        };
        ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
    }

    #[test]
    fn corrupt_download_is_rejected_and_part_removed() {
        let data = payload(100);
        let dir = tempfile::tempdir().unwrap();
        let mut bad = data.clone();
        bad[50] ^= 0xFF;
        let http = RangeHttp {
            data: bad,
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let err = ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap_err();
        assert!(matches!(err, ModelDownloadError::Checksum { .. }));
        assert!(!dir.path().join("m.bin.part").exists());
        assert!(!dir.path().join("m.bin").exists());
    }
}
