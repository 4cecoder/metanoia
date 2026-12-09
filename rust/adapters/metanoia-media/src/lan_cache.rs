//! Steam-style LAN model cache discovery & HTTP Range file sharing.
//!
//! When another Metanoia Desktop or Android instance is open on the same Wi-Fi LAN and
//! already has a GGUF model file on disk:
//! 1. The downloading peer broadcasts `METANOIA_CACHE? <filename>` over UDP `:8788`.
//! 2. Any peer that has `<models_dir>/<filename>` replies `METANOIA_CACHE_PORT 8789`.
//! 3. The downloader fetches Range chunks from `http://<peer-ip>:8789/models/<filename>`
//!    at local Wi-Fi speed (50-100 MB/s), still verifying the exact same SHA-256 hash,
//!    and falls back to HuggingFace seamlessly if no LAN peer answers or disconnects.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::Duration;

pub const LAN_DISCOVERY_PORT: u16 = 8788;
pub const LAN_HTTP_PORT: u16 = 8789;

static SERVED_DIR: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(|| RwLock::new(None));
static STARTED: AtomicBool = AtomicBool::new(false);

fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name.len() <= 160
}

/// Starts the LAN model cache responder (UDP `:8788`) + HTTP Range file server (`:8789`)
/// once per process. Calling again updates the served `models_dir`.
pub fn start_lan_cache_server(models_dir: PathBuf) {
    if let Ok(mut slot) = SERVED_DIR.write() {
        *slot = Some(models_dir);
    }
    if STARTED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    // 1. UDP discovery responder on :8788
    let _ = std::thread::Builder::new()
        .name("metanoia-lan-udp".into())
        .spawn(|| {
            let Ok(sock) = UdpSocket::bind(("0.0.0.0", LAN_DISCOVERY_PORT)) else {
                return;
            };
            let mut buf = [0u8; 512];
            while let Ok((n, src)) = sock.recv_from(&mut buf) {
                let msg = String::from_utf8_lossy(&buf[..n]);
                let Some(file_name) = msg.trim().strip_prefix("METANOIA_CACHE? ") else {
                    continue;
                };
                if !is_safe_filename(file_name) {
                    continue;
                }
                let has_file = SERVED_DIR
                    .read()
                    .ok()
                    .and_then(|g| g.as_ref().map(|d| d.join(file_name).is_file()))
                    .unwrap_or(false);
                if has_file {
                    let reply = format!("METANOIA_CACHE_PORT {LAN_HTTP_PORT}");
                    let _ = sock.send_to(reply.as_bytes(), src);
                }
            }
        });

    // 2. HTTP Range file server on :8789
    let _ = std::thread::Builder::new()
        .name("metanoia-lan-http".into())
        .spawn(|| {
            let Ok(listener) = TcpListener::bind(("0.0.0.0", LAN_HTTP_PORT)) else {
                return;
            };
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || serve_model_http(stream));
            }
        });
}

/// Broadcasts a quick UDP discovery probe on the LAN to see if another Metanoia device
/// already has `file_name` cached. Returns `Some("http://<ip>:<port>/models/<file_name>")`.
pub fn discover_lan_peer_url(file_name: &str, timeout_ms: u64) -> Option<String> {
    if !is_safe_filename(file_name) {
        return None;
    }
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    sock.set_broadcast(true).ok()?;
    sock.set_read_timeout(Some(Duration::from_millis(timeout_ms.max(50))))
        .ok()?;
    let query = format!("METANOIA_CACHE? {file_name}");
    let _ = sock.send_to(query.as_bytes(), ("255.255.255.255", LAN_DISCOVERY_PORT));

    let mut buf = [0u8; 256];
    let (n, src): (usize, SocketAddr) = sock.recv_from(&mut buf).ok()?;
    let reply = String::from_utf8_lossy(&buf[..n]);
    let port: u16 = reply
        .trim()
        .strip_prefix("METANOIA_CACHE_PORT ")?
        .parse()
        .ok()?;
    Some(format!("http://{}:{port}/models/{file_name}", src.ip()))
}

fn serve_model_http(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("");
    let Some(file_name) = path.strip_prefix("/models/") else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        return;
    };
    if !is_safe_filename(file_name) {
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        return;
    }
    let Some(full_path) = SERVED_DIR
        .read()
        .ok()
        .and_then(|g| g.as_ref().map(|d| d.join(file_name)))
        .filter(|p| p.is_file())
    else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        return;
    };

    let range_hdr = lines.find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("range") {
            Some(v.trim().to_owned())
        } else {
            None
        }
    });

    let _ = stream_file(&mut stream, &full_path, range_hdr.as_deref());
}

fn stream_file(
    stream: &mut TcpStream,
    path: &Path,
    range_hdr: Option<&str>,
) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    if total == 0 {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }
    let (start, end, partial) = if let Some(r) = range_hdr.and_then(|h| h.strip_prefix("bytes=")) {
        let (a, b) = r.split_once('-').unwrap_or(("0", ""));
        let s: u64 = a.parse().unwrap_or(0);
        let e: u64 = if b.is_empty() {
            total - 1
        } else {
            b.parse().unwrap_or(total - 1).min(total - 1)
        };
        if s >= total || s > e {
            stream.write_all(
                format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\n\r\n")
                    .as_bytes(),
            )?;
            return Ok(());
        }
        (s, e, true)
    } else {
        (0, total - 1, false)
    };

    let len = end - start + 1;
    let header = if partial {
        format!(
            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        )
    };
    stream.write_all(header.as_bytes())?;
    file.seek(SeekFrom::Start(start))?;

    let mut remaining = len;
    let mut chunk = vec![0u8; 256 * 1024];
    while remaining > 0 {
        let to_read = (remaining as usize).min(chunk.len());
        let read = file.read(&mut chunk[..to_read])?;
        if read == 0 {
            break;
        }
        stream.write_all(&chunk[..read])?;
        remaining -= read as u64;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_filenames() {
        assert!(!is_safe_filename(""));
        assert!(!is_safe_filename("../secret.gguf"));
        assert!(!is_safe_filename("sub/model.gguf"));
        assert!(is_safe_filename("qwen-talker-0.6b-base-Q4_K_M.gguf"));
    }
}
