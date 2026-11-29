//! `mediagrab`: standalone pure-Rust library for extracting short 24 kHz mono
//! PCM/WAV audio clips from YouTube URLs or direct media URLs.

pub mod audio;
pub mod cipher;
pub mod download;
pub mod error;
pub mod format;
pub mod innertube;
pub mod js_eval;
pub mod url;

use regex::Regex;

use crate::audio::{decode_and_clip, AudioClip, ClipRange};
use crate::cipher::{resolve_stream_url, PlayerCache};
use crate::download::{download_chunked, estimate_byte_range, DownloadConfig, HttpClient};
use crate::error::{GrabError, Result};
use crate::format::select_best_audio;
use crate::innertube::{fetch_player_response, InnertubeClient};
use crate::js_eval::{JsEvaluator, MiniJsEvaluator};
use crate::url::{parse_url, MediaKind, ParsedTarget};

/// Request parameters for grabbing an audio clip.
#[derive(Debug, Clone)]
pub struct GrabRequest {
    /// YouTube URL or direct media URL.
    pub url: String,
    /// Optional clip start time in seconds (defaults to URL `t=`/`start=` if unset).
    pub start_sec: Option<f64>,
    /// Optional clip end time in seconds.
    pub end_sec: Option<f64>,
    /// Optional maximum clip duration cap in seconds.
    pub max_duration_sec: Option<f64>,
}

impl GrabRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            start_sec: None,
            end_sec: None,
            max_duration_sec: None,
        }
    }
}

/// Output of a successful [`MediaGrabber::grab`] call.
#[derive(Debug, Clone)]
pub struct GrabResult {
    /// 24 kHz mono PCM audio clip.
    pub clip: AudioClip,
    /// Video title if extracted from YouTube.
    pub title: Option<String>,
    /// Video author/channel if extracted from YouTube.
    pub author: Option<String>,
    /// Canonical source URL.
    pub source_url: String,
    /// YouTube video ID if the source was YouTube.
    pub video_id: Option<String>,
    /// Selected YouTube format `itag`, if applicable.
    pub format_itag: Option<u32>,
}

/// Main orchestrator for extracting and clipping audio from YouTube or direct URLs.
#[derive(Debug)]
pub struct MediaGrabber<H: HttpClient, J: JsEvaluator = MiniJsEvaluator> {
    http: H,
    js: J,
    cache: PlayerCache,
    download_cfg: DownloadConfig,
    clients: Vec<InnertubeClient>,
}

impl<H: HttpClient> MediaGrabber<H, MiniJsEvaluator> {
    /// Create a grabber with the built-in pure-Rust [`MiniJsEvaluator`].
    pub fn new(http: H) -> Self {
        Self::with_evaluator(http, MiniJsEvaluator)
    }
}

impl<H: HttpClient, J: JsEvaluator> MediaGrabber<H, J> {
    /// Create a grabber with a custom [`JsEvaluator`] implementation.
    pub fn with_evaluator(http: H, js: J) -> Self {
        Self {
            http,
            js,
            cache: PlayerCache::new(),
            download_cfg: DownloadConfig::default(),
            clients: InnertubeClient::DEFAULT_ORDER.to_vec(),
        }
    }

    pub fn with_download_config(mut self, cfg: DownloadConfig) -> Self {
        self.download_cfg = cfg;
        self
    }

    pub fn with_clients(mut self, clients: Vec<InnertubeClient>) -> Self {
        self.clients = clients;
        self
    }

    pub fn player_cache(&self) -> &PlayerCache {
        &self.cache
    }

    /// Grab an audio clip according to `req`.
    pub fn grab(&self, req: &GrabRequest) -> Result<GrabResult> {
        let target = parse_url(&req.url)?;
        let start_sec = req.start_sec.or_else(|| target.start_sec());
        let end_sec = match (start_sec, req.end_sec, req.max_duration_sec) {
            (Some(s), Some(e), Some(max_d)) => Some(e.min(s + max_d)),
            (None, Some(e), Some(max_d)) => Some(e.min(max_d)),
            (Some(s), None, Some(max_d)) => Some(s + max_d),
            (None, None, Some(max_d)) => Some(max_d),
            (_, e, None) => e,
        };
        let clip_range = ClipRange { start_sec, end_sec };
        clip_range.validate()?;

        match target {
            ParsedTarget::DirectMedia { url, hint, .. } => {
                let downloaded = download_chunked(&self.http, &url, None, &self.download_cfg)?;
                let detected_kind = resolve_media_kind(
                    hint,
                    downloaded.content_type.as_deref(),
                    &downloaded.bytes,
                )?;
                let clip = decode_and_clip(&downloaded.bytes, Some(detected_kind), clip_range)?;
                Ok(GrabResult {
                    clip,
                    title: None,
                    author: None,
                    source_url: url,
                    video_id: None,
                    format_itag: None,
                })
            }
            ParsedTarget::YouTube(yt) => {
                let player = fetch_player_response(&self.http, &yt.video_id, &self.clients)?;
                let best = select_best_audio(&player.adaptive_formats).ok_or_else(|| {
                    GrabError::NoSuitableFormat {
                        video_id: yt.video_id.clone(),
                    }
                })?;

                let (player_version, player_js_url) = self
                    .discover_player_js_info(&yt.video_id)
                    .unwrap_or_else(|_| ("default".to_string(), None));

                let stream_url = resolve_stream_url(
                    best,
                    &player_version,
                    || {
                        let js_url = player_js_url.ok_or_else(|| {
                            GrabError::PlayerChanged(
                                "could not discover base.js URL from watch page".to_string(),
                            )
                        })?;
                        let resp = self.http.get(&js_url, &[])?;
                        String::from_utf8(resp.body).map_err(|e| {
                            GrabError::PlayerChanged(format!("base.js is not UTF-8: {e}"))
                        })
                    },
                    &self.cache,
                    &self.js,
                )?;

                // Try byte-range download if start & end are specified and container supports it;
                // fall back to full download if partial decode fails.
                let byte_range = match (clip_range.start_sec, clip_range.end_sec) {
                    (Some(s), Some(e)) => estimate_byte_range(best, s, e),
                    _ => None,
                };

                let clip = if let Some(range) = byte_range {
                    let partial =
                        download_chunked(&self.http, &stream_url, Some(range), &self.download_cfg)?;
                    match decode_and_clip(&partial.bytes, Some(best.container), clip_range) {
                        Ok(c) => c,
                        Err(_) => {
                            let full = download_chunked(
                                &self.http,
                                &stream_url,
                                None,
                                &self.download_cfg,
                            )?;
                            decode_and_clip(&full.bytes, Some(best.container), clip_range)?
                        }
                    }
                } else {
                    let full = download_chunked(&self.http, &stream_url, None, &self.download_cfg)?;
                    decode_and_clip(&full.bytes, Some(best.container), clip_range)?
                };

                Ok(GrabResult {
                    clip,
                    title: Some(player.metadata.title),
                    author: Some(player.metadata.author),
                    source_url: format!("https://www.youtube.com/watch?v={}", yt.video_id),
                    video_id: Some(yt.video_id),
                    format_itag: Some(best.itag),
                })
            }
        }
    }

    fn discover_player_js_info(&self, video_id: &str) -> Result<(String, Option<String>)> {
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let resp = self.http.get(&watch_url, &[])?;
        let html = String::from_utf8_lossy(&resp.body);
        if let Some((ver, path)) = extract_player_js_path(&html) {
            let full_url = if path.starts_with("http") {
                path
            } else {
                format!("https://www.youtube.com{path}")
            };
            Ok((ver, Some(full_url)))
        } else {
            Ok(("default".to_string(), None))
        }
    }
}

/// Extract `(player_version, js_path)` from YouTube watch-page HTML.
pub fn extract_player_js_path(html: &str) -> Option<(String, String)> {
    let re = Regex::new(r#""jsUrl"\s*:\s*"(/s/player/([a-zA-Z0-9_-]+)/[^"]+\.js)""#).ok()?;
    let caps = re.captures(html)?;
    let path = caps.get(1)?.as_str().to_string();
    let ver = caps.get(2)?.as_str().to_string();
    Some((ver, path))
}

fn resolve_media_kind(
    ext_hint: MediaKind,
    content_type: Option<&str>,
    bytes: &[u8],
) -> Result<MediaKind> {
    let magic = MediaKind::from_magic_bytes(bytes);
    if magic != MediaKind::Unknown {
        return Ok(magic);
    }
    if let Some(ct) = content_type {
        let from_ct = MediaKind::from_content_type(ct);
        if from_ct != MediaKind::Unknown {
            return Ok(from_ct);
        }
    }
    if ext_hint != MediaKind::Unknown {
        return Ok(ext_hint);
    }
    Err(GrabError::UnsupportedMedia(
        content_type.unwrap_or("unknown").to_string(),
    ))
}
