//! Steam-style LAN model cache discovery & HTTP Range file sharing.
//!
//! When another Metanoia Desktop or Android instance is open on the same Wi-Fi LAN and
//! already has a GGUF model file on disk:
//! 1. The downloading peer broadcasts `METANOIA_CACHE? <instance_id> <filename>` over UDP `:8788`.
//! 2. Any OTHER peer (different `instance_id`) that has a non-empty `<models_dir>/<filename>`
//!    replies `METANOIA_CACHE_PORT <peer_id> 8789`.
//! 3. The downloader fetches Range chunks from `http://<peer-ip>:8789/models/<filename>`
//!    at local Wi-Fi speed (50-100 MB/s), still verifying the exact same SHA-256 hash,
//!    and falls back to HuggingFace seamlessly if no LAN peer answers or disconnects.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const LAN_DISCOVERY_PORT: u16 = 8788;
pub const LAN_HTTP_PORT: u16 = 8789;
const MAX_CONCURRENT_HTTP: usize = 8;

static SERVED_DIR: LazyLock<RwLock<Option<PathBuf>>> = LazyLock::new(|| RwLock::new(None));
static STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE_HTTP: AtomicUsize = AtomicUsize::new(0);

/// Per-process unique ID so UDP broadcasts never match our own local responder.
static INSTANCE_ID: LazyLock<String> = LazyLock::new(|| {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{:x}-{:x}", std::process::id(), nanos)
});

fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.chars().any(char::is_whitespace)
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
                STARTED.store(false, Ordering::SeqCst);
                return;
            };
            let my_id = INSTANCE_ID.as_str();
            let mut buf = [0u8; 512];
            while let Ok((n, src)) = sock.recv_from(&mut buf) {
                let msg = String::from_utf8_lossy(&buf[..n]);
                let Some(rest) = msg.trim().strip_prefix("METANOIA_CACHE? ") else {
                    continue;
                };
                let mut parts = rest.split_whitespace();
                let Some(sender_id) = parts.next() else {
                    continue;
                };
                let Some(file_name) = parts.next() else {
                    continue;
                };
                // Never answer our own broadcast probe.
                if sender_id == my_id || !is_safe_filename(file_name) {
                    continue;
                }
                let has_file = SERVED_DIR
                    .read()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|d| {
                            std::fs::metadata(d.join(file_name))
                                .is_ok_and(|m| m.is_file() && m.len() > 0)
                        })
                    })
                    .unwrap_or(false);
                if has_file {
                    let reply = format!("METANOIA_CACHE_PORT {my_id} {LAN_HTTP_PORT}");
                    let _ = sock.send_to(reply.as_bytes(), src);
                }
            }
        });

    // 2. HTTP Range file server on :8789 (bounded concurrency + read/write timeouts)
    let _ = std::thread::Builder::new()
        .name("metanoia-lan-http".into())
        .spawn(|| {
            let Ok(listener) = TcpListener::bind(("0.0.0.0", LAN_HTTP_PORT)) else {
                return;
            };
            for stream in listener.incoming().flatten() {
                if ACTIVE_HTTP.load(Ordering::SeqCst) >= MAX_CONCURRENT_HTTP {
                    drop(stream);
                    continue;
                }
                ACTIVE_HTTP.fetch_add(1, Ordering::SeqCst);
                let _ = std::thread::Builder::new()
                    .name("metanoia-lan-conn".into())
                    .spawn(move || {
                        serve_model_http(stream);
                        ACTIVE_HTTP.fetch_sub(1, Ordering::SeqCst);
                    });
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
    let my_id = INSTANCE_ID.as_str();
    let query = format!("METANOIA_CACHE? {my_id} {file_name}");
    // Fail fast when offline / no route to broadcast.
    sock.send_to(query.as_bytes(), ("255.255.255.255", LAN_DISCOVERY_PORT))
        .ok()?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50));
    let mut buf = [0u8; 256];
    loop {
        let rem = deadline.checked_duration_since(Instant::now())?;
        if rem.is_zero() {
            return None;
        }
        sock.set_read_timeout(Some(rem)).ok()?;
        let Ok((n, src)): std::io::Result<(usize, SocketAddr)> = sock.recv_from(&mut buf) else {
            return None;
        };
        let reply = String::from_utf8_lossy(&buf[..n]);
        let Some(rest) = reply.trim().strip_prefix("METANOIA_CACHE_PORT ") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(peer_id) = parts.next() else {
            continue;
        };
        if peer_id == my_id {
            continue;
        }
        let Some(port) = parts.next().and_then(|p| p.parse::<u16>().ok()) else {
            continue;
        };
        return Some(format!("http://{}:{port}/models/{file_name}", src.ip()));
    }
}

/// Parses an HTTP `Range: bytes=start-end` header. Returns `Ok(Some((start, end)))` for a valid
/// single range, `Ok(None)` if no Range header was supplied, or `Err(())` for invalid/unsatisfiable.
fn parse_byte_range(range_hdr: Option<&str>, total: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(hdr) = range_hdr else {
        return Ok(None);
    };
    let spec = hdr.trim().strip_prefix("bytes=").ok_or(())?;
    if spec.contains(',') {
        return Err(());
    }
    let (a, b) = spec.split_once('-').ok_or(())?;
    if a.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = b.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total.saturating_sub(suffix);
        return Ok(Some((start, total - 1)));
    }
    let start: u64 = a.parse().map_err(|_| ())?;
    if start >= total {
        return Err(());
    }
    let end = if b.is_empty() {
        total - 1
    } else {
        b.parse::<u64>().map_err(|_| ())?.min(total - 1)
    };
    if start > end {
        return Err(());
    }
    Ok(Some((start, end)))
}

fn serve_model_http(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    while buf.len() < 8192 {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    if buf.is_empty() {
        return;
    }
    let req = String::from_utf8_lossy(&buf);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut req_parts = first.split_whitespace();
    let method = req_parts.next().unwrap_or("");
    let path = req_parts.next().unwrap_or("");
    let head_only = method.eq_ignore_ascii_case("HEAD");
    if !method.eq_ignore_ascii_case("GET") && !head_only {
        let _ = stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n");
        return;
    }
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

    let _ = stream_file(&mut stream, &full_path, range_hdr.as_deref(), head_only);
}

fn stream_file(
    stream: &mut TcpStream,
    path: &Path,
    range_hdr: Option<&str>,
    head_only: bool,
) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let total = file.metadata()?.len();
    if total == 0 {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }
    let (start, end, partial) = match parse_byte_range(range_hdr, total) {
        Ok(Some((s, e))) => (s, e, true),
        Ok(None) => (0, total - 1, false),
        Err(()) => {
            stream.write_all(
                format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\n\r\n")
                    .as_bytes(),
            )?;
            return Ok(());
        }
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
    if head_only {
        return stream.flush();
    }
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
        assert!(!is_safe_filename("bad name.gguf"));
        assert!(is_safe_filename("qwen-talker-0.6b-base-Q4_K_M.gguf"));
    }

    #[test]
    fn parses_valid_and_rejects_malformed_ranges() {
        assert_eq!(parse_byte_range(None, 1000), Ok(None));
        assert_eq!(
            parse_byte_range(Some("bytes=0-99"), 1000),
            Ok(Some((0, 99)))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=500-"), 1000),
            Ok(Some((500, 999)))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=-100"), 1000),
            Ok(Some((900, 999)))
        );
        assert!(parse_byte_range(Some("bytes=0-10, 20-30"), 1000).is_err());
        assert!(parse_byte_range(Some("bytes=abc-def"), 1000).is_err());
        assert!(parse_byte_range(Some("bytes=1000-1050"), 1000).is_err());
    }
}
