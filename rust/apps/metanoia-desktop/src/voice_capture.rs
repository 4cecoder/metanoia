//! Voice capture helpers for the Voice tab:
//! - Off-thread URL grab (`metanoia-media::MediaService::grab_clip`)
//! - Off-thread local file import (`metanoia-media::MediaService::import_bytes`)
//! - Background `cpal` microphone recorder with live level meter and graceful headless fallback
//! - Waveform clip state, `suggest_clip` integration, and consent-gated clone persistence

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use metanoia_media::{
    media_kind_from_extension, read_clip_samples, resample_mono, suggest_clip, trim_and_write_wav,
    waveform_peaks, ClipRange, GrabRequest, MediaService, ReqwestHttpClient, TARGET_SAMPLE_RATE,
};

use crate::tts::{DesktopAudioSink, VoiceCatalog, VoiceEntry};

/// Number of vertical bars rendered in the waveform preview.
pub const WAVEFORM_BUCKETS: usize = 96;

/// Recommended minimum reference-clip length for `suggest_clip`.
pub const SUGGEST_MIN_SECS: f32 = 10.0;

/// Recommended maximum reference-clip length for `suggest_clip`.
pub const SUGGEST_MAX_SECS: f32 = 20.0;

/// Minimum selectable trimmed clip duration in seconds.
const MIN_TRIM_SPAN_SECS: f32 = 0.25;

/// Decoded 24 kHz mono audio clip ready for waveform trimming and clone registration.
#[derive(Debug, Clone)]
pub struct LoadedClip {
    pub samples_24k: Vec<f32>,
    pub peaks: Vec<f32>,
    pub duration_secs: f32,
    pub source_label: String,
    pub suggested_name: Option<String>,
    pub trim_start: f32,
    pub trim_end: f32,
}

impl LoadedClip {
    pub fn from_samples(
        samples_24k: Vec<f32>,
        source_label: String,
        suggested_name: Option<String>,
    ) -> Self {
        let duration_secs = samples_24k.len() as f32 / TARGET_SAMPLE_RATE as f32;
        let peaks = waveform_peaks(&samples_24k, WAVEFORM_BUCKETS);
        let mut clip = Self {
            samples_24k,
            peaks,
            duration_secs,
            source_label,
            suggested_name,
            trim_start: 0.0,
            trim_end: duration_secs,
        };
        if duration_secs > SUGGEST_MAX_SECS {
            clip.apply_suggest_clip();
        }
        clip
    }

    /// Runs `metanoia_media::suggest_clip` to select the cleanest 10-20s speech span.
    pub fn apply_suggest_clip(&mut self) {
        let (start, end) = suggest_clip(&self.samples_24k, SUGGEST_MIN_SECS, SUGGEST_MAX_SECS);
        self.trim_start = start;
        self.trim_end = end;
        self.clamp_trim();
    }

    /// Ensures `0.0 <= trim_start < trim_end <= duration_secs`.
    pub fn clamp_trim(&mut self) {
        if self.duration_secs <= 0.0 {
            self.trim_start = 0.0;
            self.trim_end = 0.0;
            return;
        }
        let min_span = MIN_TRIM_SPAN_SECS.min(self.duration_secs);
        self.trim_start = self
            .trim_start
            .clamp(0.0, (self.duration_secs - min_span).max(0.0));
        self.trim_end = self
            .trim_end
            .clamp(self.trim_start + min_span, self.duration_secs);
    }

    pub fn trimmed_duration(&self) -> f32 {
        (self.trim_end - self.trim_start).max(0.0)
    }
}

/// Synchronously import an audio file via `metanoia-media::MediaService::import_bytes`.
pub fn import_file_sync(path: &Path, cache_dir: &Path) -> Result<LoadedClip, String> {
    if path.as_os_str().is_empty() {
        return Err("Enter a path to an audio file.".to_string());
    }
    if !path.is_file() {
        return Err(format!("Audio file not found: {}", path.display()));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("imported-audio")
        .to_string();
    let suggested_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.replace(['_', '-'], " "));
    let kind = path
        .extension()
        .and_then(|e| e.to_str())
        .map(media_kind_from_extension);

    let service = MediaService::offline(cache_dir);
    let handoff = service
        .import_bytes(&label, &bytes, kind, ClipRange::default())
        .map_err(|e| format!("Import failed: {e}"))?;
    let clip = read_clip_samples(&handoff.wav_path)
        .map_err(|e| format!("Failed to load imported clip: {e}"))?;
    if clip.samples.is_empty() {
        return Err("Imported audio contained no samples.".to_string());
    }
    Ok(LoadedClip::from_samples(
        clip.samples,
        label,
        suggested_name,
    ))
}

/// Synchronously grab an audio clip from a YouTube or direct media URL.
pub fn grab_url_sync(url: &str, cache_dir: &Path) -> Result<LoadedClip, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Enter a media or YouTube URL.".to_string());
    }
    let service = MediaService::new(ReqwestHttpClient::default(), cache_dir);
    let req = GrabRequest::new(trimmed);
    let handoff = service
        .grab_clip(&req)
        .map_err(|e| format!("Grab failed: {e}"))?;
    let clip = read_clip_samples(&handoff.wav_path)
        .map_err(|e| format!("Failed to load grabbed clip: {e}"))?;
    if clip.samples.is_empty() {
        return Err("Grabbed media contained no audio samples.".to_string());
    }
    let label = handoff
        .title
        .clone()
        .unwrap_or_else(|| handoff.source_url.clone());
    Ok(LoadedClip::from_samples(clip.samples, label, handoff.title))
}

/// Mix interleaved `f32` frames down to mono.
pub fn mix_f32_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    if ch == 1 {
        return interleaved
            .iter()
            .map(|&s| {
                if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect();
    }
    let frames = interleaved.len() / ch;
    let mut out = Vec::with_capacity(frames);
    let inv = 1.0 / ch as f32;
    for frame in interleaved.chunks_exact(ch) {
        let sum: f32 = frame
            .iter()
            .map(|&s| if s.is_finite() { s } else { 0.0 })
            .sum();
        out.push((sum * inv).clamp(-1.0, 1.0));
    }
    out
}

/// Mix interleaved `i16` frames down to mono `f32` in `[-1.0, 1.0]`.
pub fn mix_i16_to_mono(interleaved: &[i16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let inv = 1.0 / (ch as f32 * f32::from(i16::MAX));
    let frames = interleaved.len() / ch;
    let mut out = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(ch) {
        let sum: f32 = frame.iter().map(|&s| f32::from(s)).sum();
        out.push((sum * inv).clamp(-1.0, 1.0));
    }
    out
}

/// Mix interleaved `u16` frames down to mono `f32` in `[-1.0, 1.0]`.
pub fn mix_u16_to_mono(interleaved: &[u16], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let inv = 1.0 / (ch as f32 * 32768.0);
    let frames = interleaved.len() / ch;
    let mut out = Vec::with_capacity(frames);
    for frame in interleaved.chunks_exact(ch) {
        let sum: f32 = frame.iter().map(|&s| f32::from(s) - 32768.0).sum();
        out.push((sum * inv).clamp(-1.0, 1.0));
    }
    out
}

/// Compute normalized RMS level in `[0.0, 1.0]` for a buffer of mono samples.
pub fn rms_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = if s.is_finite() { f64::from(s) } else { 0.0 };
            v * v
        })
        .sum();
    ((sum_sq / samples.len() as f64).sqrt() as f32).clamp(0.0, 1.0)
}

/// Convert a user-entered voice name into a safe filename slug.
pub fn slugify_voice_name(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_sep = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !slug.is_empty() {
            slug.push('_');
            prev_sep = true;
        }
    }
    while slug.ends_with('_') {
        slug.pop();
    }
    if slug.is_empty() {
        "voice_clone".to_string()
    } else {
        slug
    }
}

/// Live microphone recorder running a `cpal` input stream on a background thread.
pub struct MicRecorder {
    stop_flag: Arc<AtomicBool>,
    level_bits: Arc<AtomicU32>,
    started_at: Instant,
    result_rx: mpsc::Receiver<Result<(Vec<f32>, u32), String>>,
    handle: Option<JoinHandle<()>>,
}

impl fmt::Debug for MicRecorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MicRecorder")
            .field("elapsed_secs", &self.elapsed_secs())
            .field("live_level", &self.live_level())
            .finish_non_exhaustive()
    }
}

impl MicRecorder {
    /// Start capturing audio from the default system microphone on a background thread.
    /// Returns `Err` cleanly in headless or no-microphone environments without panicking.
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let level_bits = Arc::new(AtomicU32::new(0));
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let (result_tx, result_rx) = mpsc::sync_channel::<Result<(Vec<f32>, u32), String>>(1);

        let stop_bg = Arc::clone(&stop_flag);
        let level_bg = Arc::clone(&level_bits);

        let handle = thread::Builder::new()
            .name("metanoia-mic".to_string())
            .spawn(move || {
                run_mic_capture_thread(stop_bg, level_bg, ctx, init_tx, result_tx);
            })
            .map_err(|e| format!("Failed to spawn mic capture thread: {e}"))?;

        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(_sample_rate)) => Ok(Self {
                stop_flag,
                level_bits,
                started_at: Instant::now(),
                result_rx,
                handle: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::SeqCst);
                let _ = handle.join();
                Err("Timed out initializing microphone input.".to_string())
            }
        }
    }

    pub fn elapsed_secs(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32()
    }

    pub fn live_level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }

    /// Stop recording, resample captured audio to 24 kHz mono, and return a [`LoadedClip`].
    pub fn stop(mut self) -> Result<LoadedClip, String> {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let (mono, src_rate) = self
            .result_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "Microphone recording did not return audio.".to_string())??;
        if mono.is_empty() {
            return Err("No audio was captured from the microphone.".to_string());
        }
        let resampled = resample_mono(&mono, src_rate, TARGET_SAMPLE_RATE);
        Ok(LoadedClip::from_samples(
            resampled,
            "Microphone recording".to_string(),
            Some("Mic Voice".to_string()),
        ))
    }
}

impl Drop for MicRecorder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_mic_capture_thread(
    stop_flag: Arc<AtomicBool>,
    level_bits: Arc<AtomicU32>,
    ctx: egui::Context,
    init_tx: mpsc::SyncSender<Result<u32, String>>,
    result_tx: mpsc::SyncSender<Result<(Vec<f32>, u32), String>>,
) {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
        let _ = init_tx.send(Err("No microphone input device available.".to_string()));
        return;
    };
    let config = match device.default_input_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            let _ = init_tx.send(Err(format!("Microphone config unavailable: {err}")));
            return;
        }
    };

    let sample_rate = config.sample_rate().0;
    let channels = usize::from(config.channels()).max(1);
    let sample_format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();

    let captured = Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
    let cap_cb = Arc::clone(&captured);
    let level_cb = Arc::clone(&level_bits);
    let ctx_cb = ctx.clone();

    let push_mono = move |mono: Vec<f32>| {
        if mono.is_empty() {
            return;
        }
        let lvl = rms_level(&mono);
        level_cb.store(lvl.to_bits(), Ordering::Relaxed);
        if let Ok(mut buf) = cap_cb.lock() {
            buf.extend_from_slice(&mono);
        }
        ctx_cb.request_repaint();
    };

    let err_fn = |_err: cpal::StreamError| {};

    let stream = match sample_format {
        cpal::SampleFormat::F32 => {
            let push = push_mono;
            device.build_input_stream(
                &stream_config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    push(mix_f32_to_mono(data, channels));
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let push = push_mono;
            device.build_input_stream(
                &stream_config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    push(mix_i16_to_mono(data, channels));
                },
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let push = push_mono;
            device.build_input_stream(
                &stream_config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    push(mix_u16_to_mono(data, channels));
                },
                err_fn,
                None,
            )
        }
        other => {
            let _ = init_tx.send(Err(format!("Unsupported mic sample format: {other:?}")));
            return;
        }
    };

    let stream = match stream {
        Ok(s) => s,
        Err(err) => {
            let _ = init_tx.send(Err(format!("Failed to open microphone stream: {err}")));
            return;
        }
    };

    if let Err(err) = stream.play() {
        let _ = init_tx.send(Err(format!("Failed to start microphone stream: {err}")));
        return;
    }

    let _ = init_tx.send(Ok(sample_rate));

    while !stop_flag.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(25));
    }

    drop(stream);

    let samples = match captured.lock() {
        Ok(mut guard) => std::mem::take(&mut *guard),
        Err(_) => Vec::new(),
    };
    let _ = result_tx.send(Ok((samples, sample_rate)));
}

/// Interactive state for the Voice tab's capture, waveform clip editor, and clone registration.
pub struct VoiceCaptureState {
    pub url_input: String,
    pub file_path_input: String,
    pub voice_name: String,
    pub transcript: String,
    pub consent_checked: bool,
    pub loaded_clip: Option<LoadedClip>,
    pub feedback: Option<(String, bool)>,
    cache_dir: PathBuf,
    clones_dir: PathBuf,
    pending_job: Option<(String, mpsc::Receiver<Result<LoadedClip, String>>)>,
    mic: Option<MicRecorder>,
}

impl fmt::Debug for VoiceCaptureState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceCaptureState")
            .field("url_input", &self.url_input)
            .field("file_path_input", &self.file_path_input)
            .field("voice_name", &self.voice_name)
            .field("consent_checked", &self.consent_checked)
            .field("has_clip", &self.loaded_clip.is_some())
            .field("busy", &self.pending_job.is_some())
            .field("recording", &self.mic.is_some())
            .finish_non_exhaustive()
    }
}

impl VoiceCaptureState {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            url_input: String::new(),
            file_path_input: String::new(),
            voice_name: String::new(),
            transcript: String::new(),
            consent_checked: false,
            loaded_clip: None,
            feedback: None,
            cache_dir: data_dir.join("media_cache"),
            clones_dir: data_dir.join("voices"),
            pending_job: None,
            mic: None,
        }
    }

    /// Reconfigure cache and saved-clones directories (used by `main.rs` and tests).
    pub fn set_data_dir(&mut self, data_dir: &Path) {
        self.cache_dir = data_dir.join("media_cache");
        self.clones_dir = data_dir.join("voices");
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn clones_dir(&self) -> &Path {
        &self.clones_dir
    }

    pub fn is_busy(&self) -> bool {
        self.pending_job.is_some()
    }

    pub fn busy_label(&self) -> Option<&str> {
        self.pending_job.as_ref().map(|(label, _)| label.as_str())
    }

    pub fn is_recording(&self) -> bool {
        self.mic.is_some()
    }

    pub fn mic_elapsed_secs(&self) -> f32 {
        self.mic.as_ref().map_or(0.0, MicRecorder::elapsed_secs)
    }

    pub fn mic_level(&self) -> f32 {
        self.mic.as_ref().map_or(0.0, MicRecorder::live_level)
    }

    /// True only when a clip is loaded, voice name is non-empty, and consent is checked.
    pub fn can_save(&self) -> bool {
        self.consent_checked && self.loaded_clip.is_some() && !self.voice_name.trim().is_empty()
    }

    /// Load a clip directly (used after background jobs or in deterministic tests).
    pub fn set_loaded_clip(&mut self, clip: LoadedClip) {
        if self.voice_name.trim().is_empty() {
            if let Some(suggested) = &clip.suggested_name {
                self.voice_name = suggested.clone();
            }
        }
        let summary = format!(
            "Loaded '{}' ({:.1}s). Trim or click Suggest clip, then confirm consent to save.",
            clip.source_label, clip.duration_secs
        );
        self.loaded_clip = Some(clip);
        self.feedback = Some((summary, false));
    }

    /// Poll any in-flight URL grab or file import job.
    pub fn poll(&mut self) {
        let Some((_, rx)) = &self.pending_job else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(clip)) => {
                self.pending_job = None;
                self.set_loaded_clip(clip);
            }
            Ok(Err(err)) => {
                self.pending_job = None;
                self.feedback = Some((err, true));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending_job = None;
                self.feedback = Some(("Background media task ended unexpectedly.".into(), true));
            }
        }
    }

    /// Start an off-thread `MediaService::grab_clip` job for `self.url_input`.
    pub fn start_url_grab(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        let url = self.url_input.trim().to_string();
        if url.is_empty() {
            self.feedback = Some(("Enter a media or YouTube URL.".into(), true));
            return;
        }
        let cache_dir = self.cache_dir.clone();
        let ctx_bg = ctx.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending_job = Some(("Grabbing audio from URL...".into(), rx));
        self.feedback = None;

        let spawned = thread::Builder::new()
            .name("metanoia-url-grab".into())
            .spawn(move || {
                let res = grab_url_sync(&url, &cache_dir);
                let _ = tx.send(res);
                ctx_bg.request_repaint();
            });
        if let Err(err) = spawned {
            self.pending_job = None;
            self.feedback = Some((format!("Failed to start grab thread: {err}"), true));
        }
    }

    /// Start an off-thread `MediaService::import_bytes` job for `self.file_path_input`.
    pub fn start_file_import(&mut self, ctx: &egui::Context) {
        if self.is_busy() {
            return;
        }
        let raw_path = self.file_path_input.trim().to_string();
        if raw_path.is_empty() {
            self.feedback = Some(("Enter a path to an audio file.".into(), true));
            return;
        }
        let path = PathBuf::from(raw_path);
        let cache_dir = self.cache_dir.clone();
        let ctx_bg = ctx.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending_job = Some(("Importing audio file...".into(), rx));
        self.feedback = None;

        let spawned = thread::Builder::new()
            .name("metanoia-file-import".into())
            .spawn(move || {
                let res = import_file_sync(&path, &cache_dir);
                let _ = tx.send(res);
                ctx_bg.request_repaint();
            });
        if let Err(err) = spawned {
            self.pending_job = None;
            self.feedback = Some((format!("Failed to start import thread: {err}"), true));
        }
    }

    /// Start microphone recording; reports a clean error toast if no mic is available.
    pub fn start_mic(&mut self, ctx: &egui::Context) {
        if self.mic.is_some() {
            return;
        }
        match MicRecorder::start(ctx.clone()) {
            Ok(recorder) => {
                self.mic = Some(recorder);
                self.feedback = Some(("Recording from microphone...".into(), false));
            }
            Err(err) => {
                self.feedback = Some((err, true));
            }
        }
    }

    /// Stop active microphone recording and load the captured clip into the waveform editor.
    pub fn stop_mic(&mut self) {
        let Some(recorder) = self.mic.take() else {
            return;
        };
        match recorder.stop() {
            Ok(clip) => self.set_loaded_clip(clip),
            Err(err) => self.feedback = Some((err, true)),
        }
    }

    /// Trim the loaded clip to `[trim_start, trim_end]`, write a 24 kHz mono WAV,
    /// persist to `VoiceCatalog`, and register with `DesktopAudioSink` if present.
    pub fn save_clone(
        &mut self,
        voices: &mut VoiceCatalog,
        audio_sink: Option<&DesktopAudioSink>,
    ) -> Result<VoiceEntry, String> {
        if !self.consent_checked {
            let err = "Confirm voice cloning consent before saving.".to_string();
            self.feedback = Some((err.clone(), true));
            return Err(err);
        }
        let name = self.voice_name.trim().to_string();
        if name.is_empty() {
            let err = "Voice name cannot be empty.".to_string();
            self.feedback = Some((err.clone(), true));
            return Err(err);
        }
        let Some(clip) = &self.loaded_clip else {
            let err = "Capture or import an audio clip first.".to_string();
            self.feedback = Some((err.clone(), true));
            return Err(err);
        };

        let slug = slugify_voice_name(&name);
        let out_path = self.clones_dir.join(format!("{slug}.wav"));
        let handoff =
            trim_and_write_wav(&clip.samples_24k, clip.trim_start, clip.trim_end, &out_path)
                .map_err(|e| format!("Failed to write trimmed WAV: {e}"))?;

        let ref_text = {
            let t = self.transcript.trim();
            (!t.is_empty()).then(|| t.to_string())
        };

        let entry = voices.register_clone(&name, handoff.wav_path.clone(), ref_text.clone())?;
        if let Some(sink) = audio_sink {
            if let Err(err) = sink.register_voice(&entry.id, &handoff.wav_path, ref_text.as_deref())
            {
                self.feedback = Some((format!("Saved locally; worker: {err}"), true));
            } else {
                self.feedback = Some((
                    format!(
                        "Saved clone '{}' ({:.1}s).",
                        entry.label, handoff.duration_secs
                    ),
                    false,
                ));
            }
        } else {
            self.feedback = Some((
                format!(
                    "Saved clone '{}' ({:.1}s).",
                    entry.label, handoff.duration_secs
                ),
                false,
            ));
        }

        self.voice_name.clear();
        self.transcript.clear();
        self.consent_checked = false;
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn synthetic_speech_clip(silence_head: f32, speech: f32, silence_tail: f32) -> Vec<f32> {
        let sr = TARGET_SAMPLE_RATE as f32;
        let mut out = vec![0.0_f32; (silence_head * sr).round() as usize];
        let speech_n = (speech * sr).round() as usize;
        for i in 0..speech_n {
            let t = i as f32 / sr;
            out.push((t * 240.0 * std::f32::consts::TAU).sin() * 0.35);
        }
        out.extend(std::iter::repeat_n(
            0.0_f32,
            (silence_tail * sr).round() as usize,
        ));
        out
    }

    #[test]
    fn mic_mix_and_rms_helpers_work_across_formats() {
        let mono_f32 = mix_f32_to_mono(&[0.5, -0.5, 0.4, 0.4], 2);
        assert_eq!(mono_f32.len(), 2);
        assert!(mono_f32[0].abs() < 1e-6);
        assert!((mono_f32[1] - 0.4).abs() < 1e-6);

        let mono_i16 = mix_i16_to_mono(&[i16::MAX, i16::MAX, 0, 0], 2);
        assert_eq!(mono_i16.len(), 2);
        assert!((mono_i16[0] - 1.0).abs() < 1e-4);
        assert!(mono_i16[1].abs() < 1e-6);

        let mono_u16 = mix_u16_to_mono(&[32768, 32768, 65535, 65535], 2);
        assert_eq!(mono_u16.len(), 2);
        assert!(mono_u16[0].abs() < 1e-4);
        assert!((mono_u16[1] - 1.0).abs() < 1e-3);

        assert_eq!(rms_level(&[]), 0.0);
        assert!((rms_level(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn slugify_voice_name_sanitizes_punctuation() {
        assert_eq!(
            slugify_voice_name("Father John! (2026)"),
            "father_john_2026"
        );
        assert_eq!(slugify_voice_name("   "), "voice_clone");
    }

    #[test]
    fn import_file_sync_decodes_wav_and_rejects_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let src_wav = tmp.path().join("sample_voice.wav");
        let samples = synthetic_speech_clip(1.0, 2.0, 1.0);
        trim_and_write_wav(&samples, 0.0, 4.0, &src_wav).unwrap();

        let clip = import_file_sync(&src_wav, &tmp.path().join("cache")).unwrap();
        assert_eq!(clip.peaks.len(), WAVEFORM_BUCKETS);
        assert!((clip.duration_secs - 4.0).abs() < 0.02);
        assert_eq!(clip.suggested_name.as_deref(), Some("sample voice"));

        assert!(import_file_sync(&tmp.path().join("nope.wav"), tmp.path()).is_err());
        assert!(import_file_sync(Path::new(""), tmp.path()).is_err());
    }

    #[test]
    fn save_clone_requires_consent_and_persists_trimmed_wav_to_catalog() {
        let tmp = tempfile::tempdir().unwrap();
        let mut capture = VoiceCaptureState::new(tmp.path());
        let mut voices = VoiceCatalog::load(None, tmp.path().join("voices.json"), tmp.path());

        let samples = synthetic_speech_clip(5.0, 12.0, 5.0);
        let mut clip = LoadedClip::from_samples(samples, "test.wav".into(), Some("Reader".into()));
        clip.apply_suggest_clip();
        assert!(clip.trimmed_duration() >= 10.0 && clip.trimmed_duration() <= 20.0);

        capture.set_loaded_clip(clip);
        capture.voice_name = "Elder Paisios".into();
        capture.transcript = "In the beginning was the Word.".into();

        // Consent not checked yet -> cannot save.
        assert!(!capture.can_save());
        assert!(capture.save_clone(&mut voices, None).is_err());

        // Check consent -> save succeeds and writes 24 kHz WAV + catalog entry.
        capture.consent_checked = true;
        assert!(capture.can_save());
        let entry = capture.save_clone(&mut voices, None).unwrap();
        assert_eq!(entry.id, "elder paisios");
        let wav_path = entry.reference_audio.expect("wav path saved");
        assert!(wav_path.is_file());
        assert!(voices.find(&entry.id).is_some());
        assert!(tmp.path().join("voices.json").is_file());
    }
}
