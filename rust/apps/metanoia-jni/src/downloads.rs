//! Multimodal download manager for Android JNI:
//! - Resumable HTTP Range + SHA-256 verified GGUF model downloads
//! - Pure-Rust lifted-and-shifted `yt-dlp` (`mediagrab` / `metanoia-media`) audio extraction
//! - 24 kHz WAV waveform analysis, auto-cleanest-clip suggestion, and trim-to-voice-clone

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use metanoia_asr::{resample_24k_to_16k, AsrEngine, TranscribeOptions, WhisperAsr};
use metanoia_media::{
    ensure_model_file, model_download::sha256_file, read_clip_samples, suggest_clip,
    trim_and_write_wav, trim_samples, waveform_peaks, ClipRange, GrabRequest, HttpClient,
    MediaService, ModelFile, ReqwestHttpClient, QWEN3_CODEC_Q4_K_M, QWEN3_CODEC_Q8_0,
    QWEN3_EDGE_LLM_0_6B_Q4_K_M, QWEN3_EDGE_LLM_1_7B_Q4_K_M, QWEN3_TALKER_Q4_K_M, QWEN3_TALKER_Q8_0,
    TARGET_SAMPLE_RATE,
};
use serde::Serialize;

const WHISPER_MODEL: ModelFile = ModelFile {
    name: "model-tiny-q80.gguf",
    url: "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/model-tiny-q80.gguf",
    sha256: "edcc907db61aef092f1244dc1e53c55056b472be343e9bbb4dc12ebd4740392f",
    size: 41_841_632,
};

const WHISPER_TOKENIZER: ModelFile = ModelFile {
    name: "tokenizer-tiny.json",
    url: "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/tokenizer-tiny.json",
    sha256: "dfc530298b6fbed1a97c6472c575b026453706e2a204c7f7038f2c9d208b0759",
    size: 2_480_452,
};

static WHISPER_ENGINE: LazyLock<Mutex<Option<(PathBuf, WhisperAsr)>>> =
    LazyLock::new(|| Mutex::new(None));

const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
const RETRIES: usize = 3;
const WAVEFORM_BUCKETS: usize = 128;

/// Process-wide download manager for Android JNI.
pub static DOWNLOADS: LazyLock<DownloadManager> = LazyLock::new(DownloadManager::default);

#[derive(Debug, Clone, Serialize)]
pub struct DownloadJob {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub url: String,
    pub stage: String,
    pub status: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub output_path: Option<String>,
    pub error: Option<String>,
    pub metadata: serde_json::Value,
}

struct JobSlot {
    job: DownloadJob,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct DownloadManager {
    next_id: AtomicU64,
    jobs: Mutex<BTreeMap<String, JobSlot>>,
}

impl std::fmt::Debug for DownloadManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadManager").finish_non_exhaustive()
    }
}

impl DownloadManager {
    fn create_job(&self, kind: &str, title: String, url: String) -> (String, Arc<AtomicBool>) {
        let n = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("dl-{n}");
        let cancel = Arc::new(AtomicBool::new(false));
        let job = DownloadJob {
            id: id.clone(),
            kind: kind.to_owned(),
            title,
            url,
            stage: "Queued".to_owned(),
            status: "queued".to_owned(),
            bytes_done: 0,
            bytes_total: 0,
            output_path: None,
            error: None,
            metadata: serde_json::Value::Null,
        };
        if let Ok(mut map) = self.jobs.lock() {
            map.insert(
                id.clone(),
                JobSlot {
                    job,
                    cancel: cancel.clone(),
                },
            );
        }
        (id, cancel)
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut DownloadJob)) {
        if let Ok(mut map) = self.jobs.lock() {
            if let Some(slot) = map.get_mut(id) {
                f(&mut slot.job);
            }
        }
    }

    /// Cancels an active job if running.
    pub fn cancel(&self, id: &str) -> bool {
        if let Ok(mut map) = self.jobs.lock() {
            if let Some(slot) = map.get_mut(id) {
                slot.cancel.store(true, Ordering::SeqCst);
                if slot.job.status == "queued" || slot.job.status == "running" {
                    slot.job.status = "cancelled".to_owned();
                    slot.job.stage = "Cancelled".to_owned();
                }
                return true;
            }
        }
        false
    }

    /// Snapshot of all jobs (newest first) as JSON.
    pub fn snapshot_json(&self) -> String {
        let mut list: Vec<DownloadJob> = self
            .jobs
            .lock()
            .map(|m| m.values().map(|s| s.job.clone()).collect())
            .unwrap_or_default();
        list.reverse();
        serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
    }

    /// Starts a resumable GGUF / model file download in a background thread.
    pub fn start_gguf(
        &'static self,
        url: String,
        dest_dir: PathBuf,
        file_name: String,
        expected_sha256: Option<String>,
    ) -> Result<String, String> {
        let clean_url = url.trim().to_owned();
        if !clean_url.starts_with("http://") && !clean_url.starts_with("https://") {
            return Err("URL must start with http:// or https://".into());
        }
        let name = resolve_filename(&clean_url, &file_name)?;
        let (id, cancel) = self.create_job("gguf", name.clone(), clean_url.clone());
        let job_id = id.clone();

        std::thread::Builder::new()
            .name(format!("metanoia-{id}"))
            .spawn(move || {
                self.update(&job_id, |j| {
                    j.status = "running".to_owned();
                    j.stage = "Checking LAN cache".to_owned();
                });
                let lan_peer = metanoia_media::discover_lan_peer_url(&name, 300);
                let result = if let Some(ref lan_url) = lan_peer {
                    self.update(&job_id, |j| {
                        j.stage = "Transferring over LAN".to_owned();
                    });
                    run_gguf_download(
                        lan_url,
                        &dest_dir,
                        &name,
                        expected_sha256.as_deref(),
                        &cancel,
                        |stage, done, total| {
                            self.update(&job_id, |j| {
                                j.stage = format!("LAN · {stage}");
                                j.bytes_done = done;
                                j.bytes_total = total;
                            });
                        },
                    )
                    .or_else(|_| {
                        if cancel.load(Ordering::SeqCst) {
                            return Err("cancelled".to_owned());
                        }
                        self.update(&job_id, |j| {
                            j.stage = "Fallback to internet".to_owned();
                        });
                        run_gguf_download(
                            &clean_url,
                            &dest_dir,
                            &name,
                            expected_sha256.as_deref(),
                            &cancel,
                            |stage, done, total| {
                                self.update(&job_id, |j| {
                                    j.stage = stage.to_owned();
                                    j.bytes_done = done;
                                    j.bytes_total = total;
                                });
                            },
                        )
                    })
                } else {
                    self.update(&job_id, |j| {
                        j.stage = "Connecting".to_owned();
                    });
                    run_gguf_download(
                        &clean_url,
                        &dest_dir,
                        &name,
                        expected_sha256.as_deref(),
                        &cancel,
                        |stage, done, total| {
                            self.update(&job_id, |j| {
                                j.stage = stage.to_owned();
                                j.bytes_done = done;
                                j.bytes_total = total;
                            });
                        },
                    )
                };
                match result {
                    Ok(path) => self.update(&job_id, |j| {
                        j.status = "completed".to_owned();
                        j.stage = "Ready".to_owned();
                        j.output_path = Some(path.display().to_string());
                    }),
                    Err(err) if cancel.load(Ordering::SeqCst) => self.update(&job_id, |j| {
                        j.status = "cancelled".to_owned();
                        j.stage = "Cancelled".to_owned();
                        j.error = Some(err);
                    }),
                    Err(err) => self.update(&job_id, |j| {
                        j.status = "failed".to_owned();
                        j.stage = "Failed".to_owned();
                        j.error = Some(err);
                    }),
                }
            })
            .map_err(|e| format!("could not spawn download thread: {e}"))?;

        Ok(id)
    }

    /// Starts a pure-Rust `mediagrab` (lifted-and-shifted `yt-dlp`) audio extraction job.
    pub fn start_media_grab(
        &'static self,
        url: String,
        cache_dir: PathBuf,
        start_sec: Option<f64>,
        end_sec: Option<f64>,
    ) -> Result<String, String> {
        let clean_url = url.trim().to_owned();
        if clean_url.is_empty() {
            return Err("paste a YouTube or direct audio URL".into());
        }
        let (id, cancel) = self.create_job("mediagrab", clean_url.clone(), clean_url.clone());
        let job_id = id.clone();

        std::thread::Builder::new()
            .name(format!("metanoia-{id}"))
            .spawn(move || {
                self.update(&job_id, |j| {
                    j.status = "running".to_owned();
                    j.stage = "Resolving audio stream (yt-dlp port)".to_owned();
                });
                let res = (|| -> Result<(PathBuf, serde_json::Value, Option<String>), String> {
                    if cancel.load(Ordering::SeqCst) {
                        return Err("cancelled".into());
                    }
                    let http = ReqwestHttpClient::new(60)
                        .map_err(|e| format!("HTTP client error: {e}"))?;
                    let svc = MediaService::new(http, &cache_dir);
                    self.update(&job_id, |j| {
                        j.stage = "Downloading & decoding 24 kHz WAV".to_owned();
                    });
                    let req = GrabRequest {
                        url: clean_url.clone(),
                        start_sec,
                        end_sec,
                        max_duration_sec: Some(120.0),
                    };
                    let handoff = svc.grab_clip(&req).map_err(|e| e.to_string())?;
                    if cancel.load(Ordering::SeqCst) {
                        return Err("cancelled".into());
                    }
                    self.update(&job_id, |j| {
                        j.stage = "Analyzing waveform & cleanest clip".to_owned();
                    });
                    let analysis = analyze_wav(&handoff.wav_path)?;
                    let meta = serde_json::json!({
                        "wav_path": handoff.wav_path.display().to_string(),
                        "title": handoff.title,
                        "author": handoff.author,
                        "from_cache": handoff.from_cache,
                        "duration_secs": analysis.duration_secs,
                        "suggested_start": analysis.suggested_start,
                        "suggested_end": analysis.suggested_end,
                        "peaks": analysis.peaks,
                    });
                    Ok((handoff.wav_path, meta, handoff.title))
                })();

                match res {
                    Ok((path, meta, title)) => self.update(&job_id, |j| {
                        if let Some(t) = title {
                            if !t.trim().is_empty() {
                                j.title = t;
                            }
                        }
                        j.status = "completed".to_owned();
                        j.stage = "Ready to trim".to_owned();
                        j.output_path = Some(path.display().to_string());
                        j.metadata = meta;
                    }),
                    Err(err) if cancel.load(Ordering::SeqCst) => self.update(&job_id, |j| {
                        j.status = "cancelled".to_owned();
                        j.stage = "Cancelled".to_owned();
                        j.error = Some(err);
                    }),
                    Err(err) => self.update(&job_id, |j| {
                        j.status = "failed".to_owned();
                        j.stage = "Failed".to_owned();
                        j.error = Some(err);
                    }),
                }
            })
            .map_err(|e| format!("could not spawn mediagrab thread: {e}"))?;

        Ok(id)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WavAnalysis {
    pub wav_path: String,
    pub duration_secs: f32,
    pub suggested_start: f32,
    pub suggested_end: f32,
    pub peaks: Vec<f32>,
}

/// Analyzes any 24 kHz WAV clip for waveform bars and cleanest 10-20s speech window.
pub fn analyze_wav(wav_path: &Path) -> Result<WavAnalysis, String> {
    let clip = read_clip_samples(wav_path).map_err(|e| format!("cannot read WAV: {e}"))?;
    let duration_secs = clip.samples.len() as f32 / TARGET_SAMPLE_RATE as f32;
    let (suggested_start, suggested_end) = suggest_clip(&clip.samples, 10.0, 20.0);
    let peaks = waveform_peaks(&clip.samples, WAVEFORM_BUCKETS);
    Ok(WavAnalysis {
        wav_path: wav_path.display().to_string(),
        duration_secs,
        suggested_start,
        suggested_end,
        peaks,
    })
}

pub fn analyze_wav_json(wav_path: &Path) -> Result<String, String> {
    let a = analyze_wav(wav_path)?;
    serde_json::to_string(&a).map_err(|e| format!("json error: {e}"))
}

/// Trims `source_wav` to `[start_sec, end_sec]` at 24 kHz mono and registers it as a Qwen3 voice.
pub fn trim_and_register_voice(
    source_wav: &Path,
    voices_dir: &Path,
    name: &str,
    start_sec: f32,
    end_sec: f32,
    transcript: Option<&str>,
) -> Result<String, String> {
    let clip = read_clip_samples(source_wav).map_err(|e| format!("cannot read WAV: {e}"))?;
    fs::create_dir_all(voices_dir).map_err(|e| format!("cannot create voices dir: {e}"))?;
    let staged = voices_dir.join(".trim_staging.wav");
    trim_and_write_wav(&clip.samples, start_sec, end_sec, &staged)
        .map_err(|e| format!("trim failed: {e}"))?;
    let res = crate::qwen_tts::register_voice(voices_dir, name, &staged, transcript);
    let _ = fs::remove_file(&staged);
    res
}

/// Magic Transcribe: ensures Whisper Tiny (42 MB, checking Steam-style LAN cache first) is
/// downloaded into `models_dir`, trims `wav_path` to `[start_sec, end_sec]`, resamples to
/// 16 kHz, and returns the transcribed speech text for high-fidelity ICL voice cloning.
pub fn transcribe_clip(
    models_dir: &Path,
    wav_path: &Path,
    start_sec: f32,
    end_sec: f32,
) -> Result<String, String> {
    let clip = read_clip_samples(wav_path).map_err(|e| format!("cannot read wav: {e}"))?;
    let start = start_sec.max(0.0);
    let end = end_sec.max(start + 0.5);
    let trimmed = trim_samples(
        &clip.samples,
        TARGET_SAMPLE_RATE,
        ClipRange {
            start_sec: Some(f64::from(start)),
            end_sec: Some(f64::from(end)),
        },
    );
    if trimmed.is_empty() {
        return Err("selected audio window is empty".into());
    }
    let audio_16k = resample_24k_to_16k(&trimmed);

    let mut guard = WHISPER_ENGINE
        .lock()
        .map_err(|_| "whisper lock poisoned".to_owned())?;
    let needs_load = guard
        .as_ref()
        .is_none_or(|(loaded_dir, _)| loaded_dir != models_dir);
    if needs_load {
        let http = ReqwestHttpClient::new(60).map_err(|e| format!("network error: {e}"))?;
        let model_path = ensure_model_file(&http, models_dir, &WHISPER_MODEL, &mut |_, _| {})
            .map_err(|e| format!("Whisper model download failed: {e}"))?;
        let tok_path = ensure_model_file(&http, models_dir, &WHISPER_TOKENIZER, &mut |_, _| {})
            .map_err(|e| format!("Whisper tokenizer download failed: {e}"))?;
        let asr = WhisperAsr::from_gguf_with_tokenizer_cpu(&model_path, &tok_path)
            .map_err(|e| format!("Whisper load failed: {e}"))?;
        *guard = Some((models_dir.to_path_buf(), asr));
    }
    let Some((_, asr)) = guard.as_ref() else {
        return Err("Whisper engine unavailable".into());
    };
    let opts = TranscribeOptions {
        use_vad: false,
        word_timestamps: false,
        language: Some("en".to_owned()),
        ..TranscribeOptions::default()
    };
    let transcript = asr
        .transcribe(&audio_16k, &opts)
        .map_err(|e| format!("transcription failed: {e}"))?;
    Ok(transcript.text.trim().to_owned())
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelPreset {
    pub id: String,
    pub label: String,
    pub file_name: String,
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub installed: bool,
    pub installed_bytes: u64,
    pub partial_bytes: u64,
}

/// Catalog of known GGUF / model files and their on-disk status in `models_dir`.
pub fn catalog_json(models_dir: &Path) -> String {
    let presets = [
        (
            "qwen3_talker_q4",
            "Qwen3-TTS Talker 0.6B · Fast Mobile (Q4_K_M, 629 MB)",
            QWEN3_TALKER_Q4_K_M.name,
            QWEN3_TALKER_Q4_K_M.url,
            QWEN3_TALKER_Q4_K_M.sha256,
            QWEN3_TALKER_Q4_K_M.size,
        ),
        (
            "qwen3_talker_q8",
            "Qwen3-TTS Talker 0.6B · Studio (Q8_0, 993 MB)",
            QWEN3_TALKER_Q8_0.name,
            QWEN3_TALKER_Q8_0.url,
            QWEN3_TALKER_Q8_0.sha256,
            QWEN3_TALKER_Q8_0.size,
        ),
        (
            "qwen3_codec_q4",
            "Qwen3-TTS 12 Hz Codec · Compact (Q4_K_M, 255 MB)",
            QWEN3_CODEC_Q4_K_M.name,
            QWEN3_CODEC_Q4_K_M.url,
            QWEN3_CODEC_Q4_K_M.sha256,
            QWEN3_CODEC_Q4_K_M.size,
        ),
        (
            "qwen3_codec_q8",
            "Qwen3-TTS 12 Hz Codec · Studio (Q8_0, 291 MB)",
            QWEN3_CODEC_Q8_0.name,
            QWEN3_CODEC_Q8_0.url,
            QWEN3_CODEC_Q8_0.sha256,
            QWEN3_CODEC_Q8_0.size,
        ),
        (
            "whisper_tiny_gguf",
            "Whisper Tiny Verifier (Q8_0 GGUF, 42 MB)",
            "model-tiny-q80.gguf",
            "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/model-tiny-q80.gguf",
            "edcc907db61aef092f1244dc1e53c55056b472be343e9bbb4dc12ebd4740392f",
            41_841_632u64,
        ),
        (
            "whisper_tiny_tok",
            "Whisper Tiny Tokenizer (JSON, 2.5 MB)",
            "tokenizer-tiny.json",
            "https://huggingface.co/lmz/candle-whisper/resolve/02d8350e5402f18725eadb6101b4963d181b0b5e/tokenizer-tiny.json",
            "dfc530298b6fbed1a97c6472c575b026453706e2a204c7f7038f2c9d208b0759",
            2_480_452u64,
        ),
        (
            "qwen3_edge_llm_0_6b",
            "Qwen3 0.6B Edge LLM · Fast Voice Call (Q4_K_M, 378 MB)",
            QWEN3_EDGE_LLM_0_6B_Q4_K_M.name,
            QWEN3_EDGE_LLM_0_6B_Q4_K_M.url,
            QWEN3_EDGE_LLM_0_6B_Q4_K_M.sha256,
            QWEN3_EDGE_LLM_0_6B_Q4_K_M.size,
        ),
        (
            "qwen3_edge_llm_1_7b",
            "Qwen3 1.7B Edge LLM · Deep Study (Q4_K_M, 1.03 GB)",
            QWEN3_EDGE_LLM_1_7B_Q4_K_M.name,
            QWEN3_EDGE_LLM_1_7B_Q4_K_M.url,
            QWEN3_EDGE_LLM_1_7B_Q4_K_M.sha256,
            QWEN3_EDGE_LLM_1_7B_Q4_K_M.size,
        ),
        (
            "qwen4_35b_a3b_iq2_s",
            "Qwen4 35B-A3B MoE · Mobile Split (IQ2_S, 11.88 GB · <=3.5 GB RSS)",
            metanoia_media::QWEN4_35B_A3B_IQ2_S.name,
            metanoia_media::QWEN4_35B_A3B_IQ2_S.url,
            metanoia_media::QWEN4_35B_A3B_IQ2_S.sha256,
            metanoia_media::QWEN4_35B_A3B_IQ2_S.size,
        ),
        (
            "chibi_avatar_sdxs",
            "Chibi Avatar Gen · 256px Fast 1-Step UNet (Optional, 330 MB)",
            "sdxs-512-0.9-unet-q4.gguf",
            "https://huggingface.co/IDKiro/sdxs-512-0.9/resolve/main/unet/diffusion_pytorch_model.safetensors",
            "",
            346_030_080u64,
        ),
        (
            "voice_pack_2_legends",
            "Voice Pack 2 (Legends) · Morgan Freeman, Arnold Schwarzenegger, Sir David Attenborough, Michael Jackson (2.00 MB)",
            "metanoia-voices-pack2-2026.12.13.obb",
            "https://github.com/4cecoder/metanoia/releases/download/2026.12.13/metanoia-voices-pack2-2026.12.13.obb",
            "",
            2_097_152u64,
        ),
        (
            "voice_pack_3_wwe",
            "Voice Pack 3 (WWE) · The Rock, Stone Cold Steve Austin, Macho Man Randy Savage, The Undertaker (2.02 MB)",
            "metanoia-voices-pack3-wwe-2026.12.13.obb",
            "https://github.com/4cecoder/metanoia/releases/download/2026.12.13/metanoia-voices-pack3-wwe-2026.12.13.obb",
            "",
            2_118_124u64,
        ),
    ];

    let entries: Vec<ModelPreset> = presets
        .into_iter()
        .map(|(id, label, file_name, url, sha256, size_bytes)| {
            let path = models_dir.join(file_name);
            let part = models_dir.join(format!("{file_name}.part"));
            let installed_bytes = fs::metadata(&path).map_or(0, |m| m.len());
            let partial_bytes = fs::metadata(&part).map_or(0, |m| m.len());
            ModelPreset {
                id: id.to_owned(),
                label: label.to_owned(),
                file_name: file_name.to_owned(),
                url: url.to_owned(),
                sha256: sha256.to_owned(),
                size_bytes,
                installed: installed_bytes > 0,
                installed_bytes,
                partial_bytes,
            }
        })
        .collect();

    serde_json::to_string(&entries).unwrap_or_else(|_| "[]".into())
}

fn resolve_filename(url: &str, explicit: &str) -> Result<String, String> {
    let raw = if !explicit.trim().is_empty() {
        explicit.trim()
    } else {
        let without_query = url.split('?').next().unwrap_or(url);
        without_query.rsplit('/').next().unwrap_or("")
    };
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        return Err("could not infer a safe filename from URL; enter one manually".into());
    }
    Ok(clean)
}

fn run_gguf_download(
    url: &str,
    dest_dir: &Path,
    file_name: &str,
    expected_sha256: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&str, u64, u64),
) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("cannot create models dir: {e}"))?;
    let dest = dest_dir.join(file_name);
    let part = dest_dir.join(format!("{file_name}.part"));

    let http = ReqwestHttpClient::new(60).map_err(|e| format!("HTTP client error: {e}"))?;
    let mut have = fs::metadata(&part).map_or(0, |m| m.len());
    let mut total: u64 = 0;

    let mut out = Some(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part)
            .map_err(|e| format!("cannot open part file: {e}"))?,
    );

    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled by user".into());
        }
        let end = if total > 0 {
            (have + CHUNK_BYTES - 1).min(total - 1)
        } else {
            have + CHUNK_BYTES - 1
        };
        let headers = [("Range".to_owned(), format!("bytes={have}-{end}"))];
        let resp = fetch_with_retries(&http, url, &headers)?;

        if resp.status == 416 && have > 0 {
            if total > 0 && have >= total {
                break;
            }
            // Stale/oversized .part file: reset cleanly and restart from byte 0.
            out.take();
            let _ = fs::remove_file(&part);
            out = Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&part)
                    .map_err(|e| format!("cannot recreate {}: {e}", part.display()))?,
            );
            have = 0;
            continue;
        }
        if resp.status == 200 {
            // Server ignored Range and returned the full file.
            out.take();
            fs::write(&part, &resp.body).map_err(|e| format!("write error: {e}"))?;
            have = resp.body.len() as u64;
            total = have;
            on_progress("Downloading", have, total);
            break;
        }
        if resp.status != 206 {
            return Err(format!("HTTP {}", resp.status));
        }

        if total == 0 {
            if let Some(t) = resp.content_range_total {
                total = t;
            }
        }
        if resp.body.is_empty() {
            if total > 0 && have < total {
                return Err(format!("truncated download at {have}/{total} bytes"));
            }
            break;
        }
        if let Some(f) = out.as_mut() {
            f.write_all(&resp.body)
                .map_err(|e| format!("write error: {e}"))?;
        }
        have += resp.body.len() as u64;
        on_progress("Downloading", have, total.max(have));

        if total > 0 && have >= total {
            break;
        }
        if total == 0 && (resp.body.len() as u64) < CHUNK_BYTES {
            break;
        }
    }

    if let Some(mut f) = out.take() {
        f.flush().map_err(|e| format!("flush error: {e}"))?;
    }

    if let Some(want) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        on_progress("Verifying SHA-256", have, total.max(have));
        let actual = sha256_file(&part).map_err(|e| format!("hash error: {e}"))?;
        if !actual.eq_ignore_ascii_case(want) {
            let _ = fs::remove_file(&part);
            return Err(format!("SHA-256 mismatch (expected {want}, got {actual})"));
        }
    }

    fs::rename(&part, &dest).map_err(|e| format!("rename error: {e}"))?;
    on_progress("Ready", have, total.max(have));
    Ok(dest)
}

fn fetch_with_retries<H: HttpClient>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<metanoia_media::HttpResponse, String> {
    let mut last = String::new();
    for _ in 0..=RETRIES {
        match http.get(url, headers) {
            Ok(r) if matches!(r.status, 200 | 206 | 416) => return Ok(r),
            Ok(r) => last = format!("HTTP {}", r.status),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("network error: {last}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn resolves_safe_filename_from_hf_url() {
        let name = resolve_filename(
            "https://huggingface.co/foo/bar/resolve/main/model-Q8_0.gguf?download=true",
            "",
        )
        .unwrap();
        assert_eq!(name, "model-Q8_0.gguf");
    }

    #[test]
    fn analyze_and_trim_register_voice_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("src.wav");
        let voices = dir.path().join("voices");
        // Write 2 seconds of 24 kHz mono 16-bit PCM sine-ish tone.
        let sr = 24_000u32;
        let num_samples = sr * 2;
        let data_size = num_samples * 2;
        let mut out = Vec::with_capacity(44 + data_size as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_size).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&sr.to_le_bytes());
        out.extend_from_slice(&(sr * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_size.to_le_bytes());
        for i in 0..num_samples {
            let s = ((i as f32 * 0.05).sin() * 12_000.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
        fs::write(&wav, out).unwrap();

        let analysis = analyze_wav(&wav).unwrap();
        assert!((analysis.duration_secs - 2.0).abs() < 0.05);
        assert_eq!(analysis.peaks.len(), WAVEFORM_BUCKETS);
        assert!(analysis.suggested_end > analysis.suggested_start);

        let saved =
            trim_and_register_voice(&wav, &voices, "Studio Voice", 0.2, 1.5, Some("Test")).unwrap();
        assert_eq!(saved, "studio_voice");
        assert!(voices.join("studio_voice.wav").is_file());
        assert!(voices.join("voices.json").is_file());
    }

    #[test]
    fn download_manager_tracks_and_cancels_jobs() {
        let mgr = DownloadManager::default();
        let (id, cancel) =
            mgr.create_job("gguf", "test.gguf".into(), "https://example.com/a".into());
        assert!(!cancel.load(Ordering::SeqCst));
        assert!(mgr.cancel(&id));
        assert!(cancel.load(Ordering::SeqCst));
        let snap: Vec<serde_json::Value> = serde_json::from_str(&mgr.snapshot_json()).unwrap();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0]["status"], "cancelled");
    }

    #[test]
    fn catalog_reports_installed_and_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("model-tiny-q80.gguf.part"), vec![0u8; 1024]).unwrap();
        let raw = catalog_json(dir.path());
        let list: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
        let whisper = list
            .iter()
            .find(|v| v["id"] == "whisper_tiny_gguf")
            .unwrap();
        assert_eq!(whisper["installed"], false);
        assert_eq!(whisper["partial_bytes"], 1024);

        let pack2 = list
            .iter()
            .find(|v| v["id"] == "voice_pack_2_legends")
            .unwrap();
        assert_eq!(pack2["file_name"], "metanoia-voices-pack2-2026.12.13.obb");

        let pack3 = list.iter().find(|v| v["id"] == "voice_pack_3_wwe").unwrap();
        assert_eq!(
            pack3["file_name"],
            "metanoia-voices-pack3-wwe-2026.12.13.obb"
        );
    }
}
