//! Newline-delimited JSON line protocol for the native TTS worker.
//!
//! One JSON object per line. Audio never travels through the protocol: the
//! worker writes the WAV at `output` and returns a small acknowledgement.
//! Ported from `src/tts_worker_protocol.zig`. That file has no hello/version
//! handshake, so none is defined here.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};

/// A synthesis request line.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub voice: String,
    pub output: String,
    #[serde(default)]
    pub reference_audio: Option<String>,
    #[serde(default)]
    pub reference_text: Option<String>,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default)]
    pub seed: Option<u64>,
}

fn default_speed() -> f32 {
    1.0
}

/// A response line. Optional fields serialize as `null`, like the Zig writer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub ok: bool,
    pub output: Option<String>,
    pub error_message: Option<String>,
    pub sample_rate: u32,
}

impl Response {
    /// Successful response naming the written WAV.
    pub fn ok(id: impl Into<String>, output: impl Into<String>, sample_rate: u32) -> Self {
        Self {
            id: id.into(),
            ok: true,
            output: Some(output.into()),
            error_message: None,
            sample_rate,
        }
    }

    /// Failed response with a message.
    pub fn error(id: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            output: None,
            error_message: Some(message.into()),
            sample_rate: 0,
        }
    }
}

/// Parses and validates one request line.
pub fn parse_request(line: &str) -> Result<Request> {
    let req: Request = serde_json::from_str(line).map_err(|_| Error::InvalidRequest)?;
    if req.id.is_empty() || req.text.is_empty() || req.output.is_empty() {
        return Err(Error::InvalidRequest);
    }
    if !req.speed.is_finite() || req.speed <= 0.0 {
        return Err(Error::InvalidRequest);
    }
    Ok(req)
}

/// Reads one line, consuming its delimiter. Returns `None` at end of input.
pub fn read_line<R: BufRead>(reader: &mut R) -> Result<Option<String>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(line.trim_end_matches(['\n', '\r']).to_owned()))
}

/// Writes a response as one JSON line and flushes.
pub fn write_response<W: Write>(writer: &mut W, response: &Response) -> Result<()> {
    serde_json::to_writer(&mut *writer, response)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}
