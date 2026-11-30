//! Resident worker loop: NDJSON over a reader/writer pair (stdio in the `metanoia-tts` binary).
//!
//! Requests carry an `"op"` tag; every response is an `"event"` line:
//!
//! | request | events |
//! | --- | --- |
//! | `{"op":"hello"}` | `{"event":"hello","name","version","protocol","sample_rate"}` (also sent once at start) |
//! | `{"op":"synthesize","id","text","voice","seed"?,"language"?,"output"?,"stream"?}` | `chunk` lines (`seq`, `sample_rate`, `pcm_b64` = base64 s16le mono) when streaming, then `done` or `error` |
//! | `{"op":"cancel","id"}` | none; the running synthesis ends with `done` and `cancelled:true` |
//! | `{"op":"voices"}` | `{"event":"voices","voices":[..]}` |
//! | `{"op":"register_voice","name","audio","text"?}` | `voice_registered` or `error` |
//! | `{"op":"shutdown"}` | `bye`, then the loop returns |
//!
//! `stream` defaults to true without `output` and false with it. With `output`, the WAV is
//! written there and `done.output` names it. A line without `"op"` is parsed as the legacy
//! [`crate::protocol::Request`] and answered with a legacy [`crate::protocol::Response`].

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::mpsc;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::engine::{AudioChunk, Engine, SynthRequest, VoiceRef};
use crate::protocol::{self, Response};
use crate::wav::{self, OUTPUT_SAMPLE_RATE};
use crate::{Error, Result};

/// Worker protocol version reported in `hello`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Identity reported in `hello`.
#[derive(Debug, Clone)]
pub struct WorkerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Op {
    Hello,
    Synthesize {
        id: String,
        text: String,
        #[serde(default)]
        voice: String,
        #[serde(default)]
        seed: Option<u64>,
        #[serde(default)]
        language: Option<String>,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        stream: Option<bool>,
    },
    Cancel {
        #[allow(dead_code)]
        id: String,
    },
    Voices,
    RegisterVoice {
        name: String,
        audio: String,
        #[serde(default)]
        text: Option<String>,
    },
    Shutdown,
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let idx = |s: u32| char::from(B64[((n >> s) & 63) as usize]);
        out.push(idx(18));
        out.push(idx(12));
        out.push(if c.len() > 1 { idx(6) } else { '=' });
        out.push(if c.len() > 2 { idx(0) } else { '=' });
    }
    out
}

/// Little-endian signed 16-bit PCM of `samples`.
pub fn pcm16_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn emit<W: Write>(w: &mut W, v: &Value) -> Result<()> {
    serde_json::to_writer(&mut *w, v)?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}

fn hello(info: &WorkerInfo) -> Value {
    json!({"event":"hello","name":info.name,"version":info.version,
           "protocol":PROTOCOL_VERSION,"sample_rate":OUTPUT_SAMPLE_RATE})
}

struct Synth<'a> {
    id: &'a str,
    text: &'a str,
    voice: &'a str,
    seed: Option<u64>,
    language: &'a str,
    output: Option<&'a str>,
    stream: bool,
}

/// Runs one synthesis, polling `rx` for a matching cancel between chunks. Lines that
/// are not a cancel for this id are queued in `pending`.
fn run_synth<E: Engine, W: Write>(
    engine: &mut E,
    w: &mut W,
    rx: &mpsc::Receiver<String>,
    pending: &mut VecDeque<String>,
    s: &Synth,
) -> Result<Value> {
    let req = SynthRequest {
        text: s.text.to_owned(),
        voice: VoiceRef::new(s.voice),
        seed: s.seed,
        language: s.language.to_owned(),
    };
    let mut seq = 0usize;
    let mut all: Vec<f32> = Vec::new();
    let mut cancelled = false;
    let mut write_err: Option<Error> = None;
    let keep = s.output.is_some();
    let stats = engine.synthesize(&req, &mut |chunk: AudioChunk| {
        while let Ok(line) = rx.try_recv() {
            match serde_json::from_str::<Value>(&line) {
                Ok(v) if v["op"] == "cancel" && v["id"] == s.id => cancelled = true,
                _ => pending.push_back(line),
            }
        }
        if cancelled {
            return false;
        }
        if s.stream {
            let ev = json!({"event":"chunk","id":s.id,"seq":seq,
                "sample_rate":chunk.sample_rate,
                "pcm_b64":base64_encode(&pcm16_bytes(&chunk.samples))});
            if let Err(e) = emit(w, &ev) {
                write_err = Some(e);
                return false;
            }
        }
        seq += 1;
        if keep {
            all.extend_from_slice(&chunk.samples);
        }
        true
    })?;
    if let Some(e) = write_err {
        return Err(e);
    }
    if let Some(path) = s.output {
        let file = std::fs::File::create(Path::new(path))?;
        wav::write_pcm16(file, &all, OUTPUT_SAMPLE_RATE)?;
    }
    Ok(json!({"event":"done","id":s.id,"ok":true,"output":s.output,
        "sample_rate":OUTPUT_SAMPLE_RATE,"samples":stats.samples,"chunks":stats.chunks,
        "cancelled":cancelled || stats.cancelled,
        "timings_ms": stats.timings_ms.iter().map(|(k, v)| (k.clone(), json!((v * 10.0).round() / 10.0))).collect::<serde_json::Map<_, _>>(),
        "stops": stats.stops}))
}

/// Serves requests until `shutdown` or end of input. One engine, resident for the whole loop.
pub fn serve<E, R, W>(engine: &mut E, reader: R, writer: &mut W, info: &WorkerInfo) -> Result<()>
where
    E: Engine,
    R: BufRead + Send + 'static,
    W: Write,
{
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut reader = reader;
        while let Ok(Some(line)) = protocol::read_line(&mut reader) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    emit(writer, &hello(info))?;
    let mut pending: VecDeque<String> = VecDeque::new();
    loop {
        let line = match pending.pop_front() {
            Some(l) => l,
            None => match rx.recv() {
                Ok(l) => l,
                Err(_) => return Ok(()),
            },
        };
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                emit(
                    writer,
                    &json!({"event":"error","id":null,"message":format!("bad json: {e}")}),
                )?;
                continue;
            }
        };
        if value.get("op").is_none() {
            legacy(engine, writer, &line, &rx, &mut pending)?;
            continue;
        }
        let op: Op = match serde_json::from_value(value.clone()) {
            Ok(op) => op,
            Err(e) => {
                emit(
                    writer,
                    &json!({"event":"error","id":value.get("id"),"message":format!("bad request: {e}")}),
                )?;
                continue;
            }
        };
        match op {
            Op::Hello => emit(writer, &hello(info))?,
            Op::Cancel { .. } => {}
            Op::Voices => emit(
                writer,
                &json!({"event":"voices","voices":engine.voice_names()}),
            )?,
            Op::RegisterVoice { name, audio, text } => {
                match engine.register_voice(&name, Path::new(&audio), text.as_deref()) {
                    Ok(()) => emit(writer, &json!({"event":"voice_registered","name":name}))?,
                    Err(e) => emit(
                        writer,
                        &json!({"event":"error","id":null,"message":e.to_string()}),
                    )?,
                }
            }
            Op::Shutdown => {
                emit(writer, &json!({"event":"bye"}))?;
                return Ok(());
            }
            Op::Synthesize {
                id,
                text,
                voice,
                seed,
                language,
                output,
                stream,
            } => {
                let s = Synth {
                    id: &id,
                    text: &text,
                    voice: &voice,
                    seed,
                    language: language.as_deref().unwrap_or("en"),
                    output: output.as_deref(),
                    stream: stream.unwrap_or(output.is_none()),
                };
                let ev = match run_synth(engine, writer, &rx, &mut pending, &s) {
                    Ok(v) => v,
                    Err(e) => json!({"event":"error","id":id,"message":e.to_string()}),
                };
                emit(writer, &ev)?;
            }
        }
    }
}

fn legacy<E: Engine, W: Write>(
    engine: &mut E,
    w: &mut W,
    line: &str,
    rx: &mpsc::Receiver<String>,
    pending: &mut VecDeque<String>,
) -> Result<()> {
    let req = match protocol::parse_request(line) {
        Ok(r) => r,
        Err(e) => return protocol::write_response(w, &Response::error("", e.to_string())),
    };
    let s = Synth {
        id: &req.id,
        text: &req.text,
        voice: &req.voice,
        seed: req.seed,
        language: "en",
        output: Some(&req.output),
        stream: false,
    };
    let resp = match run_synth(engine, w, rx, pending, &s) {
        Ok(_) => Response::ok(&req.id, &req.output, OUTPUT_SAMPLE_RATE),
        Err(e) => Response::error(&req.id, e.to_string()),
    };
    protocol::write_response(w, &resp)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::engine::SynthStats;
    use std::io::Cursor;

    /// Emits `n` chunks of 100 samples (value 0.5); registers voices in a vec.
    struct Fake {
        voices: Vec<String>,
        chunks: usize,
    }

    impl Engine for Fake {
        fn voice_names(&self) -> Vec<String> {
            self.voices.clone()
        }
        fn register_voice(&mut self, name: &str, audio: &Path, _t: Option<&str>) -> Result<()> {
            if !audio.exists() {
                return Err(Error::Engine("missing".into()));
            }
            self.voices.push(name.to_owned());
            Ok(())
        }
        fn synthesize(
            &mut self,
            req: &SynthRequest,
            sink: &mut dyn FnMut(AudioChunk) -> bool,
        ) -> Result<SynthStats> {
            if req.voice.name == "boom" {
                return Err(Error::Engine("boom".into()));
            }
            let mut st = SynthStats::default();
            for _ in 0..self.chunks {
                std::thread::sleep(std::time::Duration::from_millis(15));
                if !sink(AudioChunk {
                    samples: vec![0.5; 100],
                    sample_rate: OUTPUT_SAMPLE_RATE,
                }) {
                    st.cancelled = true;
                    break;
                }
                st.chunks += 1;
                st.samples += 100;
            }
            Ok(st)
        }
    }

    fn run(fake: &mut Fake, input: &str) -> Vec<Value> {
        let mut out = Vec::new();
        let info = WorkerInfo {
            name: "t".into(),
            version: "0".into(),
        };
        serve(fake, Cursor::new(input.to_owned()), &mut out, &info).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn base64_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn hello_synth_stream_voices_shutdown() {
        let mut f = Fake {
            voices: vec!["jordan".into()],
            chunks: 3,
        };
        let ev = run(
            &mut f,
            "{\"op\":\"hello\"}\n{\"op\":\"synthesize\",\"id\":\"a\",\"text\":\"hi\",\"voice\":\"jordan\"}\n{\"op\":\"voices\"}\n{\"op\":\"shutdown\"}\n",
        );
        assert_eq!(ev[0]["event"], "hello");
        assert_eq!(ev[0]["protocol"], PROTOCOL_VERSION);
        assert_eq!(ev[1]["event"], "hello");
        let chunks: Vec<_> = ev.iter().filter(|e| e["event"] == "chunk").collect();
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[2]["seq"], 2);
        // 100 samples of 0.5 -> 16384 (0x4000), s16le, base64 of 200 bytes.
        assert_eq!(chunks[0]["pcm_b64"].as_str().unwrap().len(), 268);
        let done = ev.iter().find(|e| e["event"] == "done").unwrap();
        assert_eq!(done["samples"], 300);
        assert_eq!(done["cancelled"], false);
        assert_eq!(
            ev.iter().find(|e| e["event"] == "voices").unwrap()["voices"][0],
            "jordan"
        );
        assert_eq!(ev.last().unwrap()["event"], "bye");
    }

    #[test]
    fn output_wav_mode_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("o.wav");
        let mut f = Fake {
            voices: vec![],
            chunks: 2,
        };
        let input = format!(
            "{}\n{}\nnot json\n{}\n",
            json!({"op":"synthesize","id":"w","text":"x","voice":"v","output":wav_path}),
            json!({"op":"synthesize","id":"e","text":"x","voice":"boom"}),
            json!({"op":"register_voice","name":"n","audio":"/nonexistent.wav"}),
        );
        let ev = run(&mut f, &input);
        assert!(ev.iter().all(|e| e["event"] != "chunk"));
        let done = ev.iter().find(|e| e["id"] == "w").unwrap();
        assert_eq!(done["event"], "done");
        let (samples, sr) = wav::read_mono_f32(&wav_path).unwrap();
        assert_eq!((samples.len(), sr), (200, OUTPUT_SAMPLE_RATE));
        let errs: Vec<_> = ev.iter().filter(|e| e["event"] == "error").collect();
        assert_eq!(errs.len(), 3);
        assert!(errs[0]["message"].as_str().unwrap().contains("boom"));
    }

    #[test]
    fn cancel_stops_synthesis() {
        let mut f = Fake {
            voices: vec![],
            chunks: 5,
        };
        // The cancel is already queued when the first chunk polls.
        let ev = run(
            &mut f,
            "{\"op\":\"synthesize\",\"id\":\"c\",\"text\":\"x\"}\n{\"op\":\"cancel\",\"id\":\"c\"}\n",
        );
        let done = ev.iter().find(|e| e["event"] == "done").unwrap();
        assert!(done["chunks"].as_u64().unwrap() < 5);
    }

    #[test]
    fn legacy_request_gets_legacy_response() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("l.wav");
        let mut f = Fake {
            voices: vec![],
            chunks: 1,
        };
        let line = json!({"id":"1","text":"t","voice":"v","output":out}).to_string();
        let ev = run(&mut f, &format!("{line}\n"));
        let r = ev.iter().find(|e| e.get("ok").is_some()).unwrap();
        assert_eq!(r["ok"], true);
        assert!(out.exists());
    }
}
