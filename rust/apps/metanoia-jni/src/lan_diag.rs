//! Lightweight pure-Rust LAN diagnostics & freeze watchdog HTTP server for Android.
//!
//! Listens on `0.0.0.0:8787` (reachable over Wi-Fi LAN or `adb forward tcp:8787 tcp:8787`)
//! and exposes:
//! - `GET /status`: JSON hardware profile, live RSS MB, active TTS stage, stall watchdog,
//!   and rolling per-segment telemetry (RTF, chunks, audio_secs, elapsed_secs, errors).
//! - `GET /events`: NDJSON log of recent stage transitions, completions, and errors.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

pub const DEFAULT_DIAG_PORT: u16 = 8787;
const MAX_SEGMENTS: usize = 32;
const MAX_EVENTS: usize = 64;
const STALL_THRESHOLD_MS: u64 = 5_000;

#[derive(Debug, Clone, Serialize)]
pub struct SegmentTelemetry {
    pub ts_ms: u64,
    pub voice: String,
    pub verse: u16,
    pub audio_secs: f32,
    pub elapsed_secs: f32,
    pub first_chunk_ms: u64,
    pub steady_rtf: f32,
    pub rtf: f32,
    pub chunks: usize,
    pub cached: bool,
    pub ref_ms: f32,
    pub prefill_ms: f32,
    pub talker_ms: f32,
    pub predictor_ms: f32,
    pub codec_ms: f32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagEvent {
    pub ts_ms: u64,
    pub stage: String,
    pub detail: String,
}

struct DiagState {
    active_stage: String,
    active_detail: String,
    stage_started: Instant,
    segments: VecDeque<SegmentTelemetry>,
    events: VecDeque<DiagEvent>,
}

impl Default for DiagState {
    fn default() -> Self {
        Self {
            active_stage: "Idle".to_owned(),
            active_detail: String::new(),
            stage_started: Instant::now(),
            segments: VecDeque::with_capacity(MAX_SEGMENTS),
            events: VecDeque::with_capacity(MAX_EVENTS),
        }
    }
}

static STATE: LazyLock<Mutex<DiagState>> = LazyLock::new(|| Mutex::new(DiagState::default()));
static STARTED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Reads current process resident set size (MB) from `/proc/self/statm` on Android/Linux.
fn read_rss_mb() -> f32 {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        if let Ok(s) = std::fs::read_to_string("/proc/self/statm") {
            let mut parts = s.split_whitespace();
            let _size = parts.next();
            if let Some(res_pages) = parts.next().and_then(|v| v.parse::<u64>().ok()) {
                return (res_pages * 4096) as f32 / (1024.0 * 1024.0);
            }
        }
        0.0
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        0.0
    }
}

/// Updates the active pipeline stage for freeze/stall detection and logs transitions.
pub fn record_stage(stage: &str, detail: &str) {
    if let Ok(mut st) = STATE.lock() {
        let changed = st.active_stage != stage;
        st.active_stage = stage.to_owned();
        st.active_detail = detail.to_owned();
        st.stage_started = Instant::now();
        if changed {
            if st.events.len() >= MAX_EVENTS {
                st.events.pop_front();
            }
            st.events.push_back(DiagEvent {
                ts_ms: now_ms(),
                stage: stage.to_owned(),
                detail: detail.to_owned(),
            });
        }
    }
}

/// Records a completed (or failed) verse/segment synthesis into the rolling analytics buffer.
pub fn record_segment(seg: SegmentTelemetry) {
    if let Ok(mut st) = STATE.lock() {
        if st.segments.len() >= MAX_SEGMENTS {
            st.segments.pop_front();
        }
        let summary = format!(
            "v{} ({}) {:.2}s audio in {:.2}s (TTFA {}ms, steady {:.2}x, total {:.2}x RTF, cached={})",
            seg.verse,
            seg.voice,
            seg.audio_secs,
            seg.elapsed_secs,
            seg.first_chunk_ms,
            seg.steady_rtf,
            seg.rtf,
            seg.cached
        );
        st.segments.push_back(seg);
        if st.events.len() >= MAX_EVENTS {
            st.events.pop_front();
        }
        st.events.push_back(DiagEvent {
            ts_ms: now_ms(),
            stage: "SegmentDone".to_owned(),
            detail: summary,
        });
    }
}

#[derive(Serialize)]
struct StatusSnapshot {
    ts_ms: u64,
    rss_mb: f32,
    active_stage: String,
    active_detail: String,
    stage_elapsed_ms: u64,
    stalled: bool,
    hardware: metanoia_qwen::cpu::HardwareProfile,
    recent_segments: Vec<SegmentTelemetry>,
    recent_events: Vec<DiagEvent>,
}

/// Full JSON snapshot for `GET /status`.
pub fn status_json() -> String {
    let (active_stage, active_detail, stage_elapsed_ms, recent_segments, recent_events) =
        STATE.lock().map_or_else(
            |_| {
                (
                    "Locked".to_owned(),
                    String::new(),
                    0,
                    Vec::new(),
                    Vec::new(),
                )
            },
            |st| {
                (
                    st.active_stage.clone(),
                    st.active_detail.clone(),
                    st.stage_started.elapsed().as_millis() as u64,
                    st.segments.iter().cloned().collect(),
                    st.events.iter().cloned().collect(),
                )
            },
        );
    let stalled = active_stage != "Idle"
        && active_stage != "Paused"
        && stage_elapsed_ms >= STALL_THRESHOLD_MS;
    let snap = StatusSnapshot {
        ts_ms: now_ms(),
        rss_mb: read_rss_mb(),
        active_stage,
        active_detail,
        stage_elapsed_ms,
        stalled,
        hardware: metanoia_qwen::cpu::hardware_profile(),
        recent_segments,
        recent_events,
    };
    serde_json::to_string_pretty(&snap).unwrap_or_else(|_| "{}".to_owned())
}

/// NDJSON event log for `GET /events`.
pub fn events_ndjson() -> String {
    let events: Vec<DiagEvent> = STATE
        .lock()
        .map(|st| st.events.iter().cloned().collect())
        .unwrap_or_default();
    let mut out = String::new();
    for ev in events {
        if let Ok(line) = serde_json::to_string(&ev) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// Starts the LAN diagnostics HTTP server once per process. Safe to call repeatedly.
pub fn start_once(port: u16) {
    if STARTED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("metanoia-lan-diag".into())
        .spawn(move || {
            let Ok(listener) = TcpListener::bind(("0.0.0.0", port)) else {
                STARTED.store(false, Ordering::SeqCst);
                return;
            };
            for stream in listener.incoming().flatten() {
                let _ = std::thread::Builder::new()
                    .name("metanoia-diag-conn".into())
                    .spawn(move || handle_client(stream));
            }
        });
}

fn handle_client(mut stream: std::net::TcpStream) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(5)));
    let mut buf = [0u8; 1024];
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let path = req
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/");
    let (content_type, body) = match path {
        "/status" => ("application/json", status_json()),
        "/events" => ("application/x-ndjson", events_ndjson()),
        _ => (
            "text/plain; charset=utf-8",
            "Metanoia Android LAN Diagnostics\nGET /status  (JSON hardware, RSS, stage watchdog, segment RTF)\nGET /events  (NDJSON live event log)\n".to_owned(),
        ),
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_stages_and_segments_in_status_json() {
        record_stage("Generating voice", "verse 1");
        record_segment(SegmentTelemetry {
            ts_ms: now_ms(),
            voice: "dawkins".to_owned(),
            verse: 1,
            audio_secs: 4.5,
            elapsed_secs: 5.0,
            first_chunk_ms: 850,
            steady_rtf: 0.92,
            rtf: 1.11,
            chunks: 5,
            cached: false,
            ref_ms: 0.0,
            prefill_ms: 500.0,
            talker_ms: 1500.0,
            predictor_ms: 2000.0,
            codec_ms: 1000.0,
            error: None,
        });
        let json = status_json();
        assert!(json.contains("\"dawkins\""));
        assert!(json.contains("\"active_stage\""));
        let ev = events_ndjson();
        assert!(ev.contains("SegmentDone"));
        record_stage("Idle", "");
    }
}
