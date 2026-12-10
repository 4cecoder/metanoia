//! Bidirectional LAN + QR code voice sharing for Metanoia Desktop & Android.
//!
//! Supports two symmetric flows over local Wi-Fi (zero cloud, zero account):
//! - **Send (Show QR):** Starts an ephemeral HTTP endpoint serving a `.mvoice` ZIP bundle
//!   (WAV + transcript + optional 256x256 chibi PNG). Any phone or computer scans the QR
//!   (`metanoia://voice-pull?url=...&name=...`) to pull and auto-install the voice.
//! - **Receive (Show QR & Wait):** Starts an ephemeral HTTP inbox accepting a `.mvoice`
//!   POST upload. Any phone or computer scans the QR (`metanoia://voice-push?url=...`)
//!   and pushes its chosen voice straight into the receiver's `voices/` directory.

use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use qrcode::{Color, QrCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_WAV_BYTES: usize = 20 * 1024 * 1024;
const MAX_AVATAR_BYTES: usize = 4 * 1024 * 1024;
const MAX_BUNDLE_BYTES: usize = 25 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Metadata stored inside `voice.json` within a `.mvoice` bundle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceManifest {
    pub version: u32,
    pub name: String,
    pub transcript: String,
}

/// Information about a voice unpacked into the local `voices/` directory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReceivedVoice {
    pub name: String,
    pub slug: String,
    pub wav_path: PathBuf,
    pub transcript: String,
    pub avatar_path: Option<PathBuf>,
}

/// Pure-Rust QR code grid (row-major boolean matrix, `true` = dark module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrGrid {
    pub width: usize,
    pub modules: Vec<bool>,
}

impl QrGrid {
    /// Compact `'1'`/`'0'` string representation for JNI / JSON transport.
    pub fn bits_string(&self) -> String {
        self.modules
            .iter()
            .map(|&dark| if dark { '1' } else { '0' })
            .collect()
    }
}

/// Direction of an active local LAN share session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareMode {
    Send,
    Receive,
}

/// Live status of a running [`VoiceShareSession`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SessionStatus {
    Waiting,
    Completed {
        voice_name: String,
        transferred_bytes: usize,
        received: Option<ReceivedVoice>,
        transfers: u32,
    },
    Error {
        message: String,
    },
    Stopped,
}

/// Parsed intent from a scanned or pasted Metanoia share QR / URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareAction {
    Pull { url: String, name: Option<String> },
    Push { url: String },
}

/// Active ephemeral LAN HTTP server for either sending or receiving a voice.
#[derive(Debug)]
pub struct VoiceShareSession {
    mode: ShareMode,
    lan_ip: String,
    port: u16,
    url: String,
    qr_payload: String,
    qr_grid: QrGrid,
    voice_name: Option<String>,
    stop_flag: Arc<AtomicBool>,
    status: Arc<Mutex<SessionStatus>>,
    _worker: Option<JoinHandle<()>>,
}

impl VoiceShareSession {
    pub fn mode(&self) -> ShareMode {
        self.mode
    }

    pub fn lan_ip(&self) -> &str {
        &self.lan_ip
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn qr_payload(&self) -> &str {
        &self.qr_payload
    }

    pub fn qr_grid(&self) -> &QrGrid {
        &self.qr_grid
    }

    pub fn voice_name(&self) -> Option<&str> {
        self.voice_name.as_deref()
    }

    pub fn status(&self) -> SessionStatus {
        match self.status.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => SessionStatus::Error {
                message: "share status lock poisoned".to_string(),
            },
        }
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.status.lock() {
            if matches!(*guard, SessionStatus::Waiting) {
                *guard = SessionStatus::Stopped;
            }
        }
    }
}

impl Drop for VoiceShareSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

/// Normalize a voice display name into a safe filesystem slug (matching avatar/wav keys).
pub fn slugify_voice_name(name: &str) -> String {
    let mut slug: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else if c == ' ' || c == '-' || c == '_' {
                '_'
            } else {
                '\0'
            }
        })
        .filter(|&c| c != '\0')
        .collect();
    while slug.contains("__") {
        slug = slug.replace("__", "_");
    }
    slug.trim_matches('_').to_string()
}

/// Sanitize a voice display name for UI display and storage.
pub fn sanitize_display_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '\''))
        .take(48)
        .collect();
    cleaned.trim().to_string()
}

/// Detect the machine's primary LAN IPv4 address using a non-transmitting UDP route probe.
pub fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && !ip.is_unspecified() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Encode any string payload into a pure-Rust QR boolean module matrix.
pub fn qr_matrix(payload: &str) -> Result<QrGrid, String> {
    let code = QrCode::new(payload.as_bytes()).map_err(|e| format!("QR encode failed: {e}"))?;
    let width = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| c == Color::Dark)
        .collect();
    Ok(QrGrid { width, modules })
}

/// Pack a cloned voice (WAV + transcript + optional chibi PNG) into a `.mvoice` ZIP bundle.
pub fn pack_voice_bundle(
    name: &str,
    transcript: &str,
    wav_path: &Path,
    avatar_png_path: Option<&Path>,
) -> Result<Vec<u8>, String> {
    let display = sanitize_display_name(name);
    if display.is_empty() || slugify_voice_name(&display).is_empty() {
        return Err("voice name is empty or invalid".to_string());
    }
    let wav_bytes = std::fs::read(wav_path)
        .map_err(|e| format!("failed to read WAV {}: {e}", wav_path.display()))?;
    if wav_bytes.is_empty() {
        return Err("voice WAV file is empty".to_string());
    }
    if wav_bytes.len() > MAX_WAV_BYTES {
        return Err(format!(
            "voice WAV exceeds {} MB limit",
            MAX_WAV_BYTES / (1024 * 1024)
        ));
    }

    let manifest = VoiceManifest {
        version: 1,
        name: display,
        transcript: transcript.trim().to_string(),
    };
    let manifest_json =
        serde_json::to_vec_pretty(&manifest).map_err(|e| format!("manifest encode failed: {e}"))?;

    let mut out = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut out);
        let opts_deflate =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let opts_stored =
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        zip.start_file("voice.json", opts_deflate)
            .map_err(|e| format!("zip write voice.json failed: {e}"))?;
        zip.write_all(&manifest_json)
            .map_err(|e| format!("zip write voice.json body failed: {e}"))?;

        zip.start_file("ref.wav", opts_stored)
            .map_err(|e| format!("zip write ref.wav failed: {e}"))?;
        zip.write_all(&wav_bytes)
            .map_err(|e| format!("zip write ref.wav body failed: {e}"))?;

        if let Some(avatar_path) = avatar_png_path {
            if avatar_path.is_file() {
                if let Ok(png_bytes) = std::fs::read(avatar_path) {
                    if !png_bytes.is_empty() && png_bytes.len() <= MAX_AVATAR_BYTES {
                        zip.start_file("avatar.png", opts_stored)
                            .map_err(|e| format!("zip write avatar.png failed: {e}"))?;
                        zip.write_all(&png_bytes)
                            .map_err(|e| format!("zip write avatar.png body failed: {e}"))?;
                    }
                }
            }
        }

        zip.finish()
            .map_err(|e| format!("zip finish failed: {e}"))?;
    }
    Ok(out.into_inner())
}

/// Unpack and validate a `.mvoice` ZIP bundle into `voices_dir`.
pub fn unpack_voice_bundle(
    bundle_bytes: &[u8],
    voices_dir: &Path,
) -> Result<ReceivedVoice, String> {
    if bundle_bytes.is_empty() || bundle_bytes.len() > MAX_BUNDLE_BYTES {
        return Err("invalid .mvoice bundle size".to_string());
    }
    std::fs::create_dir_all(voices_dir).map_err(|e| format!("failed to create voices dir: {e}"))?;

    let mut archive = ZipArchive::new(Cursor::new(bundle_bytes))
        .map_err(|e| format!("invalid .mvoice zip: {e}"))?;

    // 1. Read voice.json
    let manifest: VoiceManifest = {
        let entry = archive
            .by_name("voice.json")
            .map_err(|e| format!("bundle missing voice.json: {e}"))?;
        let mut buf = Vec::new();
        entry
            .take(64 * 1024)
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed reading voice.json: {e}"))?;
        serde_json::from_slice(&buf).map_err(|e| format!("invalid voice.json: {e}"))?
    };

    let display = sanitize_display_name(&manifest.name);
    let slug = slugify_voice_name(&display);
    if display.is_empty() || slug.is_empty() {
        return Err("bundle voice name is empty or unsafe".to_string());
    }

    // 2. Read ref.wav
    let wav_bytes = {
        let entry = archive
            .by_name("ref.wav")
            .map_err(|e| format!("bundle missing ref.wav: {e}"))?;
        let mut buf = Vec::new();
        entry
            .take((MAX_WAV_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed reading ref.wav: {e}"))?;
        if buf.is_empty() || buf.len() > MAX_WAV_BYTES {
            return Err("bundle ref.wav has invalid size".to_string());
        }
        buf
    };

    let wav_path = voices_dir.join(format!("{slug}.wav"));
    atomic_write(&wav_path, &wav_bytes)?;

    // 3. Optional avatar.png
    let avatar_path = match archive.by_name("avatar.png") {
        Ok(entry) => {
            let mut buf = Vec::new();
            entry
                .take((MAX_AVATAR_BYTES + 1) as u64)
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed reading avatar.png: {e}"))?;
            if !buf.is_empty() && buf.len() <= MAX_AVATAR_BYTES {
                let path = voices_dir.join(format!("{slug}.png"));
                atomic_write(&path, &buf)?;
                Some(path)
            } else {
                None
            }
        }
        Err(_) => None,
    };

    Ok(ReceivedVoice {
        name: display,
        slug,
        wav_path,
        transcript: manifest.transcript.trim().to_string(),
        avatar_path,
    })
}

fn atomic_write(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = dest.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {} failed: {e}", tmp.display()))?;
    std::fs::rename(&tmp, dest).map_err(|e| format!("rename to {} failed: {e}", dest.display()))?;
    Ok(())
}

fn make_ephemeral_token(seed: &str, port: u16) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(port.to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    let digest = hex::encode(hasher.finalize());
    digest.chars().take(12).collect()
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Parse a scanned QR payload or pasted URL into a Pull or Push action.
pub fn parse_share_payload(raw: &str) -> Result<ShareAction, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("share link is empty".to_string());
    }
    if let Some(query) = s.strip_prefix("metanoia://voice-pull?") {
        let mut url = None;
        let mut name = None;
        for part in query.split('&') {
            if let Some((k, v)) = part.split_once('=') {
                match k {
                    "url" => url = Some(percent_decode(v)),
                    "name" => name = Some(percent_decode(v)),
                    _ => {}
                }
            }
        }
        let url = url.filter(|u| u.starts_with("http://")).ok_or_else(|| {
            "missing valid http:// url in metanoia://voice-pull payload".to_string()
        })?;
        return Ok(ShareAction::Pull { url, name });
    }
    if let Some(query) = s.strip_prefix("metanoia://voice-push?") {
        let mut url = None;
        for part in query.split('&') {
            if let Some((k, v)) = part.split_once('=') {
                if k == "url" {
                    url = Some(percent_decode(v));
                }
            }
        }
        let url = url.filter(|u| u.starts_with("http://")).ok_or_else(|| {
            "missing valid http:// url in metanoia://voice-push payload".to_string()
        })?;
        return Ok(ShareAction::Push { url });
    }
    if s.starts_with("http://") {
        if s.contains("/inbox/") {
            return Ok(ShareAction::Push { url: s.to_string() });
        }
        return Ok(ShareAction::Pull {
            url: s.to_string(),
            name: None,
        });
    }
    Err("unrecognized share link (expected metanoia://voice-pull, metanoia://voice-push, or http://)".to_string())
}

/// Start a **Sender** LAN session: packs the selected voice and serves it via HTTP + QR.
pub fn start_send_session(
    name: &str,
    transcript: &str,
    wav_path: &Path,
    avatar_png_path: Option<&Path>,
) -> Result<VoiceShareSession, String> {
    let display = sanitize_display_name(name);
    let bundle = Arc::new(pack_voice_bundle(
        &display,
        transcript,
        wav_path,
        avatar_png_path,
    )?);
    let listener =
        TcpListener::bind("0.0.0.0:0").map_err(|e| format!("failed to bind LAN socket: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to configure LAN socket: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("failed to read local port: {e}"))?
        .port();
    let lan_ip = detect_lan_ip();
    let token = make_ephemeral_token(&display, port);
    let expected_path = format!("/voice/{token}");
    let url = format!("http://{lan_ip}:{port}{expected_path}");
    let qr_payload = format!(
        "metanoia://voice-pull?url={}&name={}",
        percent_encode(&url),
        percent_encode(&display)
    );
    let qr_grid = qr_matrix(&qr_payload)?;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let status = Arc::new(Mutex::new(SessionStatus::Waiting));

    let worker_stop = Arc::clone(&stop_flag);
    let worker_status = Arc::clone(&status);
    let worker_bundle = Arc::clone(&bundle);
    let worker_name = display.clone();

    let handle = thread::spawn(move || {
        let mut transfers: u32 = 0;
        while !worker_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                    if handle_send_conn(&mut stream, &expected_path, &worker_name, &worker_bundle) {
                        transfers = transfers.saturating_add(1);
                        if let Ok(mut guard) = worker_status.lock() {
                            *guard = SessionStatus::Completed {
                                voice_name: worker_name.clone(),
                                transferred_bytes: worker_bundle.len(),
                                received: None,
                                transfers,
                            };
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(30));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });

    Ok(VoiceShareSession {
        mode: ShareMode::Send,
        lan_ip,
        port,
        url,
        qr_payload,
        qr_grid,
        voice_name: Some(display),
        stop_flag,
        status,
        _worker: Some(handle),
    })
}

/// Start a **Receiver** LAN session: listens on an ephemeral HTTP inbox and waits for a peer to push a voice.
pub fn start_receive_session(voices_dir: PathBuf) -> Result<VoiceShareSession, String> {
    std::fs::create_dir_all(&voices_dir)
        .map_err(|e| format!("failed to prepare voices dir: {e}"))?;
    let listener =
        TcpListener::bind("0.0.0.0:0").map_err(|e| format!("failed to bind LAN socket: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to configure LAN socket: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("failed to read local port: {e}"))?
        .port();
    let lan_ip = detect_lan_ip();
    let token = make_ephemeral_token("inbox", port);
    let expected_path = format!("/inbox/{token}");
    let url = format!("http://{lan_ip}:{port}{expected_path}");
    let qr_payload = format!("metanoia://voice-push?url={}", percent_encode(&url));
    let qr_grid = qr_matrix(&qr_payload)?;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let status = Arc::new(Mutex::new(SessionStatus::Waiting));

    let worker_stop = Arc::clone(&stop_flag);
    let worker_status = Arc::clone(&status);

    let handle = thread::spawn(move || {
        let mut transfers: u32 = 0;
        while !worker_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                    match handle_receive_conn(&mut stream, &expected_path, &voices_dir) {
                        Ok(Some((received, byte_len))) => {
                            transfers = transfers.saturating_add(1);
                            if let Ok(mut guard) = worker_status.lock() {
                                *guard = SessionStatus::Completed {
                                    voice_name: received.name.clone(),
                                    transferred_bytes: byte_len,
                                    received: Some(received),
                                    transfers,
                                };
                            }
                        }
                        Ok(None) => {}
                        Err(msg) => {
                            if let Ok(mut guard) = worker_status.lock() {
                                *guard = SessionStatus::Error { message: msg };
                            }
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(30));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });

    Ok(VoiceShareSession {
        mode: ShareMode::Receive,
        lan_ip,
        port,
        url,
        qr_payload,
        qr_grid,
        voice_name: None,
        stop_flag,
        status,
        _worker: Some(handle),
    })
}

fn read_http_head(stream: &mut TcpStream) -> Result<(String, Vec<u8>), String> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("http read failed: {e}"))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&buf) {
            let head = String::from_utf8_lossy(&buf[..pos]).to_string();
            let rest = buf[pos + 4..].to_vec();
            return Ok((head, rest));
        }
        if buf.len() > 16 * 1024 {
            return Err("HTTP header too large".to_string());
        }
    }
    Err("incomplete HTTP request".to_string())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(head: &str) -> Option<usize> {
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                return v.trim().parse::<usize>().ok();
            }
        }
    }
    None
}

fn handle_send_conn(
    stream: &mut TcpStream,
    expected_path: &str,
    voice_name: &str,
    bundle: &[u8],
) -> bool {
    let Ok((head, _)) = read_http_head(stream) else {
        return false;
    };
    let req_line = head.lines().next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    if method == "GET" && path == expected_path {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{}.mvoice\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            slugify_voice_name(voice_name),
            bundle.len()
        );
        if stream.write_all(header.as_bytes()).is_ok()
            && stream.write_all(bundle).is_ok()
            && stream.flush().is_ok()
        {
            return true;
        }
        return false;
    }

    if method == "GET" && path == "/" {
        let body = format!(
            "<html><body style='font-family:sans-serif;padding:24px'><h2>Metanoia Voice Share</h2><p>Voice: <b>{voice_name}</b></p><p><a href='{expected_path}'>Download .mvoice bundle</a></p></body></html>"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
        return false;
    }

    let _ = stream
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    false
}

fn handle_receive_conn(
    stream: &mut TcpStream,
    expected_path: &str,
    voices_dir: &Path,
) -> Result<Option<(ReceivedVoice, usize)>, String> {
    let (head, mut body) = read_http_head(stream)?;
    let req_line = head.lines().next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    if method != "POST" || path != expected_path {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return Ok(None);
    }

    let content_len = parse_content_length(&head)
        .ok_or_else(|| "upload missing Content-Length header".to_string())?;
    if content_len == 0 || content_len > MAX_BUNDLE_BYTES {
        let _ = stream.write_all(
            b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        return Err("upload size out of allowed bounds".to_string());
    }

    body.reserve(content_len.saturating_sub(body.len()));
    let mut chunk = [0u8; 8192];
    while body.len() < content_len {
        let remaining = content_len - body.len();
        let to_read = remaining.min(chunk.len());
        let n = stream
            .read(&mut chunk[..to_read])
            .map_err(|e| format!("failed reading uploaded voice body: {e}"))?;
        if n == 0 {
            return Err("peer disconnected before upload completed".to_string());
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);

    match unpack_voice_bundle(&body, voices_dir) {
        Ok(received) => {
            let json = serde_json::json!({
                "ok": true,
                "name": received.name,
                "slug": received.slug,
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                json.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            Ok(Some((received, content_len)))
        }
        Err(err) => {
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err}",
                err.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            Err(err)
        }
    }
}

fn split_http_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "only local http:// LAN URLs are supported".to_string())?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() {
        return Err("URL missing host".to_string());
    }
    let addr = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    };
    Ok((addr, path.to_string()))
}

/// Pull a `.mvoice` bundle from a LAN Sender URL and install it into `voices_dir`.
pub fn pull_voice_from_url(url: &str, voices_dir: &Path) -> Result<ReceivedVoice, String> {
    let (addr, path) = split_http_url(url)?;
    let mut stream =
        TcpStream::connect(&addr).map_err(|e| format!("could not connect to {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("request write failed: {e}"))?;
    stream.flush().map_err(|e| format!("flush failed: {e}"))?;

    let (head, mut body) = read_http_head(&mut stream)?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") {
        return Err(format!("sender rejected pull: {status_line}"));
    }

    let expected_len = parse_content_length(&head);
    let mut chunk = [0u8; 8192];
    loop {
        if let Some(len) = expected_len {
            if body.len() >= len {
                body.truncate(len);
                break;
            }
        }
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
        if body.len() > MAX_BUNDLE_BYTES {
            return Err("received bundle exceeds maximum allowed size".to_string());
        }
    }

    unpack_voice_bundle(&body, voices_dir)
}

/// Push a `.mvoice` bundle to a waiting LAN Receiver inbox URL.
pub fn push_voice_to_url(url: &str, bundle_bytes: &[u8]) -> Result<String, String> {
    if bundle_bytes.is_empty() || bundle_bytes.len() > MAX_BUNDLE_BYTES {
        return Err("bundle size invalid".to_string());
    }
    let (addr, path) = split_http_url(url)?;
    let mut stream =
        TcpStream::connect(&addr).map_err(|e| format!("could not connect to {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bundle_bytes.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("header write failed: {e}"))?;
    stream
        .write_all(bundle_bytes)
        .map_err(|e| format!("bundle upload failed: {e}"))?;
    stream.flush().map_err(|e| format!("flush failed: {e}"))?;

    let (head, mut body) = read_http_head(&mut stream)?;
    let status_line = head.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") {
        let mut tail = Vec::new();
        let _ = stream.read_to_end(&mut tail);
        body.extend_from_slice(&tail);
        let msg = String::from_utf8_lossy(&body);
        return Err(format!("receiver rejected push ({status_line}): {msg}"));
    }

    let mut tail = Vec::new();
    let _ = stream.read_to_end(&mut tail);
    body.extend_from_slice(&tail);
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&body) {
        if let Some(name) = val.get("name").and_then(|v| v.as_str()) {
            return Ok(name.to_string());
        }
    }
    Ok("voice".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn pack_and_unpack_roundtrip_with_avatar() -> Result<(), String> {
        let src = tempdir().map_err(|e| e.to_string())?;
        let dst = tempdir().map_err(|e| e.to_string())?;

        let wav = src.path().join("dawkins.wav");
        let png = src.path().join("dawkins.png");
        std::fs::write(&wav, b"RIFF0000WAVEfmt test-audio-bytes").map_err(|e| e.to_string())?;
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nfake-chibi-png").map_err(|e| e.to_string())?;

        let bundle = pack_voice_bundle(
            "Richard Dawkins",
            "In the beginning was the Word.",
            &wav,
            Some(&png),
        )?;
        let unpacked = unpack_voice_bundle(&bundle, dst.path())?;

        assert_eq!(unpacked.name, "Richard Dawkins");
        assert_eq!(unpacked.slug, "richard_dawkins");
        assert_eq!(unpacked.transcript, "In the beginning was the Word.");
        assert!(unpacked.wav_path.is_file());
        assert_eq!(
            std::fs::read(&unpacked.wav_path).map_err(|e| e.to_string())?,
            b"RIFF0000WAVEfmt test-audio-bytes"
        );
        let avatar = unpacked
            .avatar_path
            .ok_or_else(|| "expected avatar.png to be unpacked".to_string())?;
        assert_eq!(
            std::fs::read(&avatar).map_err(|e| e.to_string())?,
            b"\x89PNG\r\n\x1a\nfake-chibi-png"
        );
        Ok(())
    }

    #[test]
    fn qr_matrix_and_payload_parsing() -> Result<(), String> {
        let pull = "metanoia://voice-pull?url=http%3A%2F%2F192.168.1.50%3A55123%2Fvoice%2Fabc123&name=John%20Lennox";
        let grid = qr_matrix(pull)?;
        assert!(grid.width >= 21);
        assert_eq!(grid.modules.len(), grid.width * grid.width);
        assert_eq!(grid.bits_string().len(), grid.width * grid.width);

        let parsed = parse_share_payload(pull)?;
        assert_eq!(
            parsed,
            ShareAction::Pull {
                url: "http://192.168.1.50:55123/voice/abc123".to_string(),
                name: Some("John Lennox".to_string()),
            }
        );

        let push = "metanoia://voice-push?url=http%3A%2F%2F192.168.1.14%3A55444%2Finbox%2Fxyz789";
        let parsed_push = parse_share_payload(push)?;
        assert_eq!(
            parsed_push,
            ShareAction::Push {
                url: "http://192.168.1.14:55444/inbox/xyz789".to_string(),
            }
        );
        Ok(())
    }

    #[test]
    fn loopback_send_then_pull_e2e() -> Result<(), String> {
        let src = tempdir().map_err(|e| e.to_string())?;
        let dst = tempdir().map_err(|e| e.to_string())?;

        let wav = src.path().join("lennox.wav");
        let png = src.path().join("lennox.png");
        std::fs::write(&wav, b"RIFFlennox-wav-payload").map_err(|e| e.to_string())?;
        std::fs::write(&png, b"\x89PNGlennox-chibi").map_err(|e| e.to_string())?;

        let session = start_send_session("Lennox", "The Word became flesh.", &wav, Some(&png))?;
        assert_eq!(session.mode(), ShareMode::Send);
        assert_eq!(session.status(), SessionStatus::Waiting);

        let loopback_url = session.url().replace(session.lan_ip(), "127.0.0.1");
        let received = pull_voice_from_url(&loopback_url, dst.path())?;
        assert_eq!(received.name, "Lennox");
        assert_eq!(received.transcript, "The Word became flesh.");
        assert!(received.avatar_path.is_some());

        // Give worker thread a moment to update atomic status
        thread::sleep(Duration::from_millis(40));
        match session.status() {
            SessionStatus::Completed {
                voice_name,
                transfers,
                ..
            } => {
                assert_eq!(voice_name, "Lennox");
                assert_eq!(transfers, 1);
            }
            other => return Err(format!("expected Completed status, got {other:?}")),
        }
        session.stop();
        Ok(())
    }

    #[test]
    fn loopback_receive_then_push_e2e() -> Result<(), String> {
        let src = tempdir().map_err(|e| e.to_string())?;
        let dst = tempdir().map_err(|e| e.to_string())?;

        let wav = src.path().join("roumie.wav");
        std::fs::write(&wav, b"RIFFroumie-wav-payload").map_err(|e| e.to_string())?;
        let bundle = pack_voice_bundle("Roumie", "Peace be with you.", &wav, None)?;

        let session = start_receive_session(dst.path().to_path_buf())?;
        assert_eq!(session.mode(), ShareMode::Receive);
        assert_eq!(session.status(), SessionStatus::Waiting);

        let loopback_url = session.url().replace(session.lan_ip(), "127.0.0.1");
        let accepted = push_voice_to_url(&loopback_url, &bundle)?;
        assert_eq!(accepted, "Roumie");

        thread::sleep(Duration::from_millis(40));
        match session.status() {
            SessionStatus::Completed {
                voice_name,
                received,
                transfers,
                ..
            } => {
                assert_eq!(voice_name, "Roumie");
                assert_eq!(transfers, 1);
                let rec = received.ok_or_else(|| "missing received info".to_string())?;
                assert!(rec.wav_path.is_file());
                assert_eq!(rec.transcript, "Peace be with you.");
            }
            other => return Err(format!("expected Completed status, got {other:?}")),
        }
        session.stop();
        Ok(())
    }
}
