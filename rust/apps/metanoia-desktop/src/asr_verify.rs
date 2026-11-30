//! Whisper-tiny "verifier" for voice cloning: model provisioning, the injectable
//! [`Transcriber`] / [`AsrProvider`] seams, the background job state behind the wizard's
//! Auto-transcribe / Verify, and the "Check voices" batch over registered clones.
//!
//! Qwen3-TTS clones stammer when the reference transcript does not match the reference audio, so
//! the wizard runs Whisper on the trimmed selection and compares (see `metanoia_asr::verify`).
//! Inference runs on a worker thread; the UI only polls. Tests inject a fake provider, so no
//! model is needed in CI.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use metanoia_asr::verify::{edge_activity, verify, Hint, Verdict, Verification, VerifyConfig};
use metanoia_asr::{resample_audio, AsrEngine, TranscribeOptions, WhisperAsr, WordTimestamp};
use metanoia_media::{ensure_model_file, model_is_present, ModelFile, ReqwestHttpClient};

/// Pinned Whisper tiny (multilingual, Q8_0) from candle's published `lmz/candle-whisper` repo.
pub const WHISPER_MODEL: ModelFile = ModelFile {
    name: "model-tiny-q80.gguf",
    url: "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/model-tiny-q80.gguf",
    sha256: "edcc907db61aef092f1244dc1e53c55056b472be343e9bbb4dc12ebd4740392f",
    size: 41_841_632,
};
/// Byte-level BPE tokenizer for [`WHISPER_MODEL`].
pub const WHISPER_TOKENIZER: ModelFile = ModelFile {
    name: "tokenizer-tiny.json",
    url: "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/tokenizer-tiny.json",
    sha256: "dfc530298b6fbed1a97c6472c575b026453706e2a204c7f7038f2c9d208b0759",
    size: 2_480_452,
};

/// Where the Whisper files live: `<data_dir>/models/whisper`.
pub fn whisper_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models").join("whisper")
}

/// Total bytes of the one-time download, for the "downloads N MB" hint.
pub fn whisper_download_mb() -> u64 {
    (WHISPER_MODEL.size + WHISPER_TOKENIZER.size).div_ceil(1_000_000)
}

/// What the worker is doing right now (shown as progress text).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Stage {
    #[default]
    Idle,
    Downloading {
        done: u64,
        total: u64,
    },
    Loading,
    Listening,
}

impl Stage {
    pub fn label(self) -> String {
        match self {
            Stage::Idle => String::new(),
            Stage::Downloading { done, total } => {
                let pct = (done * 100).checked_div(total).unwrap_or(0);
                format!("Downloading speech model {pct}%")
            }
            Stage::Loading => "Loading speech model...".into(),
            Stage::Listening => "Listening to the clip...".into(),
        }
    }
}

/// Speech-to-text over 16 kHz mono audio; returns word timings relative to the audio start.
pub trait Transcriber: Send + Sync {
    /// `language` is a Whisper code ("en", "el", ...); `None` lets the model guess.
    fn transcribe(
        &self,
        audio_16k: &[f32],
        language: Option<&str>,
    ) -> Result<Vec<WordTimestamp>, String>;
}

/// Language to force for transcription, from the transcript text: Greek letters -> "el",
/// otherwise English. Whisper tiny's own language guess is unreliable on short clips: it
/// "heard" Welsh in a clean English Dawkins clip (2026-11-30), turning a match into garbage.
pub fn language_hint(text: &str) -> &'static str {
    let greek = text
        .chars()
        .any(|c| ('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c));
    if greek {
        "el"
    } else {
        "en"
    }
}

/// Supplies a [`Transcriber`], downloading/loading the model on first use.
pub trait AsrProvider: Send + Sync {
    /// `true` when `acquire` will not need to download anything.
    fn is_ready(&self) -> bool;
    /// Returns the (cached) transcriber, reporting progress through `on_stage`.
    fn acquire(&self, on_stage: &mut dyn FnMut(Stage)) -> Result<Arc<dyn Transcriber>, String>;
}

struct WhisperTranscriber(WhisperAsr);

impl Transcriber for WhisperTranscriber {
    fn transcribe(
        &self,
        audio_16k: &[f32],
        language: Option<&str>,
    ) -> Result<Vec<WordTimestamp>, String> {
        let opts = TranscribeOptions {
            use_vad: false,
            language: language.map(str::to_string),
            ..TranscribeOptions::default()
        };
        self.0
            .transcribe(audio_16k, &opts)
            .map(|t| t.words)
            .map_err(|e| format!("transcription failed: {e}"))
    }
}

/// Real provider: pinned GGUF in `models/whisper`, loaded once, CPU inference.
#[derive(Debug)]
pub struct WhisperProvider {
    dir: PathBuf,
    loaded: Mutex<Option<Arc<dyn Transcriber>>>,
}

impl std::fmt::Debug for dyn Transcriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Transcriber")
    }
}

impl WhisperProvider {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            loaded: Mutex::new(None),
        }
    }
}

impl AsrProvider for WhisperProvider {
    fn is_ready(&self) -> bool {
        model_is_present(&self.dir, &WHISPER_MODEL)
            && model_is_present(&self.dir, &WHISPER_TOKENIZER)
    }

    fn acquire(&self, on_stage: &mut dyn FnMut(Stage)) -> Result<Arc<dyn Transcriber>, String> {
        if let Some(t) = self.loaded.lock().map_err(|e| e.to_string())?.as_ref() {
            return Ok(Arc::clone(t));
        }
        let http = ReqwestHttpClient::new(60).map_err(|e| format!("network setup failed: {e}"))?;
        let total = WHISPER_MODEL.size + WHISPER_TOKENIZER.size;
        let mut base = 0u64;
        let mut paths = Vec::new();
        for file in [&WHISPER_MODEL, &WHISPER_TOKENIZER] {
            let b = base;
            let present = model_is_present(&self.dir, file);
            let path = ensure_model_file(&http, &self.dir, file, &mut |done, _| {
                if !present {
                    on_stage(Stage::Downloading {
                        done: b + done,
                        total,
                    });
                }
            })
            .map_err(|e| format!("could not download the speech model: {e}"))?;
            base += file.size;
            paths.push(path);
        }
        on_stage(Stage::Loading);
        let asr = WhisperAsr::from_gguf_with_tokenizer_cpu(&paths[0], &paths[1])
            .map_err(|e| format!("could not load the speech model: {e}"))?;
        let t: Arc<dyn Transcriber> = Arc::new(WhisperTranscriber(asr));
        *self.loaded.lock().map_err(|e| e.to_string())? = Some(Arc::clone(&t));
        Ok(t)
    }
}

/// Identifies which trimmed selection of which clip an analysis belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelKey {
    clip_len: usize,
    start_ms: u32,
    end_ms: u32,
}

impl SelKey {
    pub fn new(clip_len: usize, trim_start: f32, trim_end: f32) -> Self {
        Self {
            clip_len,
            start_ms: (trim_start.max(0.0) * 1000.0).round() as u32,
            end_ms: (trim_end.max(0.0) * 1000.0).round() as u32,
        }
    }
}

/// What Whisper heard in a selection.
#[derive(Debug, Clone)]
pub struct Heard {
    pub key: SelKey,
    pub words: Vec<WordTimestamp>,
    pub duration_s: f64,
    pub start_active: bool,
    pub end_active: bool,
}

impl Heard {
    /// Compares `transcript` against what was heard.
    pub fn verify(&self, transcript: &str) -> Verification {
        verify(
            transcript,
            &self.words,
            &VerifyConfig {
                clip_duration_s: self.duration_s,
                start_active: self.start_active,
                end_active: self.end_active,
                ..VerifyConfig::default()
            },
        )
    }

    /// The heard words joined into transcript text (drops a hallucinated tail).
    pub fn text(&self) -> String {
        let limit = self.duration_s - 0.1;
        self.words
            .iter()
            .filter(|w| !(w.start_s >= limit && w.end_s - w.start_s < 0.05))
            .map(|w| w.word.trim())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

// TODO(tts-self-qa): re-transcribe generated narration with this same `Transcriber` and score it
// against the verse text (`Heard::verify`) so garbled or truncated TTS output is caught and the
// verse regenerated automatically. Needs only a hook after synthesis; no new model.

/// Transcribes `samples_24k` (24 kHz mono) and notes whether speech touches the clip edges.
pub fn analyse(
    transcriber: &dyn Transcriber,
    key: SelKey,
    samples_24k: &[f32],
    language: Option<&str>,
) -> Result<Heard, String> {
    let audio_16k = resample_audio(samples_24k, 24_000, 16_000);
    let (start_active, end_active) = edge_activity(&audio_16k, 16_000, 50);
    let words = transcriber.transcribe(&audio_16k, language)?;
    Ok(Heard {
        key,
        words,
        duration_s: audio_16k.len() as f64 / 16_000.0,
        start_active,
        end_active,
    })
}

/// What a background job should do once the transcript is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// Fill the transcript box with what was heard.
    Transcribe,
    /// Only compare (cache what was heard).
    Verify,
}

struct Job {
    kind: JobKind,
    key: SelKey,
    rx: mpsc::Receiver<Result<Heard, String>>,
}

/// Debounce between a selection change and the automatic verification run.
pub const DEBOUNCE: Duration = Duration::from_millis(400);

/// Wizard-side verifier state: provider, running job, cache of what was heard.
pub struct AsrState {
    provider: Option<Arc<dyn AsrProvider>>,
    injected: bool,
    job: Option<Job>,
    stage: Arc<Mutex<Stage>>,
    heard: Option<Heard>,
    verification: Option<(String, SelKey, Verification)>,
    seen: Option<(SelKey, Instant)>,
    /// Last error (model download failed, ...), shown inline.
    pub error: Option<String>,
    /// Transcript text produced by a finished Auto-transcribe, taken by the caller.
    fill: Option<String>,
}

impl std::fmt::Debug for AsrState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsrState")
            .field("busy", &self.job.is_some())
            .field("has_heard", &self.heard.is_some())
            .finish_non_exhaustive()
    }
}

impl AsrState {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            provider: Some(Arc::new(WhisperProvider::new(whisper_dir(data_dir)))),
            injected: false,
            job: None,
            stage: Arc::new(Mutex::new(Stage::Idle)),
            heard: None,
            verification: None,
            seen: None,
            error: None,
            fill: None,
        }
    }

    /// Points the default provider at a new data dir (no-op when a provider was injected).
    pub fn set_data_dir(&mut self, data_dir: &Path) {
        if !self.injected {
            self.provider = Some(Arc::new(WhisperProvider::new(whisper_dir(data_dir))));
        }
    }

    /// Replaces the provider (tests inject a fake; no model needed).
    pub fn set_provider(&mut self, provider: Arc<dyn AsrProvider>) {
        self.provider = Some(provider);
        self.injected = true;
    }

    pub fn provider(&self) -> Option<Arc<dyn AsrProvider>> {
        self.provider.clone()
    }

    pub fn model_ready(&self) -> bool {
        self.provider.as_ref().is_some_and(|p| p.is_ready())
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn stage(&self) -> Stage {
        self.stage.lock().map_or(Stage::Idle, |s| *s)
    }

    /// Forgets everything about the previous clip/selection.
    pub fn reset(&mut self) {
        self.heard = None;
        self.verification = None;
        self.seen = None;
        self.error = None;
        self.fill = None;
        // A running job's result is dropped by key mismatch / dropped receiver.
        self.job = None;
    }

    /// Latest verification for `transcript` on selection `key`, if what was heard is current.
    pub fn verification(&self, transcript: &str, key: SelKey) -> Option<&Verification> {
        self.verification
            .as_ref()
            .filter(|(t, k, _)| t == transcript && *k == key)
            .map(|(_, _, v)| v)
    }

    pub fn heard_for(&self, key: SelKey) -> Option<&Heard> {
        self.heard.as_ref().filter(|h| h.key == key)
    }

    /// Takes the text a finished Auto-transcribe wants in the transcript box.
    pub fn take_fill(&mut self) -> Option<String> {
        self.fill.take()
    }

    /// Starts a background job on the selection (no-op when one is running).
    pub fn start(
        &mut self,
        kind: JobKind,
        key: SelKey,
        samples_24k: Vec<f32>,
        language: &'static str,
        ctx: &egui::Context,
    ) {
        if let Some(job) = &mut self.job {
            if kind == JobKind::Transcribe {
                job.kind = kind;
            }
            return;
        }
        let Some(provider) = self.provider.clone() else {
            self.error = Some("Speech model unavailable.".into());
            return;
        };
        self.error = None;
        let stage = Arc::clone(&self.stage);
        let ctx_bg = ctx.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let set = {
            let stage = Arc::clone(&stage);
            move |s: Stage| {
                if let Ok(mut g) = stage.lock() {
                    *g = s;
                }
            }
        };
        set(Stage::Loading);
        let ctx_progress = ctx.clone();
        let spawned = thread::Builder::new()
            .name("metanoia-asr".into())
            .spawn(move || {
                let mut last_repaint = Instant::now();
                let res = provider
                    .acquire(&mut |s| {
                        set(s);
                        if last_repaint.elapsed() > Duration::from_millis(100) {
                            last_repaint = Instant::now();
                            ctx_progress.request_repaint();
                        }
                    })
                    .and_then(|t| {
                        set(Stage::Listening);
                        ctx_progress.request_repaint();
                        analyse(t.as_ref(), key, &samples_24k, Some(language))
                    });
                set(Stage::Idle);
                let _ = tx.send(res);
                ctx_bg.request_repaint();
            });
        match spawned {
            Ok(_) => self.job = Some(Job { kind, key, rx }),
            Err(e) => self.error = Some(format!("could not start speech job: {e}")),
        }
    }

    /// Collects a finished job. Returns `true` when state changed.
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("speech job ended unexpectedly".into()),
        };
        let (kind, key) = (job.kind, job.key);
        self.job = None;
        match result {
            Ok(heard) => {
                if kind == JobKind::Transcribe {
                    self.fill = Some(heard.text());
                }
                let _ = key;
                self.heard = Some(heard);
                self.verification = None;
            }
            Err(e) => self.error = Some(e),
        }
        true
    }

    /// Per-frame driver: debounces selection changes, auto-starts a verify run when the model is
    /// already on disk, and (re)computes the verdict for `transcript`.
    ///
    /// `samples` yields the current selection (24 kHz) only when a run actually starts.
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        key: SelKey,
        transcript: &str,
        samples: impl FnOnce() -> Vec<f32>,
    ) {
        self.poll();
        if self.heard_for(key).is_none() && self.job.is_none() && self.error.is_none() {
            match self.seen {
                Some((k, _)) if k == key => {}
                _ => self.seen = Some((key, Instant::now())),
            }
            if self.model_ready() {
                let since = self.seen.map_or(Duration::ZERO, |(_, t)| t.elapsed());
                if since >= DEBOUNCE {
                    self.start(
                        JobKind::Verify,
                        key,
                        samples(),
                        language_hint(transcript),
                        ctx,
                    );
                } else {
                    ctx.request_repaint_after(DEBOUNCE - since);
                }
            }
        }
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let text = transcript.trim();
        if text.is_empty() {
            self.verification = None;
            return;
        }
        if let Some(h) = self.heard.as_ref().filter(|h| h.key == key) {
            let stale =
                !matches!(&self.verification, Some((t, k, _)) if t == transcript && *k == key);
            if stale {
                self.verification = Some((transcript.to_string(), key, h.verify(text)));
            }
        }
    }
}

/// A transcriber that always returns the same words (injection seam for tests and demos).
#[derive(Debug, Clone)]
pub struct StaticTranscriber(pub Vec<WordTimestamp>);

impl Transcriber for StaticTranscriber {
    fn transcribe(&self, _: &[f32], _: Option<&str>) -> Result<Vec<WordTimestamp>, String> {
        Ok(self.0.clone())
    }
}

/// A provider that hands out a [`StaticTranscriber`]; no model, no network.
#[derive(Debug, Clone)]
pub struct StaticProvider {
    pub words: Vec<WordTimestamp>,
    /// What `is_ready` reports (the real provider is "ready" once the model is on disk).
    pub ready: bool,
}

impl AsrProvider for StaticProvider {
    fn is_ready(&self) -> bool {
        self.ready
    }

    fn acquire(&self, _: &mut dyn FnMut(Stage)) -> Result<Arc<dyn Transcriber>, String> {
        Ok(Arc::new(StaticTranscriber(self.words.clone())))
    }
}

// ------------------------------------------------------------------ Check voices

/// Result for one registered voice.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceCheck {
    pub id: String,
    pub label: String,
    pub outcome: VoiceOutcome,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VoiceOutcome {
    Verified {
        verdict: Verdict,
        wer: f64,
        hints: Vec<String>,
    },
    NoTranscript,
    NoAudio(String),
    Failed(String),
}

impl VoiceCheck {
    /// One line for the report, e.g. `jordan: Match (WER 3%)`.
    pub fn summary(&self) -> String {
        let what = match &self.outcome {
            VoiceOutcome::Verified { verdict, wer, .. } => {
                let v = match verdict {
                    Verdict::Match => "Match",
                    Verdict::Close => "Close",
                    Verdict::Mismatch => "Mismatch",
                };
                format!("{v} (WER {:.0}%)", wer * 100.0)
            }
            VoiceOutcome::NoTranscript => "no transcript stored".into(),
            VoiceOutcome::NoAudio(e) => format!("no audio ({e})"),
            VoiceOutcome::Failed(e) => format!("check failed ({e})"),
        };
        format!("{}: {what}", self.label)
    }

    pub fn verdict(&self) -> Option<Verdict> {
        match &self.outcome {
            VoiceOutcome::Verified { verdict, .. } => Some(*verdict),
            _ => None,
        }
    }
}

/// One clone to check: registered id/label plus reference audio and stored transcript.
#[derive(Debug, Clone)]
pub struct VoiceToCheck {
    pub id: String,
    pub label: String,
    pub audio: Option<PathBuf>,
    pub text: Option<String>,
}

/// Verifies one voice's reference audio against its stored transcript (read-only).
pub fn check_voice(transcriber: &dyn Transcriber, voice: &VoiceToCheck) -> VoiceCheck {
    let outcome = (|| {
        let text = voice.text.as_deref().map(str::trim).unwrap_or_default();
        if text.is_empty() {
            return VoiceOutcome::NoTranscript;
        }
        let Some(path) = &voice.audio else {
            return VoiceOutcome::NoAudio("no reference clip".into());
        };
        let clip = match metanoia_media::read_clip_samples(path) {
            Ok(c) => c,
            Err(e) => return VoiceOutcome::NoAudio(e.to_string()),
        };
        let key = SelKey::new(clip.samples.len(), 0.0, 0.0);
        match analyse(transcriber, key, &clip.samples, Some(language_hint(text))) {
            Ok(heard) => {
                let v = heard.verify(text);
                VoiceOutcome::Verified {
                    verdict: v.verdict,
                    wer: v.wer,
                    hints: v.hints.iter().map(|h: &Hint| h.message(0.0)).collect(),
                }
            }
            Err(e) => VoiceOutcome::Failed(e),
        }
    })();
    VoiceCheck {
        id: voice.id.clone(),
        label: voice.label.clone(),
        outcome,
    }
}

/// Background "Check voices" run.
#[derive(Default)]
pub struct VoiceCheckState {
    rx: Option<mpsc::Receiver<VoiceCheckMsg>>,
    /// `(done, total)` while running.
    pub progress: Option<(usize, usize)>,
    /// Finished results (kept until the next run).
    pub results: Vec<VoiceCheck>,
    pub error: Option<String>,
    /// Whether a run has been started at least once (to show an empty-state line).
    pub ran: bool,
}

enum VoiceCheckMsg {
    Progress(usize, usize),
    Result(VoiceCheck),
    Failed(String),
    Done,
}

impl std::fmt::Debug for VoiceCheckState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceCheckState")
            .field("running", &self.rx.is_some())
            .field("results", &self.results.len())
            .finish()
    }
}

impl VoiceCheckState {
    pub fn is_running(&self) -> bool {
        self.rx.is_some()
    }

    /// Starts checking `voices` on a worker thread (download/load happens first if needed).
    pub fn start(
        &mut self,
        provider: Arc<dyn AsrProvider>,
        voices: Vec<VoiceToCheck>,
        ctx: &egui::Context,
    ) {
        if self.rx.is_some() {
            return;
        }
        self.results.clear();
        self.error = None;
        self.ran = true;
        self.progress = Some((0, voices.len()));
        let (tx, rx) = mpsc::channel();
        let ctx_bg = ctx.clone();
        let total = voices.len();
        let spawned = thread::Builder::new()
            .name("metanoia-check-voices".into())
            .spawn(move || {
                let t = match provider.acquire(&mut |_| {}) {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = tx.send(VoiceCheckMsg::Failed(e));
                        ctx_bg.request_repaint();
                        return;
                    }
                };
                for (i, v) in voices.iter().enumerate() {
                    let _ = tx.send(VoiceCheckMsg::Progress(i, total));
                    ctx_bg.request_repaint();
                    let _ = tx.send(VoiceCheckMsg::Result(check_voice(t.as_ref(), v)));
                    ctx_bg.request_repaint();
                }
                let _ = tx.send(VoiceCheckMsg::Done);
                ctx_bg.request_repaint();
            });
        match spawned {
            Ok(_) => self.rx = Some(rx),
            Err(e) => {
                self.progress = None;
                self.error = Some(format!("could not start check: {e}"));
            }
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(VoiceCheckMsg::Progress(i, n)) => self.progress = Some((i, n)),
                Ok(VoiceCheckMsg::Result(r)) => {
                    if let Some((_, n)) = self.progress {
                        self.progress = Some((self.results.len() + 1, n));
                    }
                    self.results.push(r);
                }
                Ok(VoiceCheckMsg::Failed(e)) => {
                    self.error = Some(e);
                    finished = true;
                }
                Ok(VoiceCheckMsg::Done) => finished = true,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.rx = None;
            self.progress = None;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    use super::StaticProvider as FakeProvider;
    use super::StaticTranscriber as FakeT;

    fn words(text: &str) -> Vec<WordTimestamp> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, w)| WordTimestamp {
                word: w.into(),
                start_s: 0.3 + i as f64 * 0.3,
                end_s: 0.55 + i as f64 * 0.3,
                prob: 0.9,
            })
            .collect()
    }

    fn voice(dir: &Path, name: &str, text: Option<&str>, with_audio: bool) -> VoiceToCheck {
        let path = dir.join(format!("{name}.wav"));
        if with_audio {
            let samples = vec![0.0f32; 24_000 * 3];
            metanoia_media::trim_and_write_wav(&samples, 0.0, 3.0, &path).unwrap();
        }
        VoiceToCheck {
            id: name.into(),
            label: name.into(),
            audio: with_audio.then_some(path),
            text: text.map(str::to_string),
        }
    }

    #[test]
    fn check_voice_reports_match_mismatch_and_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let t = FakeT(words("hello there world"));
        let ok = check_voice(
            &t,
            &voice(dir.path(), "ok", Some("Hello there, world."), true),
        );
        assert_eq!(ok.verdict(), Some(Verdict::Match));
        assert!(ok.summary().contains("Match"));

        let bad = check_voice(
            &t,
            &voice(
                dir.path(),
                "bad",
                Some("something else entirely different"),
                true,
            ),
        );
        assert_eq!(bad.verdict(), Some(Verdict::Mismatch));

        let none = check_voice(&t, &voice(dir.path(), "none", None, true));
        assert_eq!(none.outcome, VoiceOutcome::NoTranscript);

        let noaudio = check_voice(&t, &voice(dir.path(), "na", Some("hi"), false));
        assert!(matches!(noaudio.outcome, VoiceOutcome::NoAudio(_)));
    }

    #[test]
    fn check_voice_flags_audio_continuing_past_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let t = FakeT(words(
            "look around and see what bugs you in your room and then it keeps going for a while",
        ));
        let r = check_voice(
            &t,
            &voice(
                dir.path(),
                "j",
                Some("Look around and see what bugs you in your room"),
                true,
            ),
        );
        assert_eq!(r.verdict(), Some(Verdict::Mismatch));
        match r.outcome {
            VoiceOutcome::Verified { hints, .. } => {
                assert!(
                    hints[0].contains("keeps talking after your transcript ends"),
                    "{hints:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn voice_check_state_runs_in_background_and_collects() {
        let dir = tempfile::tempdir().unwrap();
        let voices = vec![
            voice(dir.path(), "a", Some("hello there world"), true),
            voice(dir.path(), "b", None, true),
        ];
        let provider: Arc<dyn AsrProvider> = Arc::new(FakeProvider {
            words: words("hello there world"),
            ready: true,
        });
        let mut st = VoiceCheckState::default();
        st.start(provider, voices, &egui::Context::default());
        for _ in 0..200 {
            st.poll();
            if !st.is_running() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!st.is_running());
        assert_eq!(st.results.len(), 2);
        assert_eq!(st.results[0].verdict(), Some(Verdict::Match));
        assert_eq!(st.results[1].outcome, VoiceOutcome::NoTranscript);
    }

    #[test]
    fn asr_state_debounces_then_verifies_and_transcribes() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AsrState::new(dir.path());
        st.set_provider(Arc::new(FakeProvider {
            words: words("hello there world"),
            ready: true,
        }));
        let ctx = egui::Context::default();
        let key = SelKey::new(1000, 0.0, 3.0);
        // First tick only arms the debounce.
        st.tick(&ctx, key, "hello there world", || vec![0.0; 24_000 * 3]);
        assert!(!st.is_busy());
        thread::sleep(DEBOUNCE + Duration::from_millis(50));
        st.tick(&ctx, key, "hello there world", || vec![0.0; 24_000 * 3]);
        assert!(st.is_busy());
        for _ in 0..200 {
            st.tick(&ctx, key, "hello there world", Vec::new);
            if !st.is_busy() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let v = st.verification("hello there world", key).expect("verified");
        assert_eq!(v.verdict, Verdict::Match);
        // A different transcript re-verifies instantly from the cache.
        st.tick(&ctx, key, "hello there", Vec::new);
        assert!(st.verification("hello there", key).is_some());
        // New selection key -> old analysis no longer applies.
        let other = SelKey::new(1000, 0.0, 2.0);
        assert!(st.heard_for(other).is_none());
    }

    #[test]
    fn missing_model_never_auto_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = AsrState::new(dir.path());
        assert!(!st.model_ready());
        let ctx = egui::Context::default();
        let key = SelKey::new(10, 0.0, 1.0);
        st.tick(&ctx, key, "hi", Vec::new);
        thread::sleep(DEBOUNCE + Duration::from_millis(50));
        st.tick(&ctx, key, "hi", Vec::new);
        assert!(!st.is_busy());
    }

    #[test]
    fn stage_labels() {
        assert_eq!(
            Stage::Downloading {
                done: 50,
                total: 200
            }
            .label(),
            "Downloading speech model 25%"
        );
        assert_eq!(whisper_download_mb(), 45);
    }

    #[test]
    fn whisper_dir_is_under_models() {
        assert!(whisper_dir(Path::new("/x")).ends_with("models/whisper"));
    }
}

#[cfg(test)]
mod language_tests {
    use super::language_hint;

    #[test]
    fn transcripts_pick_the_language_whisper_must_use() {
        assert_eq!(
            language_hint("Of course, there are other sorts of truths"),
            "en"
        );
        assert_eq!(language_hint("Ἐν ἀρχῇ ἦν ὁ λόγος"), "el");
        assert_eq!(language_hint("Ἀγαπητοί, ἀγαπῶμεν ἀλλήλους"), "el");
        // Empty transcript (auto-transcribe): English, not the model's unreliable guess.
        assert_eq!(language_hint(""), "en");
    }
}
