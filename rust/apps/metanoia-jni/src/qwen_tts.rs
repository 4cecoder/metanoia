//! In-process Qwen3-TTS engine for Android, backed by `metanoia-qwen` and `metanoia-tts-worker`.
//!
//! Runs directly inside `libmetanoia_jni.so` on a dedicated Rust worker thread with Tensor G4
//! performance-core pinning (`metanoia_qwen::cpu`), streaming 24 kHz mono PCM chunks to a
//! Kotlin `AudioTrack` sink (`PcmSink`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use metanoia_qwen::pipeline::{
    resolve_codec_gguf, resolve_talker_gguf, LoadOptions, QwenTts, CODEC_GGUF, TALKER_GGUF,
};
use metanoia_runtime::Emitter;
use metanoia_state::{Action, Verse};
use metanoia_tts::voice::VoiceRegistry;
use metanoia_tts::{Engine, SynthRequest, VoiceRef};
use metanoia_tts_worker::QwenEngine;
use serde::{Deserialize, Serialize};

/// Kotlin-side PCM playback sink (backed by Android `AudioTrack`).
pub trait PcmSink: Send + Sync {
    fn open(&self, sample_rate: u32);
    fn write(&self, samples: &[i16]);
    /// Waits for all buffered audio to finish playing out the speaker (interruptible by `stop`).
    fn drain(&self);
    fn pause(&self);
    fn resume(&self);
    fn stop(&self);
}

#[derive(Debug, Clone, Default)]
pub struct CustomTtsConfig {
    pub enabled: bool,
    pub models_dir: PathBuf,
    pub voices_dir: PathBuf,
    pub remote_server_url: Option<String>,
}

/// Process-wide remote Home GPU / Tailnet TTS server URL configured from Android JNI.
static GLOBAL_REMOTE_SERVER_URL: Mutex<Option<String>> = Mutex::new(None);

/// Updates the process-wide remote TTS server URL (used by `NativeCore.nativeSetRemoteServer`).
pub fn set_global_remote_server(url: Option<String>) {
    let normalized = url
        .map(|u| u.trim().trim_end_matches('/').to_owned())
        .filter(|u| !u.is_empty());
    if let Ok(mut slot) = GLOBAL_REMOTE_SERVER_URL.lock() {
        *slot = normalized;
    }
}

/// Returns the currently configured process-wide remote TTS server URL, if any.
pub fn global_remote_server() -> Option<String> {
    GLOBAL_REMOTE_SERVER_URL.lock().ok().and_then(|u| u.clone())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredVoice {
    audio: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default = "default_mode")]
    mode: String,
}

fn default_mode() -> String {
    "custom".to_owned()
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceEntry {
    pub name: String,
    pub clone: bool,
    pub has_transcript: bool,
    pub prep_cached: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TtsStatus {
    pub models_dir: String,
    pub voices_dir: String,
    pub talker_file: String,
    pub codec_file: String,
    pub talker_present: bool,
    pub talker_bytes: u64,
    pub codec_present: bool,
    pub codec_bytes: u64,
    pub ready: bool,
    pub voices: Vec<VoiceEntry>,
}

/// Hardware / Tensor G4 capability report as JSON.
pub fn hardware_info_json() -> String {
    serde_json::to_string(&metanoia_qwen::cpu::hardware_profile()).unwrap_or_else(|_| "{}".into())
}

/// Model availability and installed custom voices as JSON.
pub fn status_json(models_dir: &Path, voices_dir: &Path) -> String {
    serde_json::to_string(&inspect_status(models_dir, voices_dir)).unwrap_or_else(|_| "{}".into())
}

pub fn inspect_status(models_dir: &Path, voices_dir: &Path) -> TtsStatus {
    let talker_path = resolve_talker_gguf(models_dir);
    let codec_path = resolve_codec_gguf(models_dir);
    let talker_bytes = std::fs::metadata(&talker_path).map_or(0, |m| m.len());
    let codec_bytes = std::fs::metadata(&codec_path).map_or(0, |m| m.len());
    let talker_present = talker_bytes > 0;
    let codec_present = codec_bytes > 0;
    let talker_file = talker_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(TALKER_GGUF)
        .to_owned();
    let codec_file = codec_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(CODEC_GGUF)
        .to_owned();

    // Only expose real cloned voices (never Qwen3's generic built-in default narrator).
    let mut voices = Vec::new();

    for (name, entry) in read_stored_voices(voices_dir) {
        let wav_path = voices_dir.join(&entry.audio);
        if !wav_path.is_file() {
            continue;
        }
        let prep_path = metanoia_qwen::prep::path_for(&wav_path);
        let has_transcript = entry.text.as_deref().is_some_and(|t| !t.trim().is_empty());
        voices.push(VoiceEntry {
            name,
            clone: true,
            has_transcript,
            prep_cached: prep_path.is_file(),
        });
    }

    TtsStatus {
        models_dir: models_dir.display().to_string(),
        voices_dir: voices_dir.display().to_string(),
        talker_file,
        codec_file,
        talker_present,
        talker_bytes,
        codec_present,
        codec_bytes,
        ready: talker_present && codec_present,
        voices,
    }
}

/// Validates and registers a custom voice WAV into `voices_dir/voices.json`.
/// Returns the normalized voice name.
pub fn register_voice(
    voices_dir: &Path,
    raw_name: &str,
    source_wav: &Path,
    transcript: Option<&str>,
) -> Result<String, String> {
    let name = sanitize_voice_name(raw_name)?;
    if name == "default" {
        return Err("cannot overwrite the built-in default voice".into());
    }
    if !source_wav.is_file() {
        return Err(format!("WAV file not found: {}", source_wav.display()));
    }
    std::fs::create_dir_all(voices_dir)
        .map_err(|e| format!("cannot create voices directory: {e}"))?;

    // Stage & validate the WAV to a temp file BEFORE overwriting any existing working voice.
    let wav_filename = format!("{name}.wav");
    let dest_wav = voices_dir.join(&wav_filename);
    let staged_wav = voices_dir.join(format!(".{name}.staging.wav"));
    std::fs::copy(source_wav, &staged_wav)
        .map_err(|e| format!("cannot stage WAV into voices directory: {e}"))?;

    let mut check_table = read_stored_voices(voices_dir);
    let clean_text = transcript
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    check_table.insert(
        name.clone(),
        StoredVoice {
            audio: format!(".{name}.staging.wav"),
            text: clean_text.clone(),
            mode: "custom".to_owned(),
        },
    );
    let check_json = serde_json::to_string_pretty(&check_table)
        .map_err(|e| format!("cannot serialize voices.json: {e}"))?;
    if let Err(e) = VoiceRegistry::parse(&check_json, voices_dir) {
        let _ = std::fs::remove_file(&staged_wav);
        return Err(format!("invalid WAV clip: {e}"));
    }

    std::fs::rename(&staged_wav, &dest_wav)
        .map_err(|e| format!("cannot install WAV into voices directory: {e}"))?;

    let mut table = read_stored_voices(voices_dir);
    table.insert(
        name.clone(),
        StoredVoice {
            audio: wav_filename,
            text: clean_text,
            mode: "custom".to_owned(),
        },
    );
    let json = serde_json::to_string_pretty(&table)
        .map_err(|e| format!("cannot serialize voices.json: {e}"))?;

    // Remove any stale `.prep` cache and cached verse PCMs for this voice so re-recorded
    // clips never replay stale audio.
    let prep = metanoia_qwen::prep::path_for(&dest_wav);
    if prep.is_file() {
        let _ = std::fs::remove_file(prep);
    }
    let _ = std::fs::remove_dir_all(voice_pcm_cache_dir(voices_dir, &name));

    let voices_json = voices_dir.join("voices.json");
    std::fs::write(&voices_json, json).map_err(|e| format!("cannot write voices.json: {e}"))?;
    Ok(name)
}

/// Removes a custom voice from `voices_dir/voices.json` and deletes its `.wav`, `.prep`,
/// `.png` avatar, and cached verse PCMs.
pub fn delete_voice(voices_dir: &Path, raw_name: &str) -> Result<(), String> {
    let name = sanitize_voice_name(raw_name)?;
    if name == "default" {
        return Err("cannot delete the default voice".into());
    }
    let mut table = read_stored_voices(voices_dir);
    if let Some(entry) = table.remove(&name) {
        let wav_path = voices_dir.join(&entry.audio);
        let prep_path = metanoia_qwen::prep::path_for(&wav_path);
        let avatar_path = voices_dir.join(format!("{name}.png"));
        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&prep_path);
        let _ = std::fs::remove_file(&avatar_path);
        let _ = std::fs::remove_dir_all(voice_pcm_cache_dir(voices_dir, &name));
        let json = serde_json::to_string_pretty(&table)
            .map_err(|e| format!("cannot serialize voices.json: {e}"))?;
        std::fs::write(voices_dir.join("voices.json"), json)
            .map_err(|e| format!("cannot write voices.json: {e}"))?;
    }
    Ok(())
}

fn sanitize_voice_name(raw: &str) -> Result<String, String> {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '_' || ch == '-' || ch.is_whitespace())
            && !out.ends_with('_')
            && !out.is_empty()
        {
            out.push('_');
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        return Err("voice name must contain letters or digits".into());
    }
    Ok(out)
}

fn read_stored_voices(voices_dir: &Path) -> BTreeMap<String, StoredVoice> {
    let path = voices_dir.join("voices.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Cleans verse text for smooth neural narration: strips footnote markers (`[a]`, `*`, `†`),
/// collapses extra whitespace, and ensures clean terminal punctuation so Qwen3's EOS fires
/// reliably without trailing off or rambling.
pub fn normalize_for_speech(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    let mut in_brackets = false;
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch == '[' {
            in_brackets = true;
            continue;
        }
        if ch == ']' {
            in_brackets = false;
            continue;
        }
        if in_brackets || matches!(ch, '*' | '†' | '‡' | '¶') {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    let trimmed = out.trim().to_owned();
    if trimmed.is_empty() {
        return trimmed;
    }
    let mut clean = trimmed;
    if clean.ends_with([',', ';', ':']) {
        clean.pop();
        clean.push('.');
    } else if !clean.ends_with(['.', '!', '?', '”', '"', '\'', '·', ';']) {
        clean.push('.');
    }
    clean
}

/// Splits long verses at natural sentence/clause boundaries (`'.'`, `'!'`, `'?'`, `';'`) so
/// Talker KV length stays short, time-to-first-audio drops, and long verses stream smoothly.
pub fn split_speech_segments(text: &str, max_chars: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.len() <= max_chars {
        return vec![trimmed.to_owned()];
    }
    let mut sentences: Vec<String> = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = trimmed.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        cur.push(ch);
        let at_end = i + 1 == chars.len();
        let next_is_space = !at_end && chars[i + 1].is_whitespace();
        let is_break = matches!(ch, '.' | '!' | '?' | ';') && (at_end || next_is_space);
        if is_break {
            let piece = cur.trim().to_owned();
            if !piece.is_empty() {
                sentences.push(piece);
            }
            cur.clear();
        }
    }
    let tail = cur.trim().to_owned();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    if sentences.len() <= 1 {
        return vec![trimmed.to_owned()];
    }
    // Re-pack tiny adjacent sentences up to `max_chars` so we don't over-fragment short clauses.
    let mut packed: Vec<String> = Vec::new();
    for s in sentences {
        if let Some(last) = packed.last_mut() {
            if last.len() + 1 + s.len() <= max_chars {
                last.push(' ');
                last.push_str(&s);
                continue;
            }
        }
        packed.push(s);
    }
    packed
}

/// Deterministic cache key for `(voice, verse_text)` in the on-device verse PCM cache.
fn verse_cache_key(voice: &str, text: &str) -> String {
    // 128-bit FNV-1a (two independent 64-bit lanes) for collision-free, zero-dep filenames.
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for b in voice.as_bytes().iter().chain(b"|").chain(text.as_bytes()) {
        h1 ^= u64::from(*b);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 = h2.wrapping_mul(0x0100_0000_01b3);
        h2 ^= u64::from(*b).wrapping_add(0x9e);
    }
    format!("{h1:016x}{h2:016x}.pcm")
}

fn voice_pcm_cache_dir(voices_dir: &Path, voice: &str) -> PathBuf {
    let safe = sanitize_voice_name(voice).unwrap_or_else(|_| "unknown".to_owned());
    voices_dir
        .parent()
        .unwrap_or(voices_dir)
        .join("tts_cache")
        .join(safe)
}

fn read_cached_pcm(path: &Path) -> Option<(u32, Vec<i16>)> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 4 || (bytes.len() - 4) % 2 != 0 {
        return None;
    }
    let sr = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if sr == 0 {
        return None;
    }
    let samples = bytes[4..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some((sr, samples))
}

fn write_cached_pcm(path: &Path, sample_rate: u32, samples: &[i16]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut bytes = Vec::with_capacity(4 + samples.len() * 2);
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    let tmp = path.with_extension("pcm.tmp");
    if std::fs::write(&tmp, &bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Converts mono `f32` samples in `[-1.0, 1.0]` to `i16` PCM for Android `AudioTrack`.
pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples.iter().copied().map(pcm_sample).collect()
}

fn pcm_sample(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Applies a short linear fade-in (e.g. 5 ms = 120 samples at 24 kHz) to prevent clicks.
fn apply_fade_in(pcm: &mut [i16], fade_samples: usize) {
    let n = fade_samples.min(pcm.len());
    for (i, s) in pcm.iter_mut().take(n).enumerate() {
        let gain = i as f32 / n as f32;
        *s = (f32::from(*s) * gain).round() as i16;
    }
}

/// Applies a short linear fade-out to prevent abrupt pops/cutoffs at verse boundaries.
fn apply_fade_out(pcm: &mut [i16], fade_samples: usize) {
    let n = fade_samples.min(pcm.len());
    let start = pcm.len() - n;
    for (i, s) in pcm[start..].iter_mut().enumerate() {
        let gain = 1.0 - (i as f32 / n as f32);
        *s = (f32::from(*s) * gain).round() as i16;
    }
}

/// Write directly into the verse replay buffer. Keep only the last 160
/// samples (6.7 ms at 24 kHz) pending until we know where the segment ends.
struct SegmentPcm<'a> {
    verse: &'a mut Vec<i16>,
    start: usize,
    sent: usize,
}

impl<'a> SegmentPcm<'a> {
    const TAIL: usize = 160;

    fn new(verse: &'a mut Vec<i16>) -> Self {
        let start = verse.len();
        Self {
            verse,
            start,
            sent: start,
        }
    }

    fn push(&mut self, samples: &[f32]) -> &[i16] {
        let before = self.verse.len();
        self.verse.extend(samples.iter().copied().map(pcm_sample));
        if before == self.start {
            apply_fade_in(&mut self.verse[self.start..], 120);
        }
        let from = self.sent;
        self.sent = self.start.max(self.verse.len().saturating_sub(Self::TAIL));
        &self.verse[from..self.sent]
    }

    fn finish(self) -> &'a [i16] {
        let tail = &mut self.verse[self.sent..];
        apply_fade_out(tail, Self::TAIL);
        tail
    }
}

struct LoadedEngine {
    voices_dir: PathBuf,
    models_dir: PathBuf,
    voices_json_snapshot: String,
    engine: QwenEngine,
}

/// Live narration generation progress reported to Android's NowPlaying bar.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TtsProgress {
    pub active: bool,
    pub voice: String,
    pub stage: String,
    pub detail: String,
    pub verse_number: u16,
    pub verse_index: usize,
    pub verse_total: usize,
    pub audio_secs: f32,
    pub elapsed_secs: f32,
    pub cached: bool,
    pub chunks: usize,
    pub error: Option<String>,
}

/// Manages in-process Qwen3 synthesis on Android.
pub struct QwenSynth {
    config: Mutex<CustomTtsConfig>,
    pcm: Mutex<Option<Arc<dyn PcmSink>>>,
    generation: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    engine: Arc<Mutex<Option<LoadedEngine>>>,
    last_error: Arc<Mutex<Option<String>>>,
    progress: Arc<Mutex<TtsProgress>>,
}

impl Default for QwenSynth {
    fn default() -> Self {
        Self {
            config: Mutex::new(CustomTtsConfig::default()),
            pcm: Mutex::new(None),
            generation: Arc::new(AtomicU64::new(0)),
            paused: Arc::new(AtomicBool::new(false)),
            engine: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(None)),
            progress: Arc::new(Mutex::new(TtsProgress::default())),
        }
    }
}

impl std::fmt::Debug for QwenSynth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let enabled = self.is_enabled();
        f.debug_struct("QwenSynth")
            .field("enabled", &enabled)
            .finish_non_exhaustive()
    }
}

impl QwenSynth {
    pub fn configure(&self, enabled: bool, models_dir: PathBuf, voices_dir: PathBuf) {
        crate::lan_diag::start_once(crate::lan_diag::DEFAULT_DIAG_PORT);
        metanoia_media::start_lan_cache_server(models_dir.clone());
        if let Ok(mut cfg) = self.config.lock() {
            let dir_changed = cfg.models_dir != models_dir;
            cfg.enabled = enabled;
            cfg.models_dir = models_dir;
            cfg.voices_dir = voices_dir;
            if dir_changed {
                if let Ok(mut slot) = self.engine.lock() {
                    *slot = None;
                }
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.lock().map(|c| c.enabled).unwrap_or(false)
    }

    pub fn set_remote_server(&self, url: Option<String>) {
        let normalized = url
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty());
        if let Ok(mut cfg) = self.config.lock() {
            cfg.remote_server_url = normalized;
        }
    }

    pub fn set_pcm_sink(&self, sink: Option<Arc<dyn PcmSink>>) {
        if let Ok(mut slot) = self.pcm.lock() {
            *slot = sink;
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|e| e.clone())
    }

    pub fn progress_json(&self) -> String {
        let snap = self.progress.lock().map(|p| p.clone()).unwrap_or_default();
        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into())
    }

    pub fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        let cfg = match self.config.lock() {
            Ok(c) => c.clone(),
            Err(_) => {
                emit(Action::TtsFinished);
                return;
            }
        };
        let pcm = self.pcm.lock().ok().and_then(|p| p.clone());
        let Some(pcm) = pcm else {
            emit(Action::TtsFinished);
            return;
        };
        if verses.is_empty() {
            emit(Action::TtsFinished);
            return;
        }

        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.paused.store(false, Ordering::SeqCst);
        pcm.stop();

        let generation = self.generation.clone();
        let paused = self.paused.clone();
        let engine_slot = self.engine.clone();
        let last_error = self.last_error.clone();
        let progress = self.progress.clone();

        set_progress(&progress, |p| {
            *p = TtsProgress {
                active: true,
                voice: voice.clone(),
                stage: "Starting".into(),
                detail: "Waking Tensor G4 P-cores…".into(),
                verse_number: verses.first().map_or(0, |v| v.number),
                verse_index: 1,
                verse_total: verses.len(),
                ..TtsProgress::default()
            };
        });

        // Ensure rayon's global pool is pinned to performance cores with 8 MiB stacks
        // before spawning synthesis (prevents Android bionic 1 MiB stack crashes and
        // eliminates 3-5x slowdowns from little A520 E-cores stalling matmul barriers).
        let _ = metanoia_qwen::cpu::init_performance_rayon_pool();

        let _ = std::thread::Builder::new()
            .name("metanoia-qwen-tts".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let _ = metanoia_qwen::cpu::pin_current_thread_to_performance_cores();
                if let Ok(mut err) = last_error.lock() {
                    *err = None;
                }
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_synthesis(
                        &cfg,
                        &verses,
                        &voice,
                        gen,
                        &generation,
                        &paused,
                        &engine_slot,
                        &pcm,
                        &progress,
                        &emit,
                    )
                }))
                .unwrap_or_else(|_| Err("synthesis worker panicked".into()));
                if let Err(msg) = res {
                    if generation.load(Ordering::SeqCst) == gen {
                        if let Ok(mut err) = last_error.lock() {
                            *err = Some(msg.clone());
                        }
                        set_progress(&progress, |p| {
                            p.active = false;
                            p.stage = "Error".into();
                            p.detail = msg.clone();
                            p.error = Some(msg);
                        });
                    }
                } else if generation.load(Ordering::SeqCst) == gen {
                    set_progress(&progress, |p| {
                        p.active = false;
                        p.stage = "Idle".into();
                        p.detail.clear();
                    });
                }
                if generation.load(Ordering::SeqCst) == gen {
                    emit(Action::TtsFinished);
                }
            });
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        set_progress(&self.progress, |p| {
            if p.active {
                p.stage = "Paused".into();
            }
        });
        if let Ok(Some(pcm)) = self.pcm.lock().map(|p| p.clone()) {
            pcm.pause();
        }
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        set_progress(&self.progress, |p| {
            if p.active {
                p.stage = "Playing".into();
            }
        });
        if let Ok(Some(pcm)) = self.pcm.lock().map(|p| p.clone()) {
            pcm.resume();
        }
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        set_progress(&self.progress, |p| {
            p.active = false;
            p.stage = "Idle".into();
            p.detail.clear();
        });
        if let Ok(Some(pcm)) = self.pcm.lock().map(|p| p.clone()) {
            pcm.stop();
        }
    }
}

fn set_progress(slot: &Mutex<TtsProgress>, f: impl FnOnce(&mut TtsProgress)) {
    if let Ok(mut p) = slot.lock() {
        f(&mut p);
        crate::lan_diag::record_stage(&p.stage, &p.detail);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_synthesis(
    cfg: &CustomTtsConfig,
    verses: &[Verse],
    voice: &str,
    gen: u64,
    generation: &AtomicU64,
    paused: &AtomicBool,
    engine_slot: &Mutex<Option<LoadedEngine>>,
    pcm: &Arc<dyn PcmSink>,
    progress: &Mutex<TtsProgress>,
    emit: &Emitter,
) -> Result<(), String> {
    let total_verses = verses.len();
    let mut fallback_start_idx = 0usize;

    if let Some(base_url) = cfg.remote_server_url.clone().or_else(global_remote_server) {
        let remote_voice = {
            let trimmed = voice.trim().to_ascii_lowercase();
            if trimmed.is_empty() {
                "default".to_owned()
            } else {
                trimmed
            }
        };
        let mut opened_rate: Option<u32> = None;
        let mut remote_failed = false;

        for (idx, verse) in verses.iter().enumerate() {
            while paused.load(Ordering::SeqCst) {
                if generation.load(Ordering::SeqCst) != gen {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if generation.load(Ordering::SeqCst) != gen {
                return Ok(());
            }

            let spoken_text = normalize_for_speech(&verse.text);
            if spoken_text.is_empty() {
                continue;
            }

            let cache_file = voice_pcm_cache_dir(&cfg.voices_dir, &remote_voice)
                .join(verse_cache_key(&remote_voice, &spoken_text));
            if let Some((sr, cached)) = read_cached_pcm(&cache_file) {
                emit(Action::TtsVerseStarted {
                    number: verse.number,
                });
                let secs = cached.len() as f32 / sr.max(1) as f32;
                set_progress(progress, |p| {
                    p.voice = remote_voice.clone();
                    p.stage = "Playing (cached)".into();
                    p.detail = format!("Instant replay · {secs:.1}s audio");
                    p.verse_number = verse.number;
                    p.verse_index = idx + 1;
                    p.verse_total = total_verses;
                    p.audio_secs = secs;
                    p.elapsed_secs = 0.0;
                    p.cached = true;
                    p.chunks = 1;
                });
                if opened_rate != Some(sr) {
                    pcm.open(sr);
                    opened_rate = Some(sr);
                }
                for block in cached.chunks(4096) {
                    while paused.load(Ordering::SeqCst) {
                        if generation.load(Ordering::SeqCst) != gen {
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if generation.load(Ordering::SeqCst) != gen {
                        return Ok(());
                    }
                    pcm.write(block);
                }
                let pause_samples = (sr as usize * 180) / 1000;
                pcm.write(&vec![0i16; pause_samples]);
                continue;
            }

            let verse_started = Instant::now();
            set_progress(progress, |p| {
                p.voice = remote_voice.clone();
                p.stage = "Remote GPU TTS".into();
                p.detail = format!("Streaming from {base_url}…");
                p.verse_number = verse.number;
                p.verse_index = idx + 1;
                p.verse_total = total_verses;
                p.audio_secs = 0.0;
                p.elapsed_secs = 0.0;
                p.cached = false;
                p.chunks = 0;
            });

            match fetch_remote_tts_wav(&base_url, &remote_voice, &spoken_text, "en") {
                Ok((sr, mut samples)) => {
                    if generation.load(Ordering::SeqCst) != gen {
                        return Ok(());
                    }
                    emit(Action::TtsVerseStarted {
                        number: verse.number,
                    });
                    if !samples.is_empty() {
                        apply_fade_in(&mut samples, 120);
                        apply_fade_out(&mut samples, 160);
                        if opened_rate != Some(sr) {
                            pcm.open(sr);
                            opened_rate = Some(sr);
                        }
                        let audio_secs = samples.len() as f32 / sr.max(1) as f32;
                        let elapsed_secs = verse_started.elapsed().as_secs_f32();
                        set_progress(progress, |p| {
                            p.audio_secs = audio_secs;
                            p.elapsed_secs = elapsed_secs;
                            p.chunks = 1;
                            p.stage = "Playing (Remote GPU)".into();
                            p.detail = format!("{audio_secs:.1}s audio · {elapsed_secs:.2}s fetch");
                        });
                        for block in samples.chunks(4096) {
                            while paused.load(Ordering::SeqCst) {
                                if generation.load(Ordering::SeqCst) != gen {
                                    return Ok(());
                                }
                                std::thread::sleep(Duration::from_millis(25));
                            }
                            if generation.load(Ordering::SeqCst) != gen {
                                return Ok(());
                            }
                            pcm.write(block);
                        }
                        write_cached_pcm(&cache_file, sr, &samples);
                        let pause_samples = (sr as usize * 180) / 1000;
                        pcm.write(&vec![0i16; pause_samples]);
                    }
                }
                Err(err) => {
                    set_progress(progress, |p| {
                        p.stage = "Local Qwen3 fallback".into();
                        p.detail = format!("Remote unavailable ({err}); switching to on-device…");
                    });
                    fallback_start_idx = idx;
                    remote_failed = true;
                    break;
                }
            }
        }

        if !remote_failed {
            if generation.load(Ordering::SeqCst) == gen {
                set_progress(progress, |p| {
                    p.stage = "Finishing audio".into();
                    p.detail = "Playing final audio buffer…".into();
                });
                pcm.drain();
            }
            return Ok(());
        }
    }

    let voices_json_path = cfg.voices_dir.join("voices.json");
    let voices_snapshot = std::fs::read_to_string(&voices_json_path).unwrap_or_default();

    let mut guard = engine_slot
        .lock()
        .map_err(|_| "TTS engine lock poisoned".to_owned())?;

    // Resolve the selected voice before loading weights. A cache-only
    // playlist can start immediately even on a cold process.
    if guard
        .as_ref()
        .is_some_and(|e| e.models_dir != cfg.models_dir)
    {
        *guard = None;
    }
    let mut registry = None;
    let mut known = if let Some(loaded) = guard.as_mut() {
        if loaded.voices_dir != cfg.voices_dir || loaded.voices_json_snapshot != voices_snapshot {
            let fresh = VoiceRegistry::parse(&voices_snapshot, &cfg.voices_dir)
                .map_err(|e| format!("cannot refresh voices: {e}"))?;
            loaded.engine.replace_registry(&fresh);
            loaded.voices_json_snapshot.clone_from(&voices_snapshot);
            loaded.voices_dir.clone_from(&cfg.voices_dir);
        }
        loaded.engine.voice_names()
    } else {
        registry = VoiceRegistry::parse(&voices_snapshot, &cfg.voices_dir).ok();
        registry
            .as_ref()
            .map(|r| r.names().into_iter().map(str::to_owned).collect())
            .unwrap_or_default()
    };
    known.retain(|name| name != "default");
    let requested = voice.trim().to_ascii_lowercase();
    let chosen_voice = if !requested.is_empty()
        && requested != "default"
        && known.iter().any(|v| v == &requested)
    {
        requested
    } else if let Some(first) = known.first() {
        first.clone()
    } else {
        return Err(
            "No cloned voices installed yet. Open Voice Studio to clone a voice or install a Voice Pack."
                .to_owned(),
        );
    };

    let mut opened_rate: Option<u32> = None;

    for (offset, verse) in verses[fallback_start_idx..].iter().enumerate() {
        let idx = fallback_start_idx + offset;
        while paused.load(Ordering::SeqCst) {
            if generation.load(Ordering::SeqCst) != gen {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if generation.load(Ordering::SeqCst) != gen {
            return Ok(());
        }

        let spoken_text = normalize_for_speech(&verse.text);
        if spoken_text.is_empty() {
            continue;
        }

        emit(Action::TtsVerseStarted {
            number: verse.number,
        });

        // Fast path: if this exact (voice, verse) was already synthesized, stream straight
        // from the on-device PCM cache in <10 ms with 0% CPU.
        let cache_file = voice_pcm_cache_dir(&cfg.voices_dir, &chosen_voice)
            .join(verse_cache_key(&chosen_voice, &spoken_text));
        if let Some((sr, cached)) = read_cached_pcm(&cache_file) {
            let secs = cached.len() as f32 / sr.max(1) as f32;
            set_progress(progress, |p| {
                p.voice = chosen_voice.clone();
                p.stage = "Playing (cached)".into();
                p.detail = format!("Instant replay · {secs:.1}s audio");
                p.verse_number = verse.number;
                p.verse_index = idx + 1;
                p.verse_total = total_verses;
                p.audio_secs = secs;
                p.elapsed_secs = 0.0;
                p.cached = true;
                p.chunks = 1;
            });
            if opened_rate != Some(sr) {
                pcm.open(sr);
                opened_rate = Some(sr);
            }
            for block in cached.chunks(4096) {
                while paused.load(Ordering::SeqCst) {
                    if generation.load(Ordering::SeqCst) != gen {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if generation.load(Ordering::SeqCst) != gen {
                    return Ok(());
                }
                pcm.write(block);
            }
            let pause_samples = (sr as usize * 180) / 1000;
            pcm.write(&vec![0i16; pause_samples]);
            continue;
        }

        if guard.is_none() {
            if generation.load(Ordering::SeqCst) != gen {
                return Ok(());
            }
            set_progress(progress, |p| {
                p.stage = "Loading Qwen3 models".into();
                p.detail = "Talker 0.6B + 12 Hz Codec (first load)".into();
            });
            let tts = QwenTts::load(&cfg.models_dir, &LoadOptions::default())
                .map_err(|e| format!("failed to load Qwen3 models: {e}"))?;
            let mut engine = QwenEngine::new(tts, registry.as_ref());
            // Keep the next decode close behind the first (~640 ms) buffer.
            engine.params.first_chunk_frames = 8;
            engine.params.chunk_frames = 8;
            engine.params.max_chunk_frames = 12;
            *guard = Some(LoadedEngine {
                models_dir: cfg.models_dir.clone(),
                voices_dir: cfg.voices_dir.clone(),
                voices_json_snapshot: voices_snapshot.clone(),
                engine,
            });
        }
        let Some(loaded) = guard.as_mut() else {
            return Ok(());
        };

        let verse_started = Instant::now();
        set_progress(progress, |p| {
            p.voice = chosen_voice.clone();
            p.stage = "Generating voice".into();
            p.detail = "Prefilling & priming neural voice…".into();
            p.verse_number = verse.number;
            p.verse_index = idx + 1;
            p.verse_total = total_verses;
            p.audio_secs = 0.0;
            p.elapsed_secs = 0.0;
            p.cached = false;
            p.chunks = 0;
        });

        let segments = split_speech_segments(&spoken_text, 160);
        let mut rendered_verse: Vec<i16> = Vec::new();
        let mut verse_sr: u32 = 24_000;
        let mut chunk_count: usize = 0;
        let mut total_samples_rendered: usize = 0;
        let mut first_chunk_ms: Option<u64> = None;
        let mut ref_ms: f32 = 0.0;
        let mut prefill_ms: f32 = 0.0;
        let mut talker_ms: f32 = 0.0;
        let mut predictor_ms: f32 = 0.0;
        let mut codec_ms: f32 = 0.0;

        for (seg_idx, seg_text) in segments.iter().enumerate() {
            if generation.load(Ordering::SeqCst) != gen {
                return Ok(());
            }
            let req = SynthRequest {
                text: normalize_for_speech(seg_text),
                voice: VoiceRef::new(chosen_voice.clone()),
                seed: None,
                language: "en".to_owned(),
            };

            let mut segment = SegmentPcm::new(&mut rendered_verse);
            let mut play = |sr: u32, samples: &[i16]| {
                for block in samples.chunks(4096) {
                    if generation.load(Ordering::SeqCst) != gen {
                        return false;
                    }
                    if opened_rate != Some(sr) {
                        pcm.open(sr);
                        opened_rate = Some(sr);
                    }
                    pcm.write(block);
                }
                generation.load(Ordering::SeqCst) == gen
            };

            let synth_res = loaded.engine.synthesize(&req, &mut |chunk| {
                while paused.load(Ordering::SeqCst) {
                    if generation.load(Ordering::SeqCst) != gen {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if generation.load(Ordering::SeqCst) != gen {
                    return false;
                }
                verse_sr = chunk.sample_rate;
                chunk_count += 1;
                if first_chunk_ms.is_none() {
                    first_chunk_ms = Some(verse_started.elapsed().as_millis() as u64);
                }
                total_samples_rendered += chunk.samples.len();
                let audio_secs = total_samples_rendered as f32 / verse_sr.max(1) as f32;
                let elapsed_secs = verse_started.elapsed().as_secs_f32();
                let rtf = if audio_secs > 0.05 {
                    elapsed_secs / audio_secs
                } else {
                    0.0
                };
                set_progress(progress, |p| {
                    p.audio_secs = audio_secs;
                    p.elapsed_secs = elapsed_secs;
                    p.chunks = chunk_count;
                    p.stage = "Generating voice".into();
                    p.detail =
                        format!("{audio_secs:.1}s audio · {rtf:.2}x RTF · chunk {chunk_count}");
                });

                play(verse_sr, segment.push(&chunk.samples))
            });

            let tail = segment.finish();
            if !tail.is_empty() && play(verse_sr, tail) && seg_idx + 1 < segments.len() {
                let micro_pause = (verse_sr as usize * 80) / 1000;
                let silence = vec![0i16; micro_pause];
                rendered_verse.extend_from_slice(&silence);
                pcm.write(&silence);
            }

            match synth_res {
                Ok(stats) => {
                    for (name, ms) in &stats.timings_ms {
                        match name.as_str() {
                            "ref" => ref_ms += *ms as f32,
                            "prefill" => prefill_ms += *ms as f32,
                            "talker" => talker_ms += *ms as f32,
                            "predictor" => predictor_ms += *ms as f32,
                            "codec" => codec_ms += *ms as f32,
                            _ => {}
                        }
                    }
                }
                Err(e) => return Err(format!("synthesis failed: {e}")),
            }
        }

        if generation.load(Ordering::SeqCst) == gen && !rendered_verse.is_empty() {
            // Save completed verse PCM to disk so replays are instant.
            write_cached_pcm(&cache_file, verse_sr, &rendered_verse);
            let audio_secs = rendered_verse.len() as f32 / verse_sr.max(1) as f32;
            let elapsed_secs = verse_started.elapsed().as_secs_f32();
            let rtf = if audio_secs > 0.05 {
                elapsed_secs / audio_secs
            } else {
                0.0
            };
            let ttfa_ms = first_chunk_ms.unwrap_or(0);
            let steady_rtf = if audio_secs > 0.05 {
                (elapsed_secs - (ttfa_ms as f32 / 1000.0)).max(0.0) / audio_secs
            } else {
                0.0
            };
            crate::lan_diag::record_segment(crate::lan_diag::SegmentTelemetry {
                ts_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64),
                voice: chosen_voice.clone(),
                verse: verse.number,
                audio_secs,
                elapsed_secs,
                first_chunk_ms: ttfa_ms,
                steady_rtf,
                rtf,
                chunks: chunk_count,
                cached: false,
                ref_ms,
                prefill_ms,
                talker_ms,
                predictor_ms,
                codec_ms,
                error: None,
            });
            // Natural 180 ms breath between verses so sentences never smash together.
            let pause_samples = (opened_rate.unwrap_or(24_000) as usize * 180) / 1000;
            pcm.write(&vec![0i16; pause_samples]);
        }
    }

    // Wait for AudioTrack to finish playing every buffered frame before signaling TtsFinished,
    // so the end of the last verse is never abruptly cut off.
    if generation.load(Ordering::SeqCst) == gen {
        set_progress(progress, |p| {
            p.stage = "Finishing audio".into();
            p.detail = "Playing final audio buffer…".into();
        });
        pcm.drain();
    }

    Ok(())
}

/// Parses an `http://host[:port][/prefix]` base URL into `(addr_string, host_header, path_prefix)`.
fn parse_http_base_url(base_url: &str) -> Result<(String, String, String), String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("remote TTS URL must start with http:// (got '{trimmed}')"))?;
    let (authority, prefix) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/')),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("remote TTS URL is missing host".to_owned());
    }
    let addr = if authority.starts_with('[') {
        if authority.contains("]:") {
            authority.to_owned()
        } else {
            format!("{authority}:80")
        }
    } else if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:80")
    };
    Ok((addr, authority.to_owned(), prefix.to_owned()))
}

/// Sends `POST <base_url>/v1/tts` (`{"voice":..,"text":..,"language":..}`) and decodes the
/// returned PCM16 WAV into `(sample_rate, mono_i16_samples)`.
pub fn fetch_remote_tts_wav(
    base_url: &str,
    voice: &str,
    text: &str,
    language: &str,
) -> Result<(u32, Vec<i16>), String> {
    let (addr, host_header, prefix) = parse_http_base_url(base_url)?;
    let sock_addr = addr
        .to_socket_addrs()
        .map_err(|e| format!("resolve {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("no socket address resolved for {addr}"))?;

    let mut stream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(5))
        .map_err(|e| format!("connect {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let body = serde_json::json!({
        "voice": voice,
        "text": text,
        "language": language,
    })
    .to_string();
    let path = format!("{prefix}/v1/tts");
    let request = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: {host_header}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| format!("write request: {e}"))?;

    let wav_bytes = read_http_response(&mut stream)?;
    decode_wav_pcm16_i16(&wav_bytes)
}

fn read_http_response(stream: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| format!("read response headers: {e}"))?;
        if n == 0 {
            return Err("remote TTS closed connection before HTTP headers".to_owned());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 64 * 1024 {
            return Err("remote TTS HTTP headers too large".to_owned());
        }
    };

    let header_text = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header_text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| "empty HTTP status line".to_owned())?;
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {status_line}"))?;
    if !(200..=299).contains(&status_code) {
        return Err(format!("remote TTS returned HTTP {status_code}"));
    }

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let key = name.trim().to_ascii_lowercase();
            let val = val.trim();
            if key == "content-length" {
                content_length = val.parse().ok();
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
        }
    }

    let mut body = raw[header_end..].to_vec();
    if let Some(expected) = content_length {
        while body.len() < expected {
            let n = stream
                .read(&mut buf)
                .map_err(|e| format!("read response body: {e}"))?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n]);
        }
        body.truncate(expected);
        Ok(body)
    } else {
        stream
            .read_to_end(&mut body)
            .map_err(|e| format!("read response body: {e}"))?;
        if is_chunked {
            decode_chunked_body(&body)
        } else {
            Ok(body)
        }
    }
}

fn decode_chunked_body(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let Some(crlf) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = std::str::from_utf8(&data[pos..pos + crlf])
            .map_err(|_| "invalid chunk size header".to_owned())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(size_str, 16)
            .map_err(|_| format!("invalid hex chunk size: {size_str}"))?;
        pos += crlf + 2;
        if chunk_len == 0 {
            break;
        }
        let end = pos.saturating_add(chunk_len);
        if end > data.len() {
            return Err("truncated HTTP chunked body".to_owned());
        }
        out.extend_from_slice(&data[pos..end]);
        pos = end.saturating_add(2);
    }
    Ok(out)
}

/// Decodes a RIFF/WAVE PCM16 buffer into `(sample_rate, mono_i16_samples)`.
fn decode_wav_pcm16_i16(wav: &[u8]) -> Result<(u32, Vec<i16>), String> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(format!("invalid WAV response ({} bytes)", wav.len()));
    }
    let mut sample_rate = 24_000u32;
    let mut channels = 1u16;
    let mut bits_per_sample = 16u16;
    let mut pos = 12usize;
    let mut pcm_data: Option<&[u8]> = None;

    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let size =
            u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(size).min(wav.len());
        if id == b"fmt " && data_end - data_start >= 16 {
            let fmt = &wav[data_start..data_end];
            let audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
            if audio_format != 1 {
                return Err(format!(
                    "unsupported WAV format {audio_format} (expected PCM)"
                ));
            }
            channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1);
            sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]).max(1);
            bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
        } else if id == b"data" {
            pcm_data = Some(&wav[data_start..data_end]);
            break;
        }
        let step = size + (size % 2);
        pos = data_start.saturating_add(step);
    }

    if bits_per_sample != 16 {
        return Err(format!(
            "unsupported WAV bit depth {bits_per_sample} (expected 16)"
        ));
    }
    let data = pcm_data.ok_or_else(|| "WAV response missing data chunk".to_owned())?;
    let ch = usize::from(channels);
    let mut out = Vec::with_capacity(data.len() / (2 * ch));
    for frame in data.chunks_exact(2 * ch) {
        out.push(i16::from_le_bytes([frame[0], frame[1]]));
    }
    Ok((sample_rate, out))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn write_test_wav(path: &Path) {
        let mut out = Vec::new();
        let num_samples: u32 = 2400; // 0.1 s at 24 kHz
        let data_size = num_samples * 2;
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_size).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&24000u32.to_le_bytes());
        out.extend_from_slice(&48000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_size.to_le_bytes());
        out.resize(44 + data_size as usize, 0);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn cold_replay_uses_pcm_without_loading_models() {
        #[derive(Default)]
        struct Sink(Mutex<Vec<i16>>);
        impl PcmSink for Sink {
            fn open(&self, rate: u32) {
                assert_eq!(rate, 24_000);
            }
            fn write(&self, samples: &[i16]) {
                self.0.lock().unwrap().extend_from_slice(samples);
            }
            fn drain(&self) {}
            fn pause(&self) {}
            fn resume(&self) {}
            fn stop(&self) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let cfg = CustomTtsConfig {
            enabled: true,
            models_dir: dir.path().join("absent"),
            voices_dir: dir.path().join("voices"),
            remote_server_url: None,
        };
        let wav = dir.path().join("sample.wav");
        write_test_wav(&wav);
        register_voice(&cfg.voices_dir, "sample", &wav, Some("Reference")).unwrap();
        let text = "One.".to_owned();
        let file = voice_pcm_cache_dir(&cfg.voices_dir, "sample")
            .join(verse_cache_key("sample", &normalize_for_speech(&text)));
        write_cached_pcm(&file, 24_000, &[10, 20, 30]);
        let sink = Arc::new(Sink::default());
        let pcm: Arc<dyn PcmSink> = sink.clone();
        let slot = Mutex::new(None);
        let emit: Emitter = Arc::new(|_| {});
        run_synthesis(
            &cfg,
            &[Verse { number: 1, text }],
            "sample",
            1,
            &AtomicU64::new(1),
            &AtomicBool::new(false),
            &slot,
            &pcm,
            &Mutex::new(TtsProgress::default()),
            &emit,
        )
        .unwrap();
        assert!(slot.lock().unwrap().is_none());
        assert!(sink.0.lock().unwrap().starts_with(&[10, 20, 30]));
    }

    #[test]
    fn streams_before_end_and_caches_exactly_what_was_played() {
        let mut cached = vec![123; 20];
        let mut segment = SegmentPcm::new(&mut cached);
        let mut played = segment.push(&[0.5; 2000]).to_vec();
        assert_eq!(played.len(), 2000 - 160);
        played.extend_from_slice(segment.push(&[-0.5; 40]));
        played.extend_from_slice(segment.finish());
        assert_eq!(&cached[..20], &[123; 20]);
        assert_eq!(played, cached[20..]);
        let mut expected = f32_to_i16(&[0.5; 2000]);
        expected.extend(f32_to_i16(&[-0.5; 40]));
        apply_fade_in(&mut expected, 120);
        apply_fade_out(&mut expected, 160);
        assert_eq!(played, expected);

        let mut short = SegmentPcm::new(&mut cached);
        assert!(short.push(&[1.0; 50]).is_empty());
        assert_eq!(short.finish().len(), 50);
        assert!(SegmentPcm::new(&mut cached).finish().is_empty());
    }

    #[test]
    fn f32_to_i16_clamps_and_scales() {
        assert_eq!(
            f32_to_i16(&[-1.5, -1.0, 0.0, 0.5, 1.0, 2.0]),
            vec![-32767, -32767, 0, 16384, 32767, 32767]
        );
    }

    #[test]
    fn hardware_info_json_is_valid_json() {
        let v: serde_json::Value = serde_json::from_str(&hardware_info_json()).unwrap();
        assert!(v["total_cores"].as_u64().unwrap() >= 1);
        assert!(v["perf_cores"].as_u64().unwrap() >= 1);
        assert!(v["soc"].is_string());
    }

    #[test]
    fn register_inspect_and_delete_custom_voice() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let voices = dir.path().join("voices");
        let src_wav = dir.path().join("sample.wav");
        write_test_wav(&src_wav);

        let name =
            register_voice(&voices, "Fr. Seraphim!", &src_wav, Some("In the beginning")).unwrap();
        assert_eq!(name, "fr_seraphim");

        let status = inspect_status(&models, &voices);
        assert!(!status.ready);
        assert_eq!(status.voices.len(), 1);
        assert_eq!(status.voices[0].name, "fr_seraphim");
        assert!(status.voices[0].clone);
        assert!(status.voices[0].has_transcript);
        assert!(!status.voices[0].prep_cached);

        delete_voice(&voices, "fr_seraphim").unwrap();
        let after = inspect_status(&models, &voices);
        assert!(after.voices.is_empty());
    }

    #[test]
    fn normalize_for_speech_strips_footnotes_and_ensures_clean_eos() {
        assert_eq!(
            normalize_for_speech("In the beginning[a] was the Word,* and the Word was with God;"),
            "In the beginning was the Word, and the Word was with God."
        );
        assert_eq!(normalize_for_speech("  Jesus wept  "), "Jesus wept.");
    }

    #[test]
    fn verse_pcm_cache_round_trips_and_keys_by_voice() {
        let dir = tempfile::tempdir().unwrap();
        let k1 = verse_cache_key("scourby", "In the beginning");
        let k2 = verse_cache_key("jordan", "In the beginning");
        assert_ne!(k1, k2);
        let path = dir.path().join(&k1);
        let pcm = vec![-1234i16, 0, 5678, 32767];
        write_cached_pcm(&path, 24_000, &pcm);
        let (sr, loaded) = read_cached_pcm(&path).unwrap();
        assert_eq!(sr, 24_000);
        assert_eq!(loaded, pcm);
    }

    #[test]
    fn fade_in_and_fade_out_prevent_clicks_and_cutoffs() {
        let mut buf = vec![10_000i16; 300];
        apply_fade_in(&mut buf, 100);
        assert_eq!(buf[0], 0);
        assert!(buf[50] > 4_000 && buf[50] < 6_000);
        assert_eq!(buf[150], 10_000);

        apply_fade_out(&mut buf, 100);
        assert_eq!(buf[150], 10_000);
        assert!(buf[250] > 4_000 && buf[250] < 6_000);
        assert!(buf[299] < 200);
    }

    #[test]
    fn split_speech_segments_keeps_short_verses_intact_and_splits_long_ones() {
        let short = "In the beginning was the Word.";
        assert_eq!(split_speech_segments(short, 160), vec![short]);

        let long = "And the Word became flesh and dwelt among us, and we beheld His glory, the glory as of the only begotten of the Father, full of grace and truth. John bore witness of Him and cried out, saying, This was He of whom I said, He who comes after me is preferred before me, for He was before me.";
        let parts = split_speech_segments(long, 160);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].ends_with("truth."));
        assert!(parts[1].starts_with("John bore witness"));
    }

    #[test]
    fn register_voice_rejects_bad_wav() {
        let dir = tempfile::tempdir().unwrap();
        let voices = dir.path().join("voices");
        let bad = dir.path().join("not_a_wav.wav");
        std::fs::write(&bad, b"hello world").unwrap();
        let err = register_voice(&voices, "bad", &bad, None).unwrap_err();
        assert!(err.contains("invalid WAV"));
    }

    #[test]
    fn fetch_remote_tts_wav_parses_mock_http_wav_response() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let expected_samples: Vec<i16> = vec![0, 4096, -4096, 16384, -16384, 32767];
        let data_size = (expected_samples.len() * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_size as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_size).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_size.to_le_bytes());
        for &s in &expected_samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let wav_srv = wav.clone();
        let captured = Arc::new(Mutex::new(String::new()));
        let cap_srv = captured.clone();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).unwrap();
            *cap_srv.lock().unwrap() = String::from_utf8_lossy(&req_buf[..n]).to_string();

            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                wav_srv.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&wav_srv).unwrap();
            stream.flush().unwrap();
        });

        let (sr, samples) =
            fetch_remote_tts_wav(&format!("http://{addr}"), "scourby", "Jesus wept.", "en")
                .unwrap();
        server.join().unwrap();

        assert_eq!(sr, 24_000);
        assert_eq!(samples, expected_samples);
        let req = captured.lock().unwrap();
        assert!(req.starts_with("POST /v1/tts HTTP/1.1"));
        assert!(req.contains("\"voice\":\"scourby\""));
        assert!(req.contains("\"text\":\"Jesus wept.\""));
        assert!(req.contains("\"language\":\"en\""));
    }
}
