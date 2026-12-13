//! `metanoia-server`: standalone HTTP/1.1 home-GPU/LAN/Tailnet server for Metanoia TTS and Tutor LLM.
//!
//! Exposes a zero-heavy-dependency pure-Rust HTTP/1.1 API over `std::net::TcpListener`:
//! - `GET  /health`  -> hardware profile, headroom, voice count, `tailnet_ready: true`
//! - `GET  /voices`  -> available voice names
//! - `POST /v1/tts`  -> 24 kHz mono PCM16 WAV synthesis with RTF telemetry headers
//! - `POST /v1/llm`  -> adaptive local Qwen / offline Koine Greek tutor reply
//!
//! Usage:
//! `metanoia-server [--bind 0.0.0.0:8790] [--model-dir DIR] [--voices voices.json] [--base-dir DIR] [--threads N] [--metal]`

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use metanoia_qwen::cpu::{
    hardware_profile, init_performance_rayon_pool, preflight_headroom, HardwareProfile,
    PreflightHeadroom,
};
use metanoia_qwen::pipeline::{LoadOptions, QwenTts};
use metanoia_tts::voice::VoiceRegistry;
use metanoia_tts::{Engine, SynthRequest, VoiceRef, OUTPUT_SAMPLE_RATE};
use metanoia_tts_worker::QwenEngine;
use metanoia_tutor::qwen4_adapter::stream_reply_adaptive;
use metanoia_tutor::realtime::CancelToken;
use metanoia_tutor::{offline_greek_reply, TutorContext};
use serde_json::{json, Value};

const DEFAULT_BIND_ADDR: &str = "0.0.0.0:8790";
const SERVER_NAME: &str = "metanoia-server";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug)]
struct ServerConfig {
    bind: String,
    model_dir: PathBuf,
    voices: Option<PathBuf>,
    base_dir: PathBuf,
    load_opts: LoadOptions,
}

#[derive(Debug)]
struct ServerState {
    engine: Mutex<QwenEngine>,
    model_dir: PathBuf,
    hardware: HardwareProfile,
    headroom: PreflightHeadroom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpRequest {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn default_model_dir() -> PathBuf {
    if let Ok(d) = std::env::var("METANOIA_MODEL_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
}

fn parse_args() -> Result<ServerConfig, String> {
    let mut cfg = ServerConfig {
        bind: DEFAULT_BIND_ADDR.to_owned(),
        model_dir: default_model_dir(),
        voices: None,
        base_dir: PathBuf::from("."),
        load_opts: LoadOptions::default(),
    };

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut next_val = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--bind" => cfg.bind = next_val("--bind")?,
            "--model-dir" => cfg.model_dir = PathBuf::from(next_val("--model-dir")?),
            "--voices" => cfg.voices = Some(PathBuf::from(next_val("--voices")?)),
            "--base-dir" => cfg.base_dir = PathBuf::from(next_val("--base-dir")?),
            "--threads" => {
                let n: usize = next_val("--threads")?
                    .parse()
                    .map_err(|e| format!("--threads: {e}"))?;
                cfg.load_opts.threads = Some(n.max(1));
            }
            #[cfg(feature = "metal")]
            "--metal" => cfg.load_opts.device = metanoia_qwen::pipeline::DeviceKind::Metal,
            #[cfg(not(feature = "metal"))]
            "--metal" => eprintln!("metanoia-server: built without Metal; using CPU"),
            other => return Err(format!("unknown argument {other}")),
        }
    }

    Ok(cfg)
}

/// Encodes mono `f32` samples in `[-1.0, 1.0]` into a standard 44-byte RIFF PCM16 WAV buffer.
fn encode_pcm16_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let num_channels: u16 = 1;
    let bits_per_sample: u16 = 16;
    let block_align: u16 = num_channels * (bits_per_sample / 8);
    let byte_rate: u32 = sample_rate.saturating_mul(u32::from(block_align));
    let data_bytes: u32 = samples.len().saturating_mul(2).min(u32::MAX as usize) as u32;
    let riff_size: u32 = 36u32.saturating_add(data_bytes);

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&num_channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let pcm = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }
    out
}

/// Parses a single HTTP/1.1 request (request line, headers, and Content-Length body) from `reader`.
fn parse_http_request<R: Read>(reader: R) -> Result<HttpRequest, String> {
    let mut buf = BufReader::new(reader);
    let mut request_line = String::new();
    let first_bytes = buf
        .read_line(&mut request_line)
        .map_err(|e| format!("read request line: {e}"))?;
    if first_bytes == 0 {
        return Err("empty request".to_owned());
    }
    if first_bytes > MAX_HEADER_BYTES {
        return Err("request line too large".to_owned());
    }

    let trimmed = request_line.trim_end_matches(['\r', '\n']);
    let mut parts = trimmed.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| "missing HTTP method".to_owned())?
        .to_ascii_uppercase();
    let raw_target = parts.next().ok_or_else(|| "missing HTTP path".to_owned())?;
    let path = raw_target
        .split('?')
        .next()
        .unwrap_or(raw_target)
        .to_owned();

    let mut total_header_bytes = first_bytes;
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        let n = buf
            .read_line(&mut line)
            .map_err(|e| format!("read header: {e}"))?;
        if n == 0 {
            break;
        }
        total_header_bytes = total_header_bytes.saturating_add(n);
        if total_header_bytes > MAX_HEADER_BYTES {
            return Err("headers too large".to_owned());
        }
        let h = line.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        if let Some((name, value)) = h.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|e| format!("invalid Content-Length: {e}"))?;
                if content_length > MAX_BODY_BYTES {
                    return Err("request body too large".to_owned());
                }
            }
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        buf.read_exact(&mut body)
            .map_err(|e| format!("read body: {e}"))?;
    }

    Ok(HttpRequest { method, path, body })
}

fn build_health_payload(
    hardware: &HardwareProfile,
    headroom: &PreflightHeadroom,
    voices_count: usize,
) -> Value {
    json!({
        "ok": true,
        "name": SERVER_NAME,
        "version": SERVER_VERSION,
        "hardware": hardware,
        "headroom": headroom,
        "voices_count": voices_count,
        "tailnet_ready": true,
    })
}

fn write_http_response(
    stream: &mut impl Write,
    status: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, String)],
    body: &[u8],
) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
         Access-Control-Expose-Headers: X-Metanoia-Audio-Secs, X-Metanoia-Wall-Secs, X-Metanoia-RTF\r\n\
         Connection: close\r\n",
        body.len()
    )?;
    for (key, val) in extra_headers {
        write!(stream, "{key}: {val}\r\n")?;
    }
    stream.write_all(b"\r\n")?;
    stream.write_all(body)?;
    stream.flush()
}

fn write_json(
    stream: &mut impl Write,
    status: u16,
    reason: &str,
    payload: &Value,
) -> io::Result<()> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    write_http_response(stream, status, reason, "application/json", &[], &body)
}

fn handle_health(stream: &mut impl Write, state: &ServerState) -> io::Result<()> {
    let voices_count = match state.engine.lock() {
        Ok(guard) => guard.voice_names().len(),
        Err(_) => {
            return write_json(
                stream,
                500,
                "Internal Server Error",
                &json!({"error": "TTS engine lock poisoned"}),
            );
        }
    };
    let payload = build_health_payload(&state.hardware, &state.headroom, voices_count);
    write_json(stream, 200, "OK", &payload)
}

fn handle_voices(stream: &mut impl Write, state: &ServerState) -> io::Result<()> {
    let voices = match state.engine.lock() {
        Ok(guard) => guard.voice_names(),
        Err(_) => {
            return write_json(
                stream,
                500,
                "Internal Server Error",
                &json!({"error": "TTS engine lock poisoned"}),
            );
        }
    };
    write_json(stream, 200, "OK", &json!({ "voices": voices }))
}

fn handle_tts(stream: &mut impl Write, state: &ServerState, body: &[u8]) -> io::Result<()> {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return write_json(
                stream,
                400,
                "Bad Request",
                &json!({"error": format!("invalid JSON body: {e}")}),
            );
        }
    };

    let text = match parsed.get("text").and_then(Value::as_str) {
        Some(t) if !t.trim().is_empty() => t.to_owned(),
        _ => {
            return write_json(
                stream,
                400,
                "Bad Request",
                &json!({"error": "missing non-empty 'text' field"}),
            );
        }
    };
    let voice = parsed
        .get("voice")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    let language = parsed
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_owned();
    let seed = parsed.get("seed").and_then(Value::as_u64);

    let req = SynthRequest {
        text,
        voice: VoiceRef::new(voice),
        seed,
        language,
    };

    let started = Instant::now();
    let mut samples: Vec<f32> = Vec::new();
    let mut sample_rate: u32 = OUTPUT_SAMPLE_RATE;

    let synth_result = match state.engine.lock() {
        Ok(mut engine) => engine.synthesize(&req, &mut |chunk| {
            sample_rate = chunk.sample_rate;
            samples.extend_from_slice(&chunk.samples);
            true
        }),
        Err(_) => {
            return write_json(
                stream,
                500,
                "Internal Server Error",
                &json!({"error": "TTS engine lock poisoned"}),
            );
        }
    };

    if let Err(e) = synth_result {
        return write_json(
            stream,
            500,
            "Internal Server Error",
            &json!({"error": format!("synthesis failed: {e}")}),
        );
    }

    let wall_secs = started.elapsed().as_secs_f64();
    let audio_secs = samples.len() as f64 / f64::from(sample_rate.max(1));
    let rtf = if audio_secs > 0.0 {
        wall_secs / audio_secs
    } else {
        0.0
    };

    let wav_bytes = encode_pcm16_wav(&samples, sample_rate);
    let headers = [
        ("X-Metanoia-Audio-Secs", format!("{audio_secs:.3}")),
        ("X-Metanoia-Wall-Secs", format!("{wall_secs:.3}")),
        ("X-Metanoia-RTF", format!("{rtf:.3}")),
    ];

    write_http_response(stream, 200, "OK", "audio/wav", &headers, &wav_bytes)
}

fn handle_llm(stream: &mut impl Write, state: &ServerState, body: &[u8]) -> io::Result<()> {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return write_json(
                stream,
                400,
                "Bad Request",
                &json!({"error": format!("invalid JSON body: {e}")}),
            );
        }
    };

    let question = match parsed.get("question").and_then(Value::as_str) {
        Some(q) if !q.trim().is_empty() => q,
        _ => {
            return write_json(
                stream,
                400,
                "Bad Request",
                &json!({"error": "missing non-empty 'question' field"}),
            );
        }
    };

    let ctx: TutorContext = match parsed.get("context") {
        Some(v) if !v.is_null() => serde_json::from_value(v.clone()).unwrap_or_default(),
        _ => TutorContext::default(),
    };

    let cancel = CancelToken::new();
    let mut clauses: Vec<String> = Vec::new();
    stream_reply_adaptive(&state.model_dir, &ctx, question, &cancel, |clause| {
        let trimmed = clause.trim();
        if !trimmed.is_empty() {
            clauses.push(trimmed.to_owned());
        }
    });

    let reply = if clauses.is_empty() {
        offline_greek_reply(&ctx, question)
    } else {
        clauses.join(" ")
    };

    write_json(stream, 200, "OK", &json!({ "reply": reply }))
}

fn handle_connection(mut stream: TcpStream, state: &ServerState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));

    let req = match parse_http_request(&mut stream) {
        Ok(r) => r,
        Err(e) => {
            let _ = write_json(
                &mut stream,
                400,
                "Bad Request",
                &json!({"error": format!("malformed HTTP request: {e}")}),
            );
            return;
        }
    };

    let res = match (req.method.as_str(), req.path.as_str()) {
        ("OPTIONS", _) => {
            write_http_response(&mut stream, 204, "No Content", "text/plain", &[], &[])
        }
        ("GET", "/health") => handle_health(&mut stream, state),
        ("GET", "/voices") => handle_voices(&mut stream, state),
        ("POST", "/v1/tts") => handle_tts(&mut stream, state, &req.body),
        ("POST", "/v1/llm") => handle_llm(&mut stream, state, &req.body),
        _ => write_json(
            &mut stream,
            404,
            "Not Found",
            &json!({"error": "not found", "method": req.method, "path": req.path}),
        ),
    };

    if let Err(e) = res {
        eprintln!("metanoia-server: response write error: {e}");
    }
}

fn run() -> Result<(), String> {
    let mut cfg = parse_args()?;
    let hardware = hardware_profile();
    let headroom = if cfg.load_opts.threads.is_none() {
        let h = init_performance_rayon_pool();
        cfg.load_opts.threads = Some(h.recommended_threads);
        h
    } else {
        preflight_headroom()
    };

    eprintln!(
        "metanoia-server: hardware={} ({}) headroom={:?} threads={}",
        hardware.soc,
        hardware.backend,
        headroom.tier,
        cfg.load_opts
            .threads
            .unwrap_or(headroom.recommended_threads)
    );

    let registry = match &cfg.voices {
        Some(p) => Some(VoiceRegistry::load(p, &cfg.base_dir).map_err(|e| e.to_string())?),
        None => None,
    };

    eprintln!(
        "metanoia-server: loading Qwen3-TTS model from {}",
        cfg.model_dir.display()
    );
    let tts =
        QwenTts::load(&cfg.model_dir, &cfg.load_opts).map_err(|e| format!("model load: {e}"))?;
    let engine = QwenEngine::new(tts, registry.as_ref());
    let voices_count = engine.voice_names().len();

    let state = Arc::new(ServerState {
        engine: Mutex::new(engine),
        model_dir: cfg.model_dir,
        hardware,
        headroom,
    });

    let listener = TcpListener::bind(&cfg.bind).map_err(|e| format!("bind {}: {e}", cfg.bind))?;
    eprintln!(
        "metanoia-server: listening on http://{} ({voices_count} voices, tailnet_ready=true)",
        cfg.bind
    );

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state_ref = Arc::clone(&state);
                thread::spawn(move || handle_connection(stream, &state_ref));
            }
            Err(e) => {
                eprintln!("metanoia-server: accept error: {e}");
            }
        }
    }

    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("metanoia-server: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_pcm16_wav_has_valid_riff_header_and_length() {
        let samples = [0.0f32, 0.5, -0.5, 1.0, -1.0, 2.0];
        let wav = encode_pcm16_wav(&samples, OUTPUT_SAMPLE_RATE);

        assert_eq!(wav.len(), 44 + samples.len() * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");

        let riff_size = u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]);
        let data_size = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
        let sample_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
        let channels = u16::from_le_bytes([wav[22], wav[23]]);
        let bits = u16::from_le_bytes([wav[34], wav[35]]);

        assert_eq!(data_size as usize, samples.len() * 2);
        assert_eq!(riff_size, 36 + data_size);
        assert_eq!(sample_rate, 24_000);
        assert_eq!(channels, 1);
        assert_eq!(bits, 16);

        let s0 = i16::from_le_bytes([wav[44], wav[45]]);
        let s3 = i16::from_le_bytes([wav[50], wav[51]]);
        let s4 = i16::from_le_bytes([wav[52], wav[53]]);
        let s5 = i16::from_le_bytes([wav[54], wav[55]]);
        assert_eq!(s0, 0);
        assert_eq!(s3, 32767);
        assert_eq!(s4, -32767);
        assert_eq!(s5, 32767);
    }

    #[test]
    fn parse_http_request_extracts_method_path_and_json_body() {
        let body = r#"{"voice":"tommy","text":"In the beginning","language":"en"}"#;
        let raw = format!(
            "POST /v1/tts?fmt=wav HTTP/1.1\r\n\
             Host: mac-studio.tailnet.ts.net:8790\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             \r\n\
             {body}",
            body.len()
        );

        let parsed = parse_http_request(raw.as_bytes());
        assert!(parsed.is_ok(), "expected valid HTTP request: {parsed:?}");
        if let Ok(req) = parsed {
            assert_eq!(req.method, "POST");
            assert_eq!(req.path, "/v1/tts");
            assert_eq!(req.body, body.as_bytes());
            let json_val: Result<Value, _> = serde_json::from_slice(&req.body);
            assert!(json_val.is_ok());
            if let Ok(v) = json_val {
                assert_eq!(v["voice"], "tommy");
                assert_eq!(v["text"], "In the beginning");
                assert_eq!(v["language"], "en");
            }
        }
    }

    #[test]
    fn health_payload_reports_tailnet_ready_and_hardware() {
        let hw = hardware_profile();
        let hr = preflight_headroom();
        let payload = build_health_payload(&hw, &hr, 7);

        assert_eq!(payload["ok"], true);
        assert_eq!(payload["name"], "metanoia-server");
        assert_eq!(payload["version"], SERVER_VERSION);
        assert_eq!(payload["voices_count"], 7);
        assert_eq!(payload["tailnet_ready"], true);
        assert_eq!(payload["hardware"]["soc"], hw.soc);
        assert_eq!(payload["hardware"]["arch"], hw.arch);
        assert_eq!(
            payload["headroom"]["recommended_threads"],
            hr.recommended_threads
        );
    }
}
