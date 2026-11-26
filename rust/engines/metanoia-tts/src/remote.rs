//! Remote HTTP backend that talks to `tools/metanoia_server` (`POST /generate`).
//!
//! The HTTP call sits behind [`Transport`] so the protocol mapping is testable
//! without a network. Enabled by the `net` feature.

use crate::chunk::{split_units, DEFAULT_MAX_CHARS};
use crate::engine::{AudioChunk, Engine, SynthRequest, SynthStats};
use crate::{wav, Error, Result};
use serde::Serialize;
use std::time::Duration;

/// Emotion string the Zig client sent when none is given.
pub const DEFAULT_EMOTION: &str = "Neutral, clear narration";

/// Mode sent to the server. For registered voices the server takes the mode
/// from `voices.json`, so this only applies to unregistered names.
pub const DEFAULT_MODE: &str = "base";

/// Body of `POST /generate`, matching `TTSRequest` in
/// `tools/metanoia_server/core.py`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GenerateRequest {
    pub text: String,
    pub voice: String,
    pub speed: f32,
    pub emotion: Option<String>,
    pub mode: String,
    pub force_refresh: bool,
    pub temperature: f32,
    pub cfg_scale: f32,
}

/// Maps one synthesis unit of `req` to a `/generate` body. The server has no
/// seed field, so `req.seed` is dropped.
pub fn build_generate_request(req: &SynthRequest, unit: &str) -> GenerateRequest {
    GenerateRequest {
        text: unit.to_owned(),
        voice: req.voice.name.clone(),
        speed: 1.0,
        emotion: Some(DEFAULT_EMOTION.to_owned()),
        mode: DEFAULT_MODE.to_owned(),
        force_refresh: false,
        temperature: 0.5,
        cfg_scale: 2.0,
    }
}

/// Posts a JSON body and returns the raw response bytes (WAV).
pub trait Transport {
    fn post_json(&mut self, url: &str, body: &str) -> Result<Vec<u8>>;
}

/// Blocking HTTP transport. Connect timeout 5 s, total timeout 60 s.
#[derive(Debug)]
pub struct HttpTransport {
    client: reqwest::blocking::Client,
}

impl HttpTransport {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(Self { client })
    }
}

impl Transport for HttpTransport {
    fn post_json(&mut self, url: &str, body: &str) -> Result<Vec<u8>> {
        let response = self
            .client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_owned())
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|e| Error::Transport(e.to_string()))?;
        let bytes = response
            .bytes()
            .map_err(|e| Error::Transport(e.to_string()))?;
        Ok(bytes.to_vec())
    }
}

/// Synthesizes via the remote server, one request per unit.
#[derive(Debug)]
pub struct RemoteEngine<T: Transport> {
    base_url: String,
    transport: T,
    max_attempts: u8,
    retry_delay: Duration,
}

impl<T: Transport> RemoteEngine<T> {
    pub fn new(base_url: impl Into<String>, transport: T) -> Self {
        Self {
            base_url: base_url.into(),
            transport,
            max_attempts: 3,
            retry_delay: Duration::from_secs(1),
        }
    }

    /// Sets the pause between failed attempts. Defaults to 1 s.
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    fn endpoint(&self) -> String {
        format!("{}/generate", self.base_url.trim_end_matches('/'))
    }

    fn post_with_retry(&mut self, url: &str, body: &str) -> Result<Vec<u8>> {
        let mut last = Error::Transport("no attempt made".into());
        for attempt in 0..self.max_attempts {
            match self.transport.post_json(url, body) {
                Ok(bytes) => return Ok(bytes),
                Err(e) => last = e,
            }
            if attempt + 1 < self.max_attempts && !self.retry_delay.is_zero() {
                std::thread::sleep(self.retry_delay);
            }
        }
        Err(last)
    }
}

impl<T: Transport> Engine for RemoteEngine<T> {
    fn synthesize(
        &mut self,
        req: &SynthRequest,
        sink: &mut dyn FnMut(AudioChunk) -> bool,
    ) -> Result<SynthStats> {
        let url = self.endpoint();
        let mut stats = SynthStats::default();
        for unit in split_units(&req.text, DEFAULT_MAX_CHARS) {
            let body = serde_json::to_string(&build_generate_request(req, &unit))?;
            let bytes = self.post_with_retry(&url, &body)?;
            let (samples, rate) = wav::decode_bytes(&bytes)?;
            let samples = wav::resample_linear(&samples, rate, wav::OUTPUT_SAMPLE_RATE);
            let added = samples.len();
            let chunk = AudioChunk {
                samples,
                sample_rate: wav::OUTPUT_SAMPLE_RATE,
            };
            if !sink(chunk) {
                stats.cancelled = true;
                break;
            }
            stats.chunks += 1;
            stats.samples += added;
        }
        Ok(stats)
    }
}
