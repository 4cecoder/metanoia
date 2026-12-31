//! Desktop narration: resident `metanoia-tts` worker process, `cpal` streaming playback,
//! and voice catalog (built-in narrators + user voice clones).

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use metanoia_runtime::{AudioSink, Emitter};
use metanoia_state::{Action, Verse};
use metanoia_tts::estimate::SpeedEstimator;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Built-in Qwen3-TTS narrator voices shipped without a reference clip.
const BUILTIN_NARRATORS: &[(&str, &str)] = &[
    ("default", "Default Narrator"),
    ("ryan", "Ryan"),
    ("aiden", "Aiden"),
    ("vivian", "Vivian"),
    ("serena", "Serena"),
    ("dylan", "Dylan"),
    ("eric", "Eric"),
    ("sohee", "Sohee"),
    ("ono_anna", "Ono Anna"),
    ("uncle_fu", "Uncle Fu"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceKind {
    Narrator,
    Clone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceEntry {
    pub id: String,
    pub label: String,
    pub kind: VoiceKind,
    pub reference_audio: Option<PathBuf>,
    pub reference_text: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct RawVoiceEntry {
    audio: Option<String>,
    text: Option<String>,
    mode: String,
}

/// Available voices for the Voice tab: built-in narrators plus reference-clip clones.
#[derive(Debug, Clone)]
pub struct VoiceCatalog {
    entries: BTreeMap<String, VoiceEntry>,
    user_voices_path: Option<PathBuf>,
    /// How this catalog was loaded (bundled voices file + base dir), for live reloads.
    bundled: Option<(PathBuf, PathBuf)>,
    /// Modification time of the user voices file when last read.
    user_mtime: Option<std::time::SystemTime>,
}

impl Default for VoiceCatalog {
    fn default() -> Self {
        Self::with_builtins(None)
    }
}

impl VoiceCatalog {
    fn with_builtins(user_voices_path: Option<PathBuf>) -> Self {
        let mut entries = BTreeMap::new();
        for &(id, label) in BUILTIN_NARRATORS {
            entries.insert(
                id.to_string(),
                VoiceEntry {
                    id: id.to_string(),
                    label: label.to_string(),
                    kind: VoiceKind::Narrator,
                    reference_audio: None,
                    reference_text: None,
                },
            );
        }
        Self {
            entries,
            user_voices_path,
            bundled: None,
            user_mtime: None,
        }
    }

    fn user_file_mtime(&self) -> Option<std::time::SystemTime> {
        self.user_voices_path
            .as_deref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
    }

    /// Re-reads the voices when the user voices file changed on disk (a clone added by the
    /// wizard, another app instance, or by hand). Returns true when the catalog changed, so the
    /// caller can re-register clones with the TTS worker. Founder: a clone added while the app
    /// was open ("missing tovia") only appeared after a restart.
    pub fn reload_if_changed(&mut self) -> bool {
        let Some(user) = self.user_voices_path.clone() else {
            return false;
        };
        let now = self.user_file_mtime();
        if now == self.user_mtime {
            return false;
        }
        let (bundled, base) = match &self.bundled {
            Some((b, base)) => (Some(b.clone()), base.clone()),
            None => (
                None,
                user.parent().map(Path::to_path_buf).unwrap_or_default(),
            ),
        };
        *self = Self::load(bundled.as_deref(), user, &base);
        true
    }

    /// Loads voices from built-ins, an optional bundled `voices.json`, and the user's
    /// `<data_dir>/voices.json` (where registered clones are saved).
    pub fn load(bundled_voices: Option<&Path>, user_voices_path: PathBuf, base_dir: &Path) -> Self {
        let mut cat = Self::with_builtins(Some(user_voices_path.clone()));
        cat.bundled = bundled_voices.map(|p| (p.to_path_buf(), base_dir.to_path_buf()));
        cat.user_mtime = cat.user_file_mtime();
        if let Some(path) = bundled_voices {
            cat.merge_file(path, base_dir);
        }
        if user_voices_path.is_file() {
            let user_base = user_voices_path.parent().unwrap_or(base_dir);
            cat.merge_file(&user_voices_path, user_base);
        }
        cat
    }

    fn merge_file(&mut self, path: &Path, base_dir: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(raw) = serde_json::from_str::<BTreeMap<String, RawVoiceEntry>>(&text) else {
            return;
        };
        for (key, entry) in raw {
            let id = key.trim().to_ascii_lowercase();
            if id.is_empty() {
                continue;
            }
            let reference_audio = entry.audio.map(|rel| {
                let p = PathBuf::from(&rel);
                if p.is_absolute() {
                    p
                } else {
                    base_dir.join(p)
                }
            });
            let kind = if reference_audio.is_some() {
                VoiceKind::Clone
            } else {
                VoiceKind::Narrator
            };
            let label = self
                .entries
                .get(&id)
                .map(|e| e.label.clone())
                .unwrap_or_else(|| title_case_voice(&id));
            self.entries.insert(
                id.clone(),
                VoiceEntry {
                    id,
                    label,
                    kind,
                    reference_audio,
                    reference_text: entry.text,
                },
            );
        }
    }

    pub fn narrators(&self) -> Vec<&VoiceEntry> {
        self.entries
            .values()
            .filter(|v| v.kind == VoiceKind::Narrator)
            .collect()
    }

    pub fn clones(&self) -> Vec<&VoiceEntry> {
        self.entries
            .values()
            .filter(|v| v.kind == VoiceKind::Clone)
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<&VoiceEntry> {
        self.entries.get(&id.to_ascii_lowercase())
    }

    pub fn label_for(&self, id: &str) -> String {
        self.find(id)
            .map(|e| e.label.clone())
            .unwrap_or_else(|| title_case_voice(id))
    }

    /// Registers a new voice clone and persists it to `<data_dir>/voices.json` when configured.
    pub fn register_clone(
        &mut self,
        name: &str,
        audio: PathBuf,
        text: Option<String>,
    ) -> Result<VoiceEntry, String> {
        let id = name.trim().to_ascii_lowercase();
        if id.is_empty() {
            return Err("Voice name cannot be empty.".into());
        }
        if !audio.is_file() {
            return Err(format!("Reference audio not found: {}", audio.display()));
        }
        let cleaned_text = text.and_then(|t| {
            let trimmed = t.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        let entry = VoiceEntry {
            id: id.clone(),
            label: title_case_voice(&id),
            kind: VoiceKind::Clone,
            reference_audio: Some(audio.clone()),
            reference_text: cleaned_text.clone(),
        };
        self.entries.insert(id.clone(), entry.clone());
        if let Some(path) = &self.user_voices_path {
            self.persist_user_clone(path, &id, &audio, cleaned_text.as_deref())?;
        }
        Ok(entry)
    }

    fn persist_user_clone(
        &self,
        path: &Path,
        id: &str,
        audio: &Path,
        text: Option<&str>,
    ) -> Result<(), String> {
        let mut map: BTreeMap<String, RawVoiceEntry> = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        map.insert(
            id.to_string(),
            RawVoiceEntry {
                audio: Some(audio.display().to_string()),
                text: text.map(str::to_string),
                mode: "speedy".to_string(),
            },
        );
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }
}

fn title_case_voice(id: &str) -> String {
    id.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Discovers `data/voices.json` walking upwards from `starts`, or via `METANOIA_VOICES_JSON`.
pub fn find_voices_json(starts: &[&Path]) -> Option<(PathBuf, PathBuf)> {
    if let Some(env) = std::env::var_os("METANOIA_VOICES_JSON") {
        let path = PathBuf::from(env);
        if path.is_file() {
            let base = path
                .parent()
                .and_then(|p| p.parent())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            return Some((path, base));
        }
    }
    starts.iter().find_map(|start| {
        start.ancestors().find_map(|dir| {
            let candidate = dir.join("data/voices.json");
            candidate.is_file().then(|| (candidate, dir.to_path_buf()))
        })
    })
}

/// Discovers the `metanoia-tts` worker binary (`METANOIA_TTS_BIN`, sibling of current exe, or `PATH`).
pub fn find_worker_binary() -> Option<PathBuf> {
    if let Some(env) = std::env::var_os("METANOIA_TTS_BIN") {
        let p = PathBuf::from(env);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    worker_beside(exe.parent()?)
}

/// The worker next to the app binary. In a dev tree (`target/debug/metanoia`) the optimized
/// `target/release/metanoia-tts` is preferred: a debug worker is ~10x slower, and without this
/// fallback a plain `cargo run` found no worker at all ("TTS worker 'metanoia-tts' not found").
pub fn worker_beside(exe_dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "metanoia-tts.exe"
    } else {
        "metanoia-tts"
    };
    let release = (exe_dir.file_name() == Some(std::ffi::OsStr::new("debug")))
        .then(|| exe_dir.parent().map(|t| t.join("release").join(name)))
        .flatten();
    release
        .into_iter()
        .chain(std::iter::once(exe_dir.join(name)))
        .find(|p| p.is_file())
}

/// Decodes base64-encoded little-endian signed 16-bit mono PCM into normalized `f32` samples.
pub fn pcm16_le_b64_to_f32(b64: &str) -> Result<Vec<f32>, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("bad pcm base64: {e}"))?;
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for &pair in bytes.as_chunks::<2>().0 {
        let sample = i16::from_le_bytes(pair);
        out.push(f32::from(sample) / 32768.0);
    }
    Ok(out)
}

/// Linearly resamples mono audio from `src_rate` to `dst_rate`.
pub fn resample_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 || src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = (i as f64) * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - (idx as f64)) as f32;
        let a = input.get(idx).copied().unwrap_or(0.0);
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Configuration for spawning the `metanoia-tts` worker process.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub binary: Option<PathBuf>,
    pub voices_json: Option<PathBuf>,
    pub base_dir: Option<PathBuf>,
    pub model_dir: Option<PathBuf>,
    pub use_metal: bool,
    /// Skip opening a real `cpal` audio device (for headless tests).
    pub headless_audio: bool,
    /// Where the learned synthesis speed is kept between sessions (`tts_speed.json`).
    pub speed_file: Option<PathBuf>,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            binary: find_worker_binary(),
            voices_json: None,
            base_dir: None,
            model_dir: std::env::var_os("METANOIA_MODEL_DIR")
                .filter(|v| !v.as_encoded_bytes().trim_ascii().is_empty())
                .map(PathBuf::from),
            // CPU by default: Metal measured slower for this token-by-token decode (RTF 9.6 vs
            // 6.5 on CPU, 2026-11-29), and release workers are built without the feature.
            use_metal: false,
            headless_audio: false,
            speed_file: None,
        }
    }
}

#[derive(PartialEq)]
struct CloneSpec {
    audio: PathBuf,
    text: Option<String>,
}

struct WorkerProcess {
    registered: BTreeMap<String, Arc<CloneSpec>>,
    child: Child,
    model_dir: Option<PathBuf>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, r#"{{"op":"shutdown"}}"#);
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct AudioOutput {
    /// Keeping the sender alive keeps the dedicated audio thread (and its `!Send` `cpal::Stream`)
    /// alive; dropping it stops the stream cleanly.
    _shutdown: Option<std::sync::mpsc::Sender<()>>,
    sample_rate: u32,
    buffer: Arc<Mutex<VecDeque<f32>>>,
    /// Output device this stream is bound to (empty when headless or unknown).
    device_name: String,
    /// Last CoreAudio/cpal stream error. A failed stream is reopened on the next Play.
    stream_error: Arc<Mutex<Option<String>>>,
    /// Samples (device rate) the device has actually played, and samples queued so far.
    /// Verse highlights follow `played`, so they stay in sync while later verses synthesize.
    played: Arc<AtomicU64>,
    queued: Arc<AtomicU64>,
}

/// Silence pushed ahead of narration so the output device (Bluetooth routes in particular)
/// is running before the first syllable instead of swallowing it.
const LEAD_IN_SECS: f32 = 0.2;

/// Name of the current default output device, used to notice route changes between plays.
fn default_output_name() -> Option<String> {
    cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
}

impl AudioOutput {
    fn open(headless: bool, paused: Arc<AtomicBool>) -> Self {
        let buffer = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let stream_error = Arc::new(Mutex::new(None));
        if headless {
            return Self {
                _shutdown: None,
                sample_rate: 24_000,
                buffer,
                device_name: String::new(),
                stream_error,
                played: Arc::new(AtomicU64::new(0)),
                queued: Arc::new(AtomicU64::new(0)),
            };
        }
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Option<u32>>(1);
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let buf = buffer.clone();
        let errs = stream_error.clone();
        let played = Arc::new(AtomicU64::new(0));
        let played_cb = played.clone();
        let spawned = std::thread::Builder::new()
            .name("metanoia-audio-out".into())
            .spawn(move || {
                let opened = Self::try_open_cpal(buf, paused, errs, played_cb);
                match opened {
                    Some((stream, rate)) => {
                        let _ = ready_tx.send(Some(rate));
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    None => {
                        let _ = ready_tx.send(None);
                    }
                }
            });
        if spawned.is_ok() {
            if let Ok(Some(sample_rate)) = ready_rx.recv() {
                let out = Self {
                    _shutdown: Some(stop_tx),
                    sample_rate,
                    buffer,
                    device_name: default_output_name().unwrap_or_default(),
                    stream_error,
                    played,
                    queued: Arc::new(AtomicU64::new(0)),
                };
                out.push(&vec![0.0; (LEAD_IN_SECS * 24_000.0) as usize], 24_000);
                return out;
            }
        }
        if let Ok(mut e) = stream_error.lock() {
            *e = Some("could not open the audio output device".into());
        }
        Self {
            _shutdown: None,
            sample_rate: 24_000,
            buffer,
            device_name: String::new(),
            stream_error,
            played,
            queued: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Playback position in device samples. Headless (no device draining): everything queued
    /// counts as played, so callers never wait on a device that isn't there.
    fn position(&self) -> u64 {
        if self._shutdown.is_none() {
            return self.queued.load(Ordering::SeqCst);
        }
        self.played.load(Ordering::SeqCst)
    }

    fn queued(&self) -> u64 {
        self.queued.load(Ordering::SeqCst)
    }

    /// True when this stream should be replaced: it errored, or the default output route changed.
    fn stale(&self) -> bool {
        if self._shutdown.is_none() {
            return false;
        }
        let errored = self
            .stream_error
            .lock()
            .map(|e| e.is_some())
            .unwrap_or(true);
        errored || default_output_name().is_some_and(|n| n != self.device_name)
    }

    fn take_error(&self) -> Option<String> {
        self.stream_error.lock().ok().and_then(|mut e| e.take())
    }

    fn try_open_cpal(
        buffer: Arc<Mutex<VecDeque<f32>>>,
        paused: Arc<AtomicBool>,
        errors: Arc<Mutex<Option<String>>>,
        played: Arc<AtomicU64>,
    ) -> Option<(cpal::Stream, u32)> {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let config = device.default_output_config().ok()?;
        let channels = usize::from(config.channels()).max(1);
        let sample_rate = config.sample_rate().0;
        let stream_config: cpal::StreamConfig = config.clone().into();
        // Stream errors used to be dropped, so a dead stream played into the void until another
        // app woke the device ("only plays when I hit play on a YouTube video", 2026-11-30).
        let err_fn = move |err: cpal::StreamError| {
            if let Ok(mut e) = errors.lock() {
                *e = Some(format!("audio output: {err}"));
            }
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                let buf = buffer.clone();
                let p = paused.clone();
                let pl = played.clone();
                device
                    .build_output_stream(
                        &stream_config,
                        move |data: &mut [f32], _| {
                            fill_samples(&buf, &p, &pl, channels, data, |s| s);
                        },
                        err_fn,
                        None,
                    )
                    .ok()?
            }
            cpal::SampleFormat::I16 => {
                let buf = buffer.clone();
                let p = paused.clone();
                let pl = played.clone();
                device
                    .build_output_stream(
                        &stream_config,
                        move |data: &mut [i16], _| {
                            fill_samples(&buf, &p, &pl, channels, data, |s| {
                                (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
                            });
                        },
                        err_fn,
                        None,
                    )
                    .ok()?
            }
            cpal::SampleFormat::U16 => {
                let buf = buffer.clone();
                let p = paused.clone();
                let pl = played.clone();
                device
                    .build_output_stream(
                        &stream_config,
                        move |data: &mut [u16], _| {
                            fill_samples(&buf, &p, &pl, channels, data, |s| {
                                ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0).round() as u16
                            });
                        },
                        err_fn,
                        None,
                    )
                    .ok()?
            }
            _ => return None,
        };
        stream.play().ok()?;
        Some((stream, sample_rate))
    }

    /// Queues `samples`; returns the playback position (device samples) where they start.
    fn push(&self, samples: &[f32], src_rate: u32) -> u64 {
        let converted = resample_linear(samples, src_rate, self.sample_rate);
        let start = self
            .queued
            .fetch_add(converted.len() as u64, Ordering::SeqCst);
        if self._shutdown.is_none() {
            // Headless mode: no device is draining the buffer, so discard after decoding.
            return start;
        }
        if let Ok(mut buf) = self.buffer.lock() {
            buf.extend(converted);
        }
        start
    }

    fn clear(&self) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
            // Dropped samples never play: move the queue end back to the play head.
            self.queued
                .store(self.played.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }
}

fn fill_samples<T: Copy>(
    buffer: &Mutex<VecDeque<f32>>,
    paused: &AtomicBool,
    played: &AtomicU64,
    channels: usize,
    out: &mut [T],
    convert: impl Fn(f32) -> T,
) {
    let silence = convert(0.0);
    if paused.load(Ordering::Relaxed) {
        out.fill(silence);
        return;
    }
    let mut guard = match buffer.lock() {
        Ok(g) => g,
        Err(_) => {
            out.fill(silence);
            return;
        }
    };
    let mut popped = 0u64;
    for frame in out.chunks_mut(channels) {
        let sample = match guard.pop_front() {
            Some(s) => {
                popped += 1;
                convert(s)
            }
            None => silence,
        };
        frame.fill(sample);
    }
    played.fetch_add(popped, Ordering::SeqCst);
}

/// Trims a verse's leading and trailing silence to fixed, natural margins (`lead` / `tail`
/// seconds), so consecutive verses flow with an even pause instead of the model's variable
/// dead air. Audio below `threshold` amplitude counts as silence; all-silent input is kept.
pub fn trim_silence(samples: &[f32], rate: u32, lead: f32, tail: f32, threshold: f32) -> &[f32] {
    let loud = |x: &f32| x.abs() > threshold;
    let (Some(first), Some(last)) = (
        samples.iter().position(loud),
        samples.iter().rposition(loud),
    ) else {
        return samples;
    };
    let lead_n = (lead * rate as f32) as usize;
    let tail_n = (tail * rate as f32) as usize;
    let start = first.saturating_sub(lead_n);
    let end = (last + 1 + tail_n).min(samples.len());
    &samples[start..end]
}

/// Start the first verse early only when the worker has demonstrated
/// sustained headroom. Exclude model loading and prompt preparation from
/// throughput, and budget for the next 16-frame (1.28s) decoder chunk.
fn can_stream_verse(generated: usize, rate: u32, elapsed: Duration) -> bool {
    let seconds = generated as f64 / f64::from(rate.max(1));
    seconds >= 1.3 && elapsed.as_secs_f64() <= seconds * 0.8
}

/// Only queue through the last audible sample. Retain the remaining
/// silence until the next chunk shows whether it is a pause or the end.
fn streamable_range(samples: &[f32], sent: usize, rate: u32) -> Option<std::ops::Range<usize>> {
    let pending = samples.get(sent..)?;
    let end = sent + pending.iter().rposition(|x| x.abs() > 0.01)? + 1;
    let start = if sent == 0 {
        end - trim_silence(&samples[..end], rate, 0.04, 0.0, 0.01).len()
    } else {
        sent
    };
    Some(start..end)
}

/// How much synthesized audio may sit queued ahead of the play head. Bounded so Stop and
/// Pause stay instant and a long chapter doesn't synthesize far ahead of the listener.
const MAX_LOOKAHEAD_SECS: f32 = 20.0;

/// How many upcoming verses the playback-start decision looks at.
const PLAN_WINDOW_VERSES: usize = 6;

/// Desktop `AudioSink` backed by the resident `metanoia-tts` worker binary and `cpal`.
pub struct DesktopAudioSink {
    config: WorkerConfig,
    custom_model_dir: Mutex<Option<PathBuf>>,
    worker: Mutex<Option<WorkerProcess>>,
    audio: Mutex<Option<AudioOutput>>,
    clones: Mutex<BTreeMap<String, Arc<CloneSpec>>>,
    generation: AtomicU64,
    paused: Arc<AtomicBool>,
    active_request: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
    /// Narration pitch multiplier as `f32` bits (see [`DesktopAudioSink::set_pitch`]).
    pitch_bits: AtomicU32,
    /// Learned synthesis speed: when to start playback so a reading never stalls.
    speed: Mutex<SpeedEstimator>,
    /// Optional remote Home GPU / Tailnet TTS server base URL (`POST <url>/v1/tts`).
    remote_server_url: Mutex<Option<String>>,
}

impl fmt::Debug for DesktopAudioSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopAudioSink")
            .field("config", &self.config)
            .field("generation", &self.generation.load(Ordering::Relaxed))
            .field("paused", &self.paused.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// Effective sample rate for pitch shifting by resampling. Playing `pitch`-times faster
/// raises the pitch and shortens the audio; `pitch` is clamped to the settings range.
pub fn pitch_rate(sample_rate: u32, pitch: f32) -> u32 {
    (sample_rate as f32 * pitch.clamp(0.5, 2.0)).round() as u32
}

#[cfg(test)]
mod pitch_tests {
    use super::pitch_rate;

    #[test]
    fn unit_pitch_keeps_the_sample_rate() {
        assert_eq!(pitch_rate(24_000, 1.0), 24_000);
    }

    #[test]
    fn pitch_scales_the_effective_rate_within_the_settings_range() {
        assert_eq!(pitch_rate(24_000, 2.0), 48_000);
        assert_eq!(pitch_rate(24_000, 0.5), 12_000);
        assert_eq!(pitch_rate(24_000, 9.0), 48_000);
    }
}

impl DesktopAudioSink {
    pub fn new(config: WorkerConfig) -> Self {
        let speed = config
            .speed_file
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            config,
            custom_model_dir: Mutex::new(None),
            worker: Mutex::new(None),
            audio: Mutex::new(None),
            clones: Mutex::new(BTreeMap::new()),
            generation: AtomicU64::new(0),
            paused: Arc::new(AtomicBool::new(false)),
            active_request: Mutex::new(None),
            last_error: Mutex::new(None),
            pitch_bits: AtomicU32::new(1.0_f32.to_bits()),
            speed: Mutex::new(speed),
            remote_server_url: Mutex::new(None),
        }
    }

    /// Apply a changed download directory on the next request, leaving current
    /// narration alone. The UI never waits on the worker process mutex.
    pub fn set_custom_model_dir(&self, dir: &str) {
        let trimmed = dir.trim();
        let selected = (!trimmed.is_empty()).then(|| Path::new(trimmed));
        if let Ok(mut current) = self.custom_model_dir.lock() {
            if current.as_deref() != selected {
                *current = selected.map(Path::to_owned);
            }
        }
    }

    /// Configures or clears the optional remote Home GPU / Tailnet TTS server URL.
    pub fn set_remote_server(&self, url: Option<String>) {
        let normalized = url
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty());
        if let Ok(mut slot) = self.remote_server_url.lock() {
            *slot = normalized;
        }
    }

    /// Returns the currently configured remote TTS server base URL, if any.
    pub fn remote_server(&self) -> Option<String> {
        self.remote_server_url.lock().ok().and_then(|u| u.clone())
    }

    /// Sets the narration pitch multiplier (from `settings.speech_pitch`) for later chunks.
    pub fn set_pitch(&self, pitch: f32) {
        self.pitch_bits
            .store(pitch.clamp(0.5, 2.0).to_bits(), Ordering::SeqCst);
    }

    /// The narration pitch multiplier currently applied to audio.
    pub fn pitch(&self) -> f32 {
        f32::from_bits(self.pitch_bits.load(Ordering::SeqCst))
    }

    /// Refresh available voices without preparing their audio on the UI thread.
    pub fn seed_clones(&self, catalog: &VoiceCatalog) {
        if let Ok(mut map) = self.clones.lock() {
            let mut next = BTreeMap::new();
            for entry in catalog.clones() {
                if let Some(audio) = &entry.reference_audio {
                    let spec = CloneSpec {
                        audio: audio.clone(),
                        text: entry.reference_text.clone(),
                    };
                    let current = map.get(&entry.id).filter(|old| old.as_ref() == &spec);
                    next.insert(
                        entry.id.clone(),
                        current.cloned().unwrap_or_else(|| Arc::new(spec)),
                    );
                }
            }
            *map = next;
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|e| e.clone())
    }

    pub fn clear_error(&self) {
        if let Ok(mut e) = self.last_error.lock() {
            *e = None;
        }
    }

    fn set_error(&self, msg: String) {
        if let Ok(mut e) = self.last_error.lock() {
            *e = Some(msg);
        }
    }

    /// Mark this recording as new even if the user reused its path and transcript.
    /// Preparation happens only when narration selects it.
    pub fn register_voice(
        &self,
        name: &str,
        audio: &Path,
        text: Option<&str>,
    ) -> Result<(), String> {
        let key = name.trim().to_ascii_lowercase();
        let mut map = self
            .clones
            .lock()
            .map_err(|_| "voice catalog lock poisoned")?;
        map.insert(
            key,
            Arc::new(CloneSpec {
                audio: audio.to_path_buf(),
                text: text.map(str::to_string),
            }),
        );
        Ok(())
    }

    fn prepare_selected_voice(&self, proc: &mut WorkerProcess, voice: &str) -> Result<(), String> {
        let key = voice.trim().to_ascii_lowercase();
        let selected = self
            .clones
            .lock()
            .map_err(|_| "voice catalog lock poisoned")?
            .get(&key)
            .cloned();
        let Some(spec) = selected else {
            if proc.registered.contains_key(&key) {
                return Err(format!("Voice '{key}' is no longer in the catalog"));
            }
            return Ok(());
        };
        if proc
            .registered
            .get(&key)
            .is_some_and(|old| Arc::ptr_eq(old, &spec))
        {
            return Ok(());
        }
        send_register_voice(proc, &key, &spec.audio, spec.text.as_deref())?;
        proc.registered.insert(key, spec);
        Ok(())
    }

    fn ensure_worker<'a>(
        &self,
        slot: &'a mut Option<WorkerProcess>,
    ) -> Result<&'a mut WorkerProcess, String> {
        let model_dir = self
            .custom_model_dir
            .lock()
            .map_err(|_| "model directory lock poisoned")?
            .clone()
            .or_else(|| self.config.model_dir.clone());
        let alive = slot.as_mut().is_some_and(|p| {
            p.model_dir == model_dir && p.child.try_wait().ok().flatten().is_none()
        });
        if !alive {
            *slot = None;
        }
        if slot.is_some() {
            return slot.as_mut().ok_or_else(|| "worker slot empty".to_string());
        }
        let bin = self.config.binary.clone().ok_or_else(|| {
            "TTS worker 'metanoia-tts' not found. Build it with `cargo build -p metanoia-tts-worker` or set METANOIA_TTS_BIN.".to_string()
        })?;
        let mut cmd = Command::new(&bin);
        if let Some(dir) = &model_dir {
            cmd.arg("--model-dir").arg(dir);
        }
        if let Some(voices) = &self.config.voices_json {
            cmd.arg("--voices").arg(voices);
        }
        if let Some(base) = &self.config.base_dir {
            cmd.arg("--base-dir").arg(base);
        }
        if self.config.use_metal {
            cmd.arg("--metal");
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch {}: {e}", bin.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "worker stdin unavailable".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "worker stdout unavailable".to_string())?;
        let mut proc = WorkerProcess {
            registered: BTreeMap::new(),
            child,
            model_dir,
            stdin,
            stdout: BufReader::new(stdout),
        };
        // Worker sends an initial `hello` event once loaded.
        let hello = read_json_line(&mut proc.stdout)?;
        if hello["event"] == "error" {
            return Err(hello["message"]
                .as_str()
                .unwrap_or("Speech engine failed to start")
                .to_owned());
        }
        if hello["event"] != "hello" {
            return Err(format!("unexpected worker hello: {hello}"));
        }
        *slot = Some(proc);
        slot.as_mut().ok_or_else(|| "worker slot empty".to_string())
    }

    /// Opens the output fresh on the current default device when there is none, or when the
    /// existing stream errored or the system output route changed since it was opened.
    fn ensure_audio(&self) {
        if let Ok(mut guard) = self.audio.lock() {
            if let Some(err) = guard.as_ref().and_then(AudioOutput::take_error) {
                self.set_error(err);
                *guard = None;
            }
            if guard.as_ref().is_some_and(AudioOutput::stale) {
                *guard = None;
            }
            if guard.is_none() {
                let out = AudioOutput::open(self.config.headless_audio, self.paused.clone());
                if let Some(err) = out.take_error() {
                    self.set_error(err);
                }
                *guard = Some(out);
            }
        }
    }

    /// Releases the output device once narration is over, so the app holds no audio stream
    /// while idle and the next Play binds to whatever device is then the default.
    fn release_audio(&self) {
        if let Ok(mut guard) = self.audio.lock() {
            *guard = None;
        }
    }

    /// Queues audio; returns where it starts in the playback timeline.
    fn push_audio(&self, samples: &[f32], sample_rate: u32) -> Option<u64> {
        let guard = self.audio.lock().ok()?;
        let audio = guard.as_ref()?;
        Some(audio.push(samples, pitch_rate(sample_rate, self.pitch())))
    }

    /// Queues held verses back to back and records where each starts.
    fn flush_held(&self, held: &mut Vec<(u16, Vec<f32>, u32)>, marks: &mut VecDeque<(u16, u64)>) {
        for (number, audio, rate) in held.drain(..) {
            if let Some(start) = self.push_audio(&audio, rate) {
                marks.push_back((number, start));
            }
        }
    }

    /// Folds one verse's timing into the speed estimator and saves it.
    fn learn_speed(&self, chars: usize, audio_secs: f64, compute_secs: f64) {
        let Ok(mut speed) = self.speed.lock() else {
            return;
        };
        speed.observe(chars, audio_secs, compute_secs);
        if let (Some(path), Ok(json)) = (&self.config.speed_file, serde_json::to_string(&*speed)) {
            // Best effort: a lost estimate only costs one slower start next session.
            let _ = std::fs::write(path, json);
        }
    }

    /// Learned real-time factor (compute seconds per audio second) for this device.
    pub fn speed(&self) -> SpeedEstimator {
        self.speed.lock().map(|s| *s).unwrap_or_default()
    }

    /// Seconds of audio queued but not yet played.
    fn lookahead_secs(&self) -> f32 {
        self.audio
            .lock()
            .ok()
            .and_then(|g| {
                g.as_ref().map(|a| {
                    a.queued().saturating_sub(a.position()) as f32 / a.sample_rate.max(1) as f32
                })
            })
            .unwrap_or(0.0)
    }

    /// Emits `TtsVerseStarted` for every queued verse whose audio the device has reached.
    fn emit_due(&self, marks: &mut VecDeque<(u16, u64)>, emit: &Emitter) {
        let pos = self
            .audio
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(AudioOutput::position));
        let Some(pos) = pos else {
            return;
        };
        while marks.front().is_some_and(|&(_, start)| pos >= start) {
            if let Some((number, _)) = marks.pop_front() {
                emit(Action::TtsVerseStarted { number });
            }
        }
    }

    fn clear_audio(&self) {
        if let Ok(guard) = self.audio.lock() {
            if let Some(audio) = guard.as_ref() {
                audio.clear();
            }
        }
    }

    fn wait_while_paused(&self, gen: u64) -> bool {
        while self.paused.load(Ordering::Relaxed) {
            if self.generation.load(Ordering::SeqCst) != gen {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.generation.load(Ordering::SeqCst) == gen
    }
}

impl AudioSink for DesktopAudioSink {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        self.clear_error();
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.paused.store(false, Ordering::SeqCst);
        self.ensure_audio();
        self.clear_audio();

        let mut marks: VecDeque<(u16, u64)> = VecDeque::new();
        let mut start_index = 0usize;

        if let Some(base_url) = self.remote_server() {
            let mut remote_failed = false;
            for (index, verse) in verses.iter().enumerate() {
                if !self.wait_while_paused(gen) {
                    return;
                }
                while self.generation.load(Ordering::SeqCst) == gen
                    && self.lookahead_secs() > MAX_LOOKAHEAD_SECS
                {
                    self.emit_due(&mut marks, &emit);
                    std::thread::sleep(Duration::from_millis(20));
                }
                if self.generation.load(Ordering::SeqCst) != gen {
                    return;
                }
                match fetch_remote_tts_wav(&base_url, &voice, &verse.text, "en") {
                    Ok((sample_rate, samples)) => {
                        if self.generation.load(Ordering::SeqCst) != gen {
                            return;
                        }
                        if !samples.is_empty() {
                            let trimmed = trim_silence(&samples, sample_rate, 0.04, 0.22, 0.01);
                            if let Some(start) = self.push_audio(trimmed, sample_rate) {
                                marks.push_back((verse.number, start));
                            }
                            self.emit_due(&mut marks, &emit);
                        }
                    }
                    Err(err) => {
                        self.set_error(format!(
                            "Remote TTS server ({base_url}) failed: {err}; falling back to local worker"
                        ));
                        start_index = index;
                        remote_failed = true;
                        break;
                    }
                }
            }
            if !remote_failed {
                loop {
                    if self.generation.load(Ordering::SeqCst) != gen {
                        return;
                    }
                    self.emit_due(&mut marks, &emit);
                    if marks.is_empty() && self.lookahead_secs() <= 0.0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                if self.generation.load(Ordering::SeqCst) == gen {
                    self.release_audio();
                    emit(Action::TtsFinished);
                }
                return;
            }
        }

        let remaining_verses = &verses[start_index..];

        let mut worker_guard = match self.worker.lock() {
            Ok(g) => g,
            Err(_) => {
                self.set_error("TTS worker lock poisoned".into());
                emit(Action::TtsFinished);
                return;
            }
        };
        let proc = match self.ensure_worker(&mut worker_guard) {
            Ok(p) => p,
            Err(err) => {
                self.set_error(err);
                emit(Action::TtsFinished);
                return;
            }
        };

        if self.generation.load(Ordering::SeqCst) != gen {
            return;
        }
        if let Err(err) = self.prepare_selected_voice(proc, &voice) {
            self.set_error(format!("voice '{voice}': {err}"));
            emit(Action::TtsFinished);
            return;
        }

        // Pipeline: verse N+1 synthesizes while verse N plays, so a chapter reads without a
        // synthesis pause at every verse boundary (founder: "it pauses in between each verse").
        // Each verse's start position is remembered; its highlight fires when playback gets there.
        let headroom = metanoia_qwen::cpu::preflight_headroom();
        let adaptive_lookahead_secs = match headroom.tier {
            metanoia_qwen::cpu::HeadroomTier::Full => MAX_LOOKAHEAD_SECS,
            metanoia_qwen::cpu::HeadroomTier::Balanced => MAX_LOOKAHEAD_SECS.min(12.0),
            metanoia_qwen::cpu::HeadroomTier::Saver => MAX_LOOKAHEAD_SECS.min(6.0),
        };
        let adaptive_plan_window = match headroom.tier {
            metanoia_qwen::cpu::HeadroomTier::Saver => headroom.max_prefetch_verses.max(1),
            _ => PLAN_WINDOW_VERSES,
        };
        // Playback is held until the speed estimator says the queued verses cover the predicted
        // render time of what follows: one short wait up front, then no stalls.
        let mut held_verses: Vec<(u16, Vec<f32>, u32)> = Vec::new();
        let mut released = false;
        for (index, verse) in remaining_verses.iter().enumerate() {
            let render_started = std::time::Instant::now();
            if !self.wait_while_paused(gen) {
                return;
            }
            // Bound the lookahead so Stop/Pause stay instant and constrained hosts keep headroom.
            while self.generation.load(Ordering::SeqCst) == gen
                && self.lookahead_secs() > adaptive_lookahead_secs
            {
                self.emit_due(&mut marks, &emit);
                std::thread::sleep(Duration::from_millis(20));
            }
            let req_id = format!("g{gen}-v{}", verse.number);
            if let Ok(mut active) = self.active_request.lock() {
                *active = Some(req_id.clone());
            }
            let req = json!({
                "op": "synthesize",
                "id": req_id,
                "text": verse.text,
                "voice": voice,
                "stream": true,
            });
            if let Err(err) = write_json_line(&mut proc.stdin, &req) {
                self.set_error(err);
                *worker_guard = None;
                emit(Action::TtsFinished);
                return;
            }

            let mut cancel_sent = false;
            // Slow workers keep the whole-verse fallback. Fast workers may play
            // the opening verse as it arrives while later verses queue normally.
            let mut first_chunk = None;
            let mut streamed = 0;
            let mut held: Vec<f32> = Vec::new();
            let mut held_rate = 24_000u32;
            loop {
                if !cancel_sent && self.generation.load(Ordering::SeqCst) != gen {
                    let _ =
                        write_json_line(&mut proc.stdin, &json!({"op": "cancel", "id": req_id}));
                    cancel_sent = true;
                }
                let ev = match read_json_line(&mut proc.stdout) {
                    Ok(v) => v,
                    Err(err) => {
                        self.set_error(err);
                        *worker_guard = None;
                        emit(Action::TtsFinished);
                        return;
                    }
                };
                // Keep highlights moving while the next verse synthesizes.
                self.emit_due(&mut marks, &emit);
                match ev["event"].as_str().unwrap_or_default() {
                    "chunk" => {
                        if self.generation.load(Ordering::SeqCst) != gen {
                            continue;
                        }
                        held_rate = ev["sample_rate"].as_u64().unwrap_or(24_000) as u32;
                        let Some(b64) = ev["pcm_b64"].as_str() else {
                            continue;
                        };
                        match pcm16_le_b64_to_f32(b64) {
                            Ok(samples) => held.extend_from_slice(&samples),
                            Err(err) => {
                                self.set_error(err);
                                continue;
                            }
                        }
                        if index != 0 {
                            continue;
                        }
                        let (first_at, initial) = *first_chunk
                            .get_or_insert_with(|| (std::time::Instant::now(), held.len()));
                        let rate = pitch_rate(held_rate, self.pitch());
                        if streamed == 0
                            && !can_stream_verse(held.len() - initial, rate, first_at.elapsed())
                        {
                            continue;
                        }
                        let Some(range) = streamable_range(&held, streamed, held_rate) else {
                            continue;
                        };
                        let end = range.end;
                        if let Some(start) = self.push_audio(&held[range], held_rate) {
                            if streamed == 0 {
                                marks.push_back((verse.number, start));
                            }
                            streamed = end;
                            released = true;
                            self.emit_due(&mut marks, &emit);
                        }
                    }
                    "done" => {
                        if !held.is_empty() && self.generation.load(Ordering::SeqCst) == gen {
                            let audio_secs = held.len() as f64 / f64::from(held_rate.max(1));
                            self.learn_speed(
                                verse.text.chars().count(),
                                audio_secs,
                                render_started.elapsed().as_secs_f64(),
                            );
                            let trimmed = trim_silence(&held, held_rate, 0.04, 0.22, 0.01);
                            if streamed > 0 {
                                // The last streamed sample was audible, so this suffix
                                // contains only the natural trailing margin.
                                let tail =
                                    (held_rate as usize * 22 / 100).min(held.len() - streamed);
                                if tail > 0 {
                                    self.push_audio(&held[streamed..streamed + tail], held_rate);
                                }
                            } else if released {
                                if let Some(start) = self.push_audio(trimmed, held_rate) {
                                    marks.push_back((verse.number, start));
                                }
                            } else {
                                held_verses.push((verse.number, trimmed.to_vec(), held_rate));
                                let buffered: f64 = held_verses
                                    .iter()
                                    .map(|(_, a, r)| a.len() as f64 / f64::from((*r).max(1)))
                                    .sum();
                                let upcoming: Vec<&str> = remaining_verses
                                    .iter()
                                    .skip(index + 1)
                                    .take(adaptive_plan_window)
                                    .map(|v| v.text.as_str())
                                    .collect();
                                // Never hold Verse 1 silently behind later verses (e.g. short
                                // Habakkuk 1:1 followed by long 1:2-1:7): start speaking the
                                // instant Verse 1 is ready, then pipeline Verse 2+ behind it.
                                let go = index == 0
                                    || self
                                        .speed
                                        .lock()
                                        .map(|s| s.ready_to_play(buffered, &upcoming))
                                        .unwrap_or(true);
                                if go {
                                    self.flush_held(&mut held_verses, &mut marks);
                                    released = true;
                                }
                            }
                            self.emit_due(&mut marks, &emit);
                        }
                        break;
                    }
                    "error" => {
                        let msg = ev["message"]
                            .as_str()
                            .unwrap_or("synthesis error")
                            .to_string();
                        self.set_error(msg);
                        emit(Action::TtsFinished);
                        return;
                    }
                    _ => {}
                }
            }

            if let Ok(mut active) = self.active_request.lock() {
                *active = None;
            }
            if self.generation.load(Ordering::SeqCst) != gen {
                return;
            }
        }

        // Short readings may finish synthesizing before the hold is released.
        if !released {
            self.flush_held(&mut held_verses, &mut marks);
        }
        // Let the queue play out, still advancing highlights.
        loop {
            if self.generation.load(Ordering::SeqCst) != gen {
                return;
            }
            self.emit_due(&mut marks, &emit);
            if marks.is_empty() && self.lookahead_secs() <= 0.0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        if self.generation.load(Ordering::SeqCst) == gen {
            self.release_audio();
            emit(Action::TtsFinished);
        }
    }

    fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.paused.store(false, Ordering::SeqCst);
        self.clear_audio();
    }

    fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }
}

fn send_register_voice(
    proc: &mut WorkerProcess,
    name: &str,
    audio: &Path,
    text: Option<&str>,
) -> Result<(), String> {
    let req = json!({
        "op": "register_voice",
        "name": name,
        "audio": audio.display().to_string(),
        "text": text,
    });
    write_json_line(&mut proc.stdin, &req)?;
    let line = read_json_line(&mut proc.stdout)?;
    if line["event"] == "error" {
        let msg = line["message"]
            .as_str()
            .unwrap_or("voice registration failed");
        return Err(msg.to_string());
    }
    if line["event"] != "voice_registered" || line["name"] != name {
        return Err("Unexpected worker response during voice registration".into());
    }
    Ok(())
}

fn write_json_line(w: &mut impl Write, v: &Value) -> Result<(), String> {
    serde_json::to_writer(&mut *w, v).map_err(|e| format!("worker write: {e}"))?;
    w.write_all(b"\n")
        .and_then(|()| w.flush())
        .map_err(|e| format!("worker flush: {e}"))
}

fn read_json_line(r: &mut impl BufRead) -> Result<Value, String> {
    let mut line = String::new();
    let n = r
        .read_line(&mut line)
        .map_err(|e| format!("worker read: {e}"))?;
    if n == 0 {
        return Err("TTS worker closed stdout unexpectedly".into());
    }
    serde_json::from_str(&line).map_err(|e| format!("worker json: {e}"))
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
        return Err("remote TTS URL is missing host".into());
    }
    let addr = if authority.starts_with('[') {
        if authority.contains("]:") {
            authority.to_string()
        } else {
            format!("{authority}:80")
        }
    } else if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    Ok((addr, authority.to_string(), prefix.to_string()))
}

/// Sends `POST <base_url>/v1/tts` with `{"voice":..,"text":..,"language":..}` and decodes the
/// returned PCM16 WAV into `(sample_rate, normalized_f32_samples)`.
pub fn fetch_remote_tts_wav(
    base_url: &str,
    voice: &str,
    text: &str,
    language: &str,
) -> Result<(u32, Vec<f32>), String> {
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

    let body = json!({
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
    decode_wav_pcm16_f32(&wav_bytes)
}

fn read_http_response(stream: &mut impl Read) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = stream
            .read(&mut buf)
            .map_err(|e| format!("read response headers: {e}"))?;
        if n == 0 {
            return Err("remote TTS closed connection before HTTP headers".into());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if raw.len() > 64 * 1024 {
            return Err("remote TTS HTTP headers too large".into());
        }
    };

    let header_text = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = header_text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| "empty HTTP status line".to_string())?;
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
            .map_err(|_| "invalid chunk size header".to_string())?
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
            return Err("truncated HTTP chunked body".into());
        }
        out.extend_from_slice(&data[pos..end]);
        pos = end.saturating_add(2);
    }
    Ok(out)
}

/// Decodes a RIFF/WAVE PCM16 buffer into `(sample_rate, normalized_f32_mono_samples)`.
fn decode_wav_pcm16_f32(wav: &[u8]) -> Result<(u32, Vec<f32>), String> {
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
    let data = pcm_data.ok_or_else(|| "WAV response missing data chunk".to_string())?;
    let ch = usize::from(channels);
    let mut out = Vec::with_capacity(data.len() / (2 * ch));
    for frame in data.chunks_exact(2 * ch) {
        let sample = i16::from_le_bytes([frame[0], frame[1]]);
        out.push(f32::from(sample) / 32768.0);
    }
    Ok((sample_rate, out))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn pcm16_b64_decodes_to_normalized_f32() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&16384i16.to_le_bytes());
        bytes.extend_from_slice(&(-32768i16).to_le_bytes());
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let samples = pcm16_le_b64_to_f32(&b64).unwrap();
        assert_eq!(samples.len(), 3);
        assert!((samples[0] - 0.0).abs() < 1e-5);
        assert!((samples[1] - 0.5).abs() < 1e-4);
        assert!((samples[2] - (-1.0)).abs() < 1e-5);
    }

    #[test]
    fn resample_linear_scales_sample_count() {
        let input: Vec<f32> = (0..240).map(|i| i as f32 / 240.0).collect();
        let out = resample_linear(&input, 24_000, 48_000);
        assert_eq!(out.len(), 480);
        assert!((out[0] - 0.0).abs() < 1e-5);
        assert!((out[240] - 0.5).abs() < 1e-2);
    }

    #[test]
    fn streamed_prefix_preserves_internal_pauses_without_replaying_audio() {
        let mut samples = vec![0.0; 200];
        samples[60] = 0.5;
        samples[150] = -0.5;
        assert_eq!(streamable_range(&samples[..50], 0, 1000), None);
        assert_eq!(streamable_range(&samples[..100], 0, 1000), Some(20..61));
        assert_eq!(streamable_range(&samples, 61, 1000), Some(61..151));
        assert_eq!(streamable_range(&samples, 151, 1000), None);
    }

    #[test]
    fn fast_start_requires_a_buffer_and_sustained_throughput() {
        assert!(!can_stream_verse(24000, 24000, Duration::from_millis(200)));
        assert!(!can_stream_verse(48000, 24000, Duration::from_millis(2100)));
        assert!(can_stream_verse(48000, 24000, Duration::from_millis(1500)));
        assert!(!can_stream_verse(48000, 48000, Duration::from_millis(1500)));
    }

    #[test]
    fn trim_silence_keeps_even_margins_around_speech() {
        let rate = 1000;
        let mut v = vec![0.0f32; 500];
        v.extend(vec![0.5f32; 100]);
        v.extend(vec![0.0f32; 900]);
        let t = trim_silence(&v, rate, 0.04, 0.22, 0.01);
        // 40 ms lead + 100 speech + 220 ms tail.
        assert_eq!(t.len(), 40 + 100 + 220);
        assert!(t[40] > 0.4 && t[39] == 0.0);
        // All-silent audio is left alone.
        let quiet = vec![0.0f32; 50];
        assert_eq!(trim_silence(&quiet, rate, 0.04, 0.22, 0.01).len(), 50);
        // Margins never run past the ends.
        let edge = vec![0.5f32; 10];
        assert_eq!(trim_silence(&edge, rate, 0.04, 0.22, 0.01).len(), 10);
    }

    #[test]
    fn dev_builds_prefer_the_release_worker_then_the_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let debug = dir.path().join("target/debug");
        let release = dir.path().join("target/release");
        std::fs::create_dir_all(&debug).unwrap();
        std::fs::create_dir_all(&release).unwrap();
        let name = if cfg!(windows) {
            "metanoia-tts.exe"
        } else {
            "metanoia-tts"
        };
        assert_eq!(worker_beside(&debug), None);
        std::fs::write(debug.join(name), b"").unwrap();
        assert_eq!(worker_beside(&debug), Some(debug.join(name)));
        std::fs::write(release.join(name), b"").unwrap();
        assert_eq!(worker_beside(&debug), Some(release.join(name)));
        // A shipped app (not under target/debug) only uses its own sibling.
        let app = dir.path().join("Metanoia.app/Contents/MacOS");
        std::fs::create_dir_all(&app).unwrap();
        assert_eq!(worker_beside(&app), None);
    }

    #[test]
    fn voice_catalog_picks_up_a_clone_added_while_running() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("voices.json");
        std::fs::write(dir.path().join("a.wav"), b"RIFF").unwrap();
        std::fs::write(&user, r#"{"alpha":{"audio":"a.wav","text":"hi"}}"#).unwrap();
        let mut cat = VoiceCatalog::load(None, user.clone(), dir.path());
        assert!(cat.find("alpha").is_some());
        assert!(!cat.reload_if_changed(), "unchanged file: no reload");

        std::fs::write(
            &user,
            r#"{"alpha":{"audio":"a.wav","text":"hi"},"tovia":{"audio":"a.wav","text":"x"}}"#,
        )
        .unwrap();
        // Make the change visible even on coarse-mtime filesystems.
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&user)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(cat.reload_if_changed());
        assert!(cat.find("tovia").is_some());
        assert!(!cat.reload_if_changed());
    }

    #[test]
    fn worker_defaults_to_cpu_not_metal() {
        // Regression: the app passed --metal to a worker built without Metal, which then
        // refused to start ("TTS worker closed stdout unexpectedly", 2026.11.29).
        assert!(!WorkerConfig::default().use_metal);
    }

    #[test]
    fn voice_catalog_separates_narrators_and_clones_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("sample.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        let user_json = dir.path().join("voices.json");

        let mut cat = VoiceCatalog::load(None, user_json.clone(), dir.path());
        assert!(cat.narrators().iter().any(|v| v.id == "ryan"));
        assert!(cat.clones().is_empty());

        let added = cat
            .register_clone("FrJohn", wav.clone(), Some("In the beginning".into()))
            .unwrap();
        assert_eq!(added.id, "frjohn");
        assert_eq!(added.kind, VoiceKind::Clone);
        assert_eq!(cat.clones().len(), 1);

        // Reloads from user voices.json.
        let reloaded = VoiceCatalog::load(None, user_json, dir.path());
        let found = reloaded.find("frjohn").expect("persisted clone");
        assert_eq!(found.kind, VoiceKind::Clone);
        assert_eq!(found.reference_audio.as_deref(), Some(wav.as_path()));
    }

    #[cfg(unix)]
    #[test]
    fn desktop_audio_sink_streams_from_mock_worker_and_emits_events() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock-tts.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
echo '{"event":"hello","name":"mock","version":"0.1","protocol":1,"sample_rate":24000}'
while IFS= read -r line; do
  case "$line" in
    *'"op":"shutdown"'*)
      echo '{"event":"bye"}'
      exit 0
      ;;
    *'"op":"synthesize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
      echo "{\"event\":\"chunk\",\"id\":\"$id\",\"seq\":0,\"sample_rate\":24000,\"pcm_b64\":\"AAAAAA==\"}"
      echo "{\"event\":\"done\",\"id\":\"$id\",\"ok\":true,\"sample_rate\":24000,\"samples\":2,\"chunks\":1,\"cancelled\":false}"
      ;;
  esac
done
"#,
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: Some(script),
            voices_json: None,
            base_dir: None,
            model_dir: None,
            use_metal: false,
            headless_audio: true,
            speed_file: None,
        });
        let events: Arc<Mutex<Vec<Action>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = events.clone();
        let emit: Emitter = Arc::new(move |a| {
            ev_clone.lock().unwrap().push(a);
        });
        let verses = vec![
            Verse {
                number: 1,
                text: "In the beginning".into(),
            },
            Verse {
                number: 2,
                text: "And the Word was with God".into(),
            },
        ];
        sink.synthesize(verses, "ryan".into(), emit);
        assert_eq!(sink.last_error(), None);
        let got = events.lock().unwrap().clone();
        assert_eq!(
            got,
            vec![
                Action::TtsVerseStarted { number: 1 },
                Action::TtsVerseStarted { number: 2 },
                Action::TtsFinished,
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn custom_model_dir_restarts_worker_and_surfaces_startup_error() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock-tts.sh");
        std::fs::write(
            &script,
            r#"#!/bin/sh
if [ "$1" = "--model-dir" ] && [ "$2" = "configured" ]; then
  echo '{"event":"hello"}'
  read -r line
else
  echo '{"event":"error","message":"Missing Codec"}'
fi
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: Some(script),
            model_dir: Some("configured".into()),
            headless_audio: true,
            ..WorkerConfig::default()
        });
        let mut slot = None;
        let first = sink.ensure_worker(&mut slot).unwrap().child.id();
        sink.set_custom_model_dir("  configured  ");
        assert_eq!(first, sink.ensure_worker(&mut slot).unwrap().child.id());
        sink.set_custom_model_dir("another path");
        assert_eq!(
            sink.ensure_worker(&mut slot).err().as_deref(),
            Some("Missing Codec")
        );
        sink.set_custom_model_dir("");
        assert!(sink.ensure_worker(&mut slot).is_ok());
    }

    #[test]
    fn missing_worker_binary_sets_error_and_finishes_cleanly() {
        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: None,
            voices_json: None,
            base_dir: None,
            model_dir: None,
            use_metal: false,
            headless_audio: true,
            speed_file: None,
        });
        let events: Arc<Mutex<Vec<Action>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = events.clone();
        let emit: Emitter = Arc::new(move |a| {
            ev_clone.lock().unwrap().push(a);
        });
        sink.synthesize(
            vec![Verse {
                number: 1,
                text: "Test".into(),
            }],
            "ryan".into(),
            emit,
        );
        assert!(sink.last_error().is_some());
        assert_eq!(*events.lock().unwrap(), vec![Action::TtsFinished]);
    }

    #[cfg(unix)]
    #[test]
    fn only_requested_clones_are_registered_and_catalog_updates_reach_live_worker() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("frjohn.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        let script = dir.path().join("mock-clone-tts.sh");
        // Only succeeds if `register_voice` for "frjohn" arrives before `synthesize`.
        std::fs::write(
            &script,
            r#"#!/bin/sh
registered=""
echo '{"event":"hello","name":"mock","version":"0.1","protocol":1,"sample_rate":24000}'
while IFS= read -r line; do
  case "$line" in
    *'"op":"shutdown"'*)
      echo '{"event":"bye"}'
      exit 0
      ;;
    *'"op":"register_voice"'*)
      name=$(printf '%s' "$line" | sed -n 's/.*"name":"\([^"]*\)".*/\1/p')
      echo "$name" >> "$0.registrations"
      registered="$registered $name "
      echo "{\"event\":\"voice_registered\",\"name\":\"$name\"}"
      ;;
    *'"op":"synthesize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
      voice=$(printf '%s' "$line" | sed -n 's/.*"voice":"\([^"]*\)".*/\1/p')
      case "$registered" in
        *" $voice "*)
          echo "{\"event\":\"chunk\",\"id\":\"$id\",\"seq\":0,\"sample_rate\":24000,\"pcm_b64\":\"AAAAAA==\"}"
          echo "{\"event\":\"done\",\"id\":\"$id\",\"ok\":true,\"sample_rate\":24000,\"samples\":2,\"chunks\":1,\"cancelled\":false}"
          ;;
        *)
          echo "{\"event\":\"error\",\"id\":\"$id\",\"message\":\"unknown voice $voice\"}"
          ;;
      esac
      ;;
  esac
done
"#,
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: Some(script),
            voices_json: None,
            base_dir: None,
            model_dir: None,
            use_metal: false,
            headless_audio: true,
            speed_file: None,
        });
        let registrations = dir.path().join("mock-clone-tts.sh.registrations");
        sink.register_voice("unused", &wav, None).unwrap();
        // Register before worker has spawned.
        sink.register_voice("frjohn", &wav, Some("In the beginning"))
            .unwrap();

        let events: Arc<Mutex<Vec<Action>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = events.clone();
        let emit: Emitter = Arc::new(move |a| {
            ev_clone.lock().unwrap().push(a);
        });
        sink.synthesize(
            vec![Verse {
                number: 1,
                text: "In the beginning".into(),
            }],
            "frjohn".into(),
            emit,
        );
        assert_eq!(sink.last_error(), None);
        assert_eq!(
            *events.lock().unwrap(),
            vec![Action::TtsVerseStarted { number: 1 }, Action::TtsFinished]
        );

        let read_log = || std::fs::read_to_string(&registrations).unwrap();
        assert_eq!(read_log(), "frjohn\n");
        let play = |id: &str| {
            sink.synthesize(
                vec![Verse {
                    number: 1,
                    text: "Again".into(),
                }],
                id.into(),
                Arc::new(|_| {}),
            );
            assert_eq!(sink.last_error(), None);
        };
        play("frjohn");
        assert_eq!(read_log(), "frjohn\n");
        let mut catalog = VoiceCatalog::default();
        catalog
            .register_clone("newvoice", wav.clone(), None)
            .unwrap();
        sink.seed_clones(&catalog);
        play("newvoice");
        assert_eq!(read_log(), "frjohn\nnewvoice\n");
        sink.register_voice("newvoice", &wav, Some("New transcript"))
            .unwrap();
        assert_eq!(read_log(), "frjohn\nnewvoice\n");
        play("newvoice");
        assert_eq!(read_log(), "frjohn\nnewvoice\nnewvoice\n");
    }

    #[cfg(unix)]
    #[test]
    fn habakkuk_short_verse_one_releases_immediately_without_holding_for_long_chapter() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let v2_done_marker = dir.path().join("v2_done");
        let script = dir.path().join("mock-habakkuk-tts.sh");
        // Verse 1 returns immediately; Verses 2+ sleep 0.35s then touch v2_done_marker.
        // Verse 1 MUST emit TtsVerseStarted BEFORE v2_done_marker exists.
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
echo '{{"event":"hello","name":"mock","version":"0.1","protocol":1,"sample_rate":24000}}'
while IFS= read -r line; do
  case "$line" in
    *'"op":"shutdown"'*)
      echo '{{"event":"bye"}}'
      exit 0
      ;;
    *'"op":"synthesize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
      case "$id" in
        *-v1) ;;
        *)
          sleep 0.35
          touch "{}"
          ;;
      esac
      echo "{{\"event\":\"chunk\",\"id\":\"$id\",\"seq\":0,\"sample_rate\":24000,\"pcm_b64\":\"AAAAAA==\"}}"
      echo "{{\"event\":\"done\",\"id\":\"$id\",\"ok\":true,\"sample_rate\":24000,\"samples\":24000,\"chunks\":1,\"cancelled\":false}}"
      ;;
  esac
done
"#,
                v2_done_marker.display()
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: Some(script),
            voices_json: None,
            base_dir: None,
            model_dir: None,
            use_metal: false,
            headless_audio: true,
            speed_file: None,
        });

        let v1_started_before_v2: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
        let v1_clone = v1_started_before_v2.clone();
        let marker_clone = v2_done_marker.clone();
        let emit: Emitter = Arc::new(move |a| {
            if a == (Action::TtsVerseStarted { number: 1 }) {
                let mut g = v1_clone.lock().unwrap();
                if g.is_none() {
                    *g = Some(!marker_clone.exists());
                }
            }
        });

        let habakkuk = vec![
            Verse {
                number: 1,
                text: "The burden which Habakkuk the prophet did see.".into(),
            },
            Verse {
                number: 2,
                text: "O LORD, how long shall I cry, and thou wilt not hear! even cry out unto thee of violence, and thou wilt not save!".into(),
            },
            Verse {
                number: 3,
                text: "Why dost thou shew me iniquity, and cause me to behold grievance? for spoiling and violence are before me.".into(),
            },
            Verse {
                number: 4,
                text: "Therefore the law is slacked, and judgment doth never go forth: for the wicked doth compass about the righteous.".into(),
            },
        ];

        sink.synthesize(habakkuk, "tommy".into(), emit);
        let started_early = v1_started_before_v2
            .lock()
            .unwrap()
            .expect("Verse 1 must emit TtsVerseStarted");
        assert!(
            started_early,
            "Verse 1 was held silently until Verse 2 finished instead of releasing immediately!"
        );
    }

    #[test]
    fn desktop_audio_sink_routes_tts_to_remote_server_when_configured() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        // Build a valid 24 kHz mono PCM16 WAV (44-byte RIFF header + 240 samples).
        let num_samples: u32 = 240;
        let data_size = num_samples * 2;
        let mut wav = Vec::with_capacity(44 + data_size as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_size).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&24_000u32.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_size.to_le_bytes());
        for i in 0..num_samples {
            let sample: i16 = if i % 2 == 0 { 8000 } else { -8000 };
            wav.extend_from_slice(&sample.to_le_bytes());
        }

        let captured_requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let reqs_srv = captured_requests.clone();
        let wav_srv = wav.clone();

        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap();
                let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();
                reqs_srv.lock().unwrap().push(req_text);

                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    wav_srv.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(&wav_srv).unwrap();
                stream.flush().unwrap();
            }
        });

        // No local worker binary configured — proves remote routing handles synthesis directly.
        let sink = DesktopAudioSink::new(WorkerConfig {
            binary: None,
            voices_json: None,
            base_dir: None,
            model_dir: None,
            use_metal: false,
            headless_audio: true,
            speed_file: None,
        });
        sink.set_remote_server(Some(format!("http://{addr}")));

        let events: Arc<Mutex<Vec<Action>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_clone = events.clone();
        let emit: Emitter = Arc::new(move |a| {
            ev_clone.lock().unwrap().push(a);
        });

        let verses = vec![
            Verse {
                number: 1,
                text: "In the beginning was the Word.".into(),
            },
            Verse {
                number: 2,
                text: "And the Word was with God.".into(),
            },
        ];
        sink.synthesize(verses, "ryan".into(), emit);
        server.join().unwrap();

        assert_eq!(sink.last_error(), None);
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                Action::TtsVerseStarted { number: 1 },
                Action::TtsVerseStarted { number: 2 },
                Action::TtsFinished,
            ]
        );
        let reqs = captured_requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].starts_with("POST /v1/tts HTTP/1.1"));
        assert!(reqs[0].contains("\"voice\":\"ryan\""));
        assert!(reqs[0].contains("In the beginning was the Word."));
    }
}
