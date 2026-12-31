//! Verified APK transfers. A retry keeps the same release, asset ID and digest.
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fetch::{self, FetchError};
use crate::{get, parse_release, plan, UpdateError, API_BASE, REPO};

/// Download exactly the release offered to the user, even if a newer one appears.
pub fn download_android_apk_for_tag(
    dir: &Path,
    tag: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    apk(dir, Some(tag), progress)
}

fn transient(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

fn valid_tag(tag: &str) -> bool {
    crate::parse_version(tag).is_some()
        && tag.len() <= 128
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))
}

fn retry_text(mut request: impl FnMut() -> Result<String, UpdateError>) -> Result<String, String> {
    for delay in [400, 1200] {
        match request() {
            Ok(body) => return Ok(body),
            Err(UpdateError::Transport(_)) => (),
            Err(UpdateError::Status(code)) if transient(code) => (),
            Err(e) => return Err(e.to_string()),
        }
        std::thread::sleep(Duration::from_millis(delay));
    }
    request().map_err(|e| e.to_string())
}

pub(super) fn apk(
    dir: &Path,
    tag: Option<&str>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    // Both JNI entry points share the staging file. Do not let overlapping
    // calls mutate bytes after verification or while another call is hashing.
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = match ACTIVE.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return Err("update already downloading".into()),
    };
    let endpoint = match tag {
        Some(t) if valid_tag(t) => format!("tags/{t}"),
        Some(_) => return Err("invalid release tag".into()),
        None => "latest".to_owned(),
    };
    let url = format!("{API_BASE}/repos/{REPO}/releases/{endpoint}");
    let body = retry_text(|| get(&url))?;
    let value: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let release = parse_release(&value).map_err(|e| e.to_string())?;
    if !valid_tag(&release.tag) || tag.is_some_and(|t| t != release.tag) {
        return Err("unexpected release tag".into());
    }
    let asset = plan::pick_asset(&release.assets, &release.tag, "android", "aarch64")
        .ok_or_else(|| format!("release {} has no Android APK", release.tag))?;
    let origin = format!("https://github.com/{REPO}/releases/download/");
    if !asset.url.starts_with(&origin) || asset.size == 0 {
        return Err("invalid APK URL or size".into());
    }
    let digest = match &asset.sha256 {
        Some(digest) => digest.clone(),
        None => {
            let sums = plan::sums_asset(&release.assets)
                .filter(|s| s.url.starts_with(&origin))
                .ok_or("no trusted checksum file")?;
            let text = retry_text(|| {
                fetch::get_text(&sums.url).map_err(|e| match e {
                    FetchError::Status(code) => UpdateError::Status(code),
                    other => UpdateError::Transport(other.to_string()),
                })
            })?;
            plan::parse_sums(&text)
                .remove(&asset.name)
                .ok_or("APK has no checksum")?
        }
    };
    // Construct the alternative from the exact numeric asset ID, never a mirror URL.
    let api = value["assets"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|a| a["browser_download_url"] == asset.url && a["name"] == asset.name)
        })
        .and_then(|a| a["id"].as_u64())
        .map(|id| format!("{API_BASE}/repos/{REPO}/releases/assets/{id}"));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    transfer(dir, asset, &digest, api.as_deref(), progress).map_err(|e| e.to_string())
}

fn transfer(
    dir: &Path,
    asset: &plan::Asset,
    digest: &str,
    api: Option<&str>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, FetchError> {
    let out = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));
    // Reuse an installer only after verifying its bytes against fresh release metadata.
    for file in [&out, &part] {
        if file.is_file() {
            let size = file.metadata()?.len();
            if file == &part && size < asset.size {
                continue;
            }
            if size == asset.size {
                progress(size, size);
                match fetch::verify(file, digest) {
                    Ok(()) => {
                        if file == &part {
                            std::fs::rename(file, &out)?;
                        }
                        return Ok(out.clone());
                    }
                    Err(FetchError::Checksum { .. }) => (),
                    Err(e) => return Err(e),
                }
            }
            std::fs::remove_file(file)?;
        }
    }
    let mut url = asset.url.as_str();
    let mut corrupt = false;
    for attempt in 0..4 {
        let result =
            fetch::download_sized(url, &part, fetch::Limits::default(), asset.size, progress)
                .and_then(|()| fetch::verify(&part, digest));
        let error = match result {
            Ok(()) => {
                std::fs::rename(&part, &out)?;
                return Ok(out);
            }
            Err(e) => e,
        };
        match error {
            FetchError::InvalidRange | FetchError::Checksum { .. } => {
                if part.exists() {
                    std::fs::remove_file(&part)?;
                }
                if corrupt {
                    return Err(error);
                }
                corrupt = true;
            }
            FetchError::Net(_) => (),
            FetchError::Status(code) if transient(code) => (),
            FetchError::Status(403 | 404) if url == asset.url && api.is_some() => (),
            _ => return Err(error),
        }
        if attempt == 3 {
            return Err(error);
        }
        if let Some(fallback) = api {
            url = if url == asset.url {
                fallback
            } else {
                &asset.url
            };
        }
        std::thread::sleep(Duration::from_millis(400 << attempt));
    }
    Err(FetchError::Net("download retries exhausted".into()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader, Write};

    fn mock(responses: Vec<&'static str>) -> (plan::Asset, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let asset = plan::Asset {
            name: "app.apk".to_owned(),
            url: format!("http://{}/browser", listener.local_addr().unwrap()),
            size: 6,
            sha256: None,
        };
        let worker = std::thread::spawn(move || {
            responses
                .into_iter()
                .map(|response| {
                    let (mut socket, _) = listener.accept().unwrap();
                    let request = BufReader::new(&socket)
                        .lines()
                        .map(Result::unwrap)
                        .take_while(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    write!(socket, "HTTP/1.1 {response}").unwrap();
                    request.to_lowercase()
                })
                .collect()
        });
        (asset, worker)
    }

    const OK: &str = "200 OK\r\nContent-Length: 6\r\n\r\nabcdef";

    fn digest() -> String {
        hex::encode(Sha256::digest(b"abcdef"))
    }

    #[test]
    fn resumes_interrupted_body_on_api_with_same_digest() {
        let (asset, server) = mock(vec![
            "200 OK\r\nContent-Length: 6\r\n\r\nabc",
            "206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\n\r\ndef",
        ]);
        let dir = tempfile::tempdir().unwrap();
        let mut ticks = Vec::new();
        let url = asset.url.replace("/browser", "/api");
        let path = transfer(dir.path(), &asset, &digest(), Some(&url), &mut |d, t| {
            ticks.push((d, t))
        })
        .unwrap();
        let requests = server.join().unwrap();
        assert!(requests[1].starts_with("get /api "));
        assert!(requests[1].contains("range: bytes=3-"));
        assert!(requests[1].contains("accept: application/octet-stream"));
        assert!(ticks.contains(&(3, 6)));
        assert_eq!(ticks.last(), Some(&(6, 6)));
        assert_eq!(std::fs::read(path).unwrap(), b"abcdef");
    }

    #[test]
    fn invalid_range_is_never_appended() {
        for response in [
            "206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 1-3/6\r\n\r\ndef",
            "416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n",
        ] {
            let (asset, server) = mock(vec![response, OK]);
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("app.apk.part"), b"abc").unwrap();
            transfer(dir.path(), &asset, &digest(), None, &mut |_, _| {}).unwrap();
            let requests = server.join().unwrap();
            assert!(requests[0].contains("range: bytes=3-"));
            assert!(!requests[1].contains("range:"));
        }
    }

    #[test]
    fn checks_cached_apk_and_part_before_reusing_and_retries_503() {
        let (asset, server) = mock(vec![
            "503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
            OK,
        ]);
        let dir = tempfile::tempdir().unwrap();
        for name in ["app.apk", "app.apk.part"] {
            std::fs::write(dir.path().join(name), b"broken").unwrap();
        }
        let path = transfer(dir.path(), &asset, &digest(), None, &mut |_, _| {}).unwrap();
        assert_eq!(server.join().unwrap().len(), 2);
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdef");
        assert_eq!(
            transfer(dir.path(), &asset, &digest(), None, &mut |_, _| {}).unwrap(),
            path
        );
    }

    #[test]
    fn corrupt_responses_never_reach_installer() {
        let (asset, server) = mock(vec![OK, OK]);
        let dir = tempfile::tempdir().unwrap();
        let result = transfer(dir.path(), &asset, "wrong", None, &mut |_, _| {});
        assert!(matches!(result, Err(FetchError::Checksum { .. })));
        assert_eq!(server.join().unwrap().len(), 2);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn repeated_outage_stops_after_four_attempts_and_keeps_partial_data() {
        let (asset, server) = mock(vec![
            "503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
            4
        ]);
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("app.apk.part");
        std::fs::write(&part, b"abc").unwrap();
        let result = transfer(dir.path(), &asset, &digest(), None, &mut |_, _| {});
        assert!(matches!(result, Err(FetchError::Status(503))));
        assert_eq!(server.join().unwrap().len(), 4);
        assert_eq!(std::fs::read(part).unwrap(), b"abc");
    }

    #[test]
    fn rejects_unsafe_tags() {
        assert!(valid_tag("v2026.12.31.5"));
        assert!(!valid_tag("2026.01-../../app.apk"));
        assert!(!valid_tag("2026.01-x?query"));
    }
}
