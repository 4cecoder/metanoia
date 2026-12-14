//! Thin Metanoia adapter over standalone `mediagrab`.
//!
//! Responsibilities:
//! - Deterministic cache path management for 24 kHz mono WAV reference clips
//! - Serializable [`ClipHandoff`] payload for desktop and Android JNI callers
//! - Clean [`MediaError`] mapping with stable error codes and retryability flags

pub mod clip;
pub mod lan_cache;
pub mod model_download;
pub mod voice_pack;
pub mod voice_share;

use std::path::{Path, PathBuf};

pub use clip::{
    media_kind_from_extension, read_clip_samples, suggest_clip, trim_and_write_wav, waveform_peaks,
};
pub use lan_cache::{discover_lan_peer_url, start_lan_cache_server};
pub use mediagrab::audio::{
    decode_and_clip, resample_mono, trim_samples, AudioClip, ClipRange, TARGET_SAMPLE_RATE,
};
#[cfg(feature = "net")]
pub use mediagrab::download::ReqwestHttpClient;
pub use mediagrab::download::{HttpClient, HttpResponse};
pub use mediagrab::url::MediaKind;
pub use mediagrab::GrabRequest;
pub use model_download::{
    ensure_model_file, is_present as model_is_present, model_path,
    partial_bytes as model_partial_bytes, total_installed_bytes as models_installed_summary,
    ModelDownloadError, ModelFile, EDGE_LLM_MODELS, QWEN3_CODEC_Q4_K_M, QWEN3_CODEC_Q8_0,
    QWEN3_EDGE_LLM_0_6B_Q4_K_M, QWEN3_EDGE_LLM_1_7B_Q4_K_M, QWEN3_MODELS, QWEN3_TALKER_Q4_K_M,
    QWEN3_TALKER_Q8_0, QWEN4_35B_A3B_IQ2_S, VOICE_PACK_1_OBB, VOICE_PACK_2_LEGENDS_OBB,
    VOICE_PACK_3_WWE_OBB, VOICE_PACK_OBBS,
};
pub use voice_pack::{install_voice_pack_obb, VoicePackEntry, VoicePackManifest};

use mediagrab::error::GrabError;
use mediagrab::js_eval::{JsEvaluator, MiniJsEvaluator};
use mediagrab::MediaGrabber;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Result alias using [`MediaError`].
pub type Result<T> = std::result::Result<T, MediaError>;

/// Clean error type for desktop and Android JNI callers.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("invalid URL: {0}")]
    InvalidUrl(String),

    #[error("media is unavailable ({video_id}): {reason}")]
    Unavailable { video_id: String, reason: String },

    #[error("video is private ({video_id})")]
    Private { video_id: String },

    #[error("video is age-restricted and requires sign-in ({video_id})")]
    AgeRestricted { video_id: String },

    #[error("live streams are not supported ({video_id})")]
    LiveStream { video_id: String },

    #[error("video is geo-blocked ({video_id})")]
    GeoBlocked { video_id: String },

    #[error("extractor needs update: {0}")]
    ExtractorOutdated(String),

    #[error("unsupported media format: {0}")]
    UnsupportedMedia(String),

    #[error("failed to decode audio: {0}")]
    Decode(String),

    #[error("network error: {0}")]
    Network(String),

    #[error("invalid clip range: {start_sec}s..{end_sec}s")]
    InvalidRange { start_sec: f64, end_sec: f64 },

    #[error("cache I/O error: {0}")]
    CacheIo(#[from] std::io::Error),
}

impl MediaError {
    /// Stable machine-readable error code for Android JNI and UI toast/banner mapping.
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::InvalidUrl(_) => "invalid_url",
            Self::Unavailable { .. } => "unavailable",
            Self::Private { .. } => "private",
            Self::AgeRestricted { .. } => "age_restricted",
            Self::LiveStream { .. } => "live_stream",
            Self::GeoBlocked { .. } => "geo_blocked",
            Self::ExtractorOutdated(_) => "extractor_outdated",
            Self::UnsupportedMedia(_) => "unsupported_media",
            Self::Decode(_) => "decode_error",
            Self::Network(_) => "network_error",
            Self::InvalidRange { .. } => "invalid_range",
            Self::CacheIo(_) => "cache_io",
        }
    }

    /// True if retrying the request later may succeed.
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Network(_))
    }
}

impl From<GrabError> for MediaError {
    fn from(err: GrabError) -> Self {
        match err {
            GrabError::InvalidUrl(m) => Self::InvalidUrl(m),
            GrabError::Unavailable { video_id, reason } => Self::Unavailable { video_id, reason },
            GrabError::Private { video_id, .. } => Self::Private { video_id },
            GrabError::AgeRestricted { video_id, .. } => Self::AgeRestricted { video_id },
            GrabError::LiveStream { video_id } => Self::LiveStream { video_id },
            GrabError::GeoBlocked { video_id, .. } => Self::GeoBlocked { video_id },
            GrabError::PlayerChanged(m) => Self::ExtractorOutdated(m),
            GrabError::NoSuitableFormat { video_id } => Self::Unavailable {
                video_id,
                reason: "no playable audio stream".to_string(),
            },
            GrabError::UnsupportedMedia(m) => Self::UnsupportedMedia(m),
            GrabError::Decode(m) => Self::Decode(m),
            GrabError::Network(m) => Self::Network(m),
            GrabError::AllClientsFailed(m) => {
                Self::ExtractorOutdated(format!("YouTube could not be reached as any client: {m}"))
            }
            // Every client was refused: YouTube changed what it requires for media downloads.
            e @ GrabError::Forbidden { .. } => {
                Self::ExtractorOutdated(format!("YouTube refused the audio download: {e}"))
            }
            GrabError::InvalidRange { start_sec, end_sec } => {
                Self::InvalidRange { start_sec, end_sec }
            }
            GrabError::Io(e) => Self::CacheIo(e),
        }
    }
}

/// Serializable handoff returned to desktop and Android voice-cloning callers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipHandoff {
    /// Path to the cached 24 kHz mono 16-bit PCM WAV file.
    pub wav_path: PathBuf,
    /// Sample rate in Hz (always 24000).
    pub sample_rate: u32,
    /// Number of mono PCM samples in the clip.
    pub sample_count: usize,
    /// Duration of the clip in seconds.
    pub duration_secs: f64,
    /// Optional title (e.g. YouTube video title).
    pub title: Option<String>,
    /// Optional author/channel.
    pub author: Option<String>,
    /// Canonical source URL or import label.
    pub source_url: String,
    /// True if served from the local clip cache without re-downloading.
    pub from_cache: bool,
}

/// Deterministic on-disk cache for extracted 24 kHz mono WAV reference clips.
#[derive(Debug, Clone)]
pub struct MediaCache {
    root: PathBuf,
}

impl MediaCache {
    /// Create a cache rooted at `root` (clips are stored under `<root>/clips/`).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Directory containing cached WAV clips.
    pub fn clips_dir(&self) -> PathBuf {
        self.root.join("clips")
    }

    /// Compute a deterministic SHA-256 cache key for `(source, start_sec, end_sec)`.
    pub fn cache_key(source: &str, start_sec: Option<f64>, end_sec: Option<f64>) -> String {
        let mut hasher = Sha256::new();
        hasher.update(source.trim().as_bytes());
        hasher.update(b"|");
        let start_ms = start_sec.map_or(-1_i64, |s| (s * 1000.0).round() as i64);
        let end_ms = end_sec.map_or(-1_i64, |e| (e * 1000.0).round() as i64);
        hasher.update(start_ms.to_le_bytes());
        hasher.update(end_ms.to_le_bytes());
        hex::encode(hasher.finalize())
    }

    /// Deterministic file path for a cache key.
    pub fn clip_path(&self, key: &str) -> PathBuf {
        self.clips_dir().join(format!("{key}.wav"))
    }

    /// Look up an existing cached WAV file path.
    pub fn get(&self, key: &str) -> Option<PathBuf> {
        let path = self.clip_path(key);
        path.is_file().then_some(path)
    }

    /// Atomically write WAV bytes to the cache (write to `.tmp` then rename).
    pub fn put_wav(&self, key: &str, wav_bytes: &[u8]) -> Result<PathBuf> {
        let dir = self.clips_dir();
        std::fs::create_dir_all(&dir)?;
        let final_path = self.clip_path(key);
        let tmp_path = dir.join(format!("{key}.wav.tmp"));
        std::fs::write(&tmp_path, wav_bytes)?;
        std::fs::rename(&tmp_path, &final_path)?;
        Ok(final_path)
    }

    /// Remove a cached clip if present.
    pub fn remove(&self, key: &str) -> Result<bool> {
        let path = self.clip_path(key);
        if path.exists() {
            std::fs::remove_file(path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Remove all cached `.wav` clips and return the count removed.
    pub fn clear(&self) -> Result<usize> {
        let dir = self.clips_dir();
        if !dir.is_dir() {
            return Ok(0);
        }
        let mut removed = 0;
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("wav") {
                std::fs::remove_file(path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Offline no-op [`HttpClient`] for callers that only use [`MediaService::import_bytes`].
#[derive(Debug, Default, Clone, Copy)]
pub struct OfflineHttp;

impl HttpClient for OfflineHttp {
    fn get(
        &self,
        url: &str,
        _headers: &[(String, String)],
    ) -> mediagrab::error::Result<HttpResponse> {
        Err(GrabError::Network(format!(
            "offline client cannot fetch {url}"
        )))
    }

    fn post_json(
        &self,
        url: &str,
        _headers: &[(String, String)],
        _body: &str,
    ) -> mediagrab::error::Result<String> {
        Err(GrabError::Network(format!(
            "offline client cannot post {url}"
        )))
    }
}

/// High-level media service wrapping `mediagrab` and [`MediaCache`].
#[derive(Debug)]
pub struct MediaService<H: HttpClient, J: JsEvaluator = MiniJsEvaluator> {
    grabber: MediaGrabber<H, J>,
    cache: MediaCache,
}

impl MediaService<OfflineHttp, MiniJsEvaluator> {
    /// Create a local-only media service suitable for file imports without network access.
    pub fn offline(cache_root: impl Into<PathBuf>) -> Self {
        Self::new(OfflineHttp, cache_root)
    }
}

impl<H: HttpClient> MediaService<H, MiniJsEvaluator> {
    pub fn new(http: H, cache_root: impl Into<PathBuf>) -> Self {
        Self {
            grabber: MediaGrabber::new(http),
            cache: MediaCache::new(cache_root),
        }
    }
}

impl<H: HttpClient, J: JsEvaluator> MediaService<H, J> {
    pub fn with_grabber(grabber: MediaGrabber<H, J>, cache: MediaCache) -> Self {
        Self { grabber, cache }
    }

    pub fn cache(&self) -> &MediaCache {
        &self.cache
    }

    /// Grab a clip from a YouTube or direct media URL, serving from cache on repeat calls.
    pub fn grab_clip(&self, req: &GrabRequest) -> Result<ClipHandoff> {
        let key = MediaCache::cache_key(&req.url, req.start_sec, req.end_sec);
        if let Some(cached_path) = self.cache.get(&key) {
            let (sample_count, duration_secs) = inspect_wav_metrics(&cached_path)?;
            return Ok(ClipHandoff {
                wav_path: cached_path,
                sample_rate: TARGET_SAMPLE_RATE,
                sample_count,
                duration_secs,
                title: None,
                author: None,
                source_url: req.url.clone(),
                from_cache: true,
            });
        }

        let res = self.grabber.grab(req)?;
        let wav_bytes = res.clip.to_wav_bytes()?;
        let wav_path = self.cache.put_wav(&key, &wav_bytes)?;

        Ok(ClipHandoff {
            wav_path,
            sample_rate: res.clip.sample_rate,
            sample_count: res.clip.samples.len(),
            duration_secs: res.clip.duration_secs(),
            title: res.title,
            author: res.author,
            source_url: res.source_url,
            from_cache: false,
        })
    }

    /// Import raw audio bytes (e.g. from Android share-sheet or desktop file picker),
    /// decode + trim + resample to 24 kHz mono WAV, and store in the cache.
    pub fn import_bytes(
        &self,
        label: &str,
        bytes: &[u8],
        hint: Option<MediaKind>,
        clip_range: ClipRange,
    ) -> Result<ClipHandoff> {
        let clip = decode_and_clip(bytes, hint, clip_range)?;
        let wav_bytes = clip.to_wav_bytes()?;
        let key = MediaCache::cache_key(label, clip_range.start_sec, clip_range.end_sec);
        let wav_path = self.cache.put_wav(&key, &wav_bytes)?;
        Ok(ClipHandoff {
            wav_path,
            sample_rate: clip.sample_rate,
            sample_count: clip.samples.len(),
            duration_secs: clip.duration_secs(),
            title: Some(label.to_string()),
            author: None,
            source_url: label.to_string(),
            from_cache: false,
        })
    }
}

/// Read sample count and duration from a standard 16-bit mono 24 kHz WAV file header.
fn inspect_wav_metrics(path: &Path) -> Result<(usize, f64)> {
    let bytes = std::fs::read(path)?;
    // Standard 44-byte PCM WAV header; 2 bytes per 16-bit mono sample.
    let data_bytes = bytes.len().saturating_sub(44);
    let sample_count = data_bytes / 2;
    let duration_secs = sample_count as f64 / TARGET_SAMPLE_RATE as f64;
    Ok((sample_count, duration_secs))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use mediagrab::download::HttpResponse;

    fn test_wav_bytes(duration_secs: f64) -> Vec<u8> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 24_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = Cursor::new(Vec::new());
        {
            let writer = hound::WavWriter::new(&mut cursor, spec);
            assert!(writer.is_ok(), "create WavWriter");
            if let Ok(mut writer) = writer {
                let n = (24_000.0 * duration_secs).round() as usize;
                for i in 0..n {
                    let s = ((i as f64 / 24_000.0) * 440.0 * std::f64::consts::TAU).sin() * 0.4;
                    assert!(writer.write_sample((s * i16::MAX as f64) as i16).is_ok());
                }
                assert!(writer.finalize().is_ok());
            }
        }
        cursor.into_inner()
    }

    struct MockHttp {
        wav: Vec<u8>,
        gets: AtomicUsize,
    }

    impl HttpClient for MockHttp {
        fn get(
            &self,
            _url: &str,
            _headers: &[(String, String)],
        ) -> mediagrab::error::Result<HttpResponse> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            Ok(HttpResponse {
                status: 200,
                content_type: Some("audio/wav".to_string()),
                content_length: Some(self.wav.len() as u64),
                content_range_total: None,
                body: self.wav.clone(),
            })
        }

        fn post_json(
            &self,
            _url: &str,
            _headers: &[(String, String)],
            _body: &str,
        ) -> mediagrab::error::Result<String> {
            Err(GrabError::Network("unused".to_string()))
        }
    }

    #[test]
    fn grab_clip_writes_cache_and_serves_second_call_from_cache() {
        let tmp = tempfile::tempdir();
        assert!(tmp.is_ok(), "tempdir");
        let Ok(tmp) = tmp else { return };
        let http = MockHttp {
            wav: test_wav_bytes(2.0),
            gets: AtomicUsize::new(0),
        };
        let service = MediaService::new(http, tmp.path());
        let req = GrabRequest {
            url: "https://example.org/voice.wav".to_string(),
            start_sec: Some(0.5),
            end_sec: Some(1.5),
            max_duration_sec: None,
        };

        let first = service.grab_clip(&req);
        assert!(first.is_ok(), "first grab failed: {first:?}");
        let Ok(h1) = first else { return };
        assert!(!h1.from_cache);
        assert!(h1.wav_path.is_file());
        assert_eq!(h1.sample_rate, TARGET_SAMPLE_RATE);
        assert!((h1.duration_secs - 1.0).abs() < 0.002);

        let second = service.grab_clip(&req);
        assert!(second.is_ok(), "second grab failed: {second:?}");
        let Ok(h2) = second else { return };
        assert!(h2.from_cache);
        assert_eq!(h2.wav_path, h1.wav_path);
        assert_eq!(h2.sample_count, h1.sample_count);

        // Cache clear removes the stored WAV.
        assert_eq!(service.cache().clear().ok(), Some(1));
        assert!(!h1.wav_path.exists());
    }

    #[test]
    fn import_bytes_trims_and_caches() {
        let tmp = tempfile::tempdir();
        assert!(tmp.is_ok(), "tempdir");
        let Ok(tmp) = tmp else { return };
        let http = MockHttp {
            wav: Vec::new(),
            gets: AtomicUsize::new(0),
        };
        let service = MediaService::new(http, tmp.path());
        let raw = test_wav_bytes(3.0);

        let handoff = service.import_bytes(
            "share-sheet-clip",
            &raw,
            Some(MediaKind::Wav),
            ClipRange {
                start_sec: Some(0.0),
                end_sec: Some(1.0),
            },
        );
        assert!(handoff.is_ok(), "import_bytes failed: {handoff:?}");
        if let Ok(h) = handoff {
            assert!(h.wav_path.is_file());
            assert!((h.duration_secs - 1.0).abs() < 0.002);
        }
    }

    #[test]
    fn error_mapping_codes_and_retryability() {
        let net: MediaError = GrabError::Network("timeout".to_string()).into();
        assert_eq!(net.error_code(), "network_error");
        assert!(net.is_retryable());

        let age: MediaError = GrabError::AgeRestricted {
            video_id: "abc".to_string(),
            reason: "age".to_string(),
        }
        .into();
        assert_eq!(age.error_code(), "age_restricted");
        assert!(!age.is_retryable());

        let changed: MediaError = GrabError::PlayerChanged("regex miss".to_string()).into();
        assert_eq!(changed.error_code(), "extractor_outdated");
        assert!(!changed.is_retryable());
    }
}
