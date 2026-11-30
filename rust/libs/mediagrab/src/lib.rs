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
use crate::innertube::{fetch_player_response_with, InnertubeClient};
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
                let downloaded = download_chunked(&self.http, &url, None, &[], &self.download_cfg)?;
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
                // One client at a time: a stream URL is only served to the client identity that
                // got it, and some clients' URLs are refused outright (HTTP 403), so on 403 the
                // next client gets its own player response and URL.
                // One watch-page fetch: player JS location plus the visitor session.
                let page = self.watch_page_info(&yt.video_id);
                let mut failures: Vec<String> = Vec::new();
                for &client in &self.clients {
                    match self.grab_youtube_as(&yt.video_id, client, clip_range, &page) {
                        Ok(res) => return Ok(res),
                        // Video-level facts: no client changes them.
                        Err(e @ (GrabError::Private { .. } | GrabError::LiveStream { .. })) => {
                            return Err(e)
                        }
                        // Everything else can be client-specific (retired client version, bot
                        // check, 403 on its stream URL), so record it and try the next client.
                        Err(e) => failures.push(format!("{}: {e}", client.client_name())),
                    }
                }
                if failures.is_empty() {
                    return Err(GrabError::NoSuitableFormat {
                        video_id: yt.video_id.clone(),
                    });
                }
                Err(GrabError::AllClientsFailed(failures.join("; ")))
            }
        }
    }

    /// Player response, stream URL and download, all as `client` (User-Agent included).
    fn grab_youtube_as(
        &self,
        video_id: &str,
        client: InnertubeClient,
        clip_range: ClipRange,
        page: &WatchPageInfo,
    ) -> Result<GrabResult> {
        let player = fetch_player_response_with(
            &self.http,
            video_id,
            &[client],
            page.visitor_data.as_deref(),
        )?;
        let best = select_best_audio(&player.adaptive_formats).ok_or_else(|| {
            GrabError::NoSuitableFormat {
                video_id: video_id.to_string(),
            }
        })?;

        let player_version = page.player_version.clone();
        let player_js_url = page.player_js_url.clone();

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
                String::from_utf8(resp.body)
                    .map_err(|e| GrabError::PlayerChanged(format!("base.js is not UTF-8: {e}")))
            },
            &self.cache,
            &self.js,
        )?;

        let mut headers = vec![("User-Agent".to_string(), client.user_agent().to_string())];
        if matches!(client, InnertubeClient::Web | InnertubeClient::TvEmbedded) {
            headers.push(("Origin".to_string(), "https://www.youtube.com".to_string()));
            headers.push((
                "Referer".to_string(),
                "https://www.youtube.com/".to_string(),
            ));
        }

        // Try byte-range download if start & end are specified and container supports it;
        // fall back to full download if partial decode fails.
        let byte_range = match (clip_range.start_sec, clip_range.end_sec) {
            (Some(s), Some(e)) => estimate_byte_range(best, s, e),
            _ => None,
        };
        let full = || download_chunked(&self.http, &stream_url, None, &headers, &self.download_cfg);
        let clip = if let Some(range) = byte_range {
            let partial = download_chunked(
                &self.http,
                &stream_url,
                Some(range),
                &headers,
                &self.download_cfg,
            )?;
            match decode_and_clip(&partial.bytes, Some(best.container), clip_range) {
                Ok(c) => c,
                Err(_) => decode_and_clip(&full()?.bytes, Some(best.container), clip_range)?,
            }
        } else {
            decode_and_clip(&full()?.bytes, Some(best.container), clip_range)?
        };

        Ok(GrabResult {
            clip,
            title: Some(player.metadata.title),
            author: Some(player.metadata.author),
            source_url: format!("https://www.youtube.com/watch?v={video_id}"),
            video_id: Some(video_id.to_string()),
            format_itag: Some(best.itag),
        })
    }

    /// Fetches the watch page once: base.js location and visitor data. Failures degrade to
    /// defaults (the player request then runs without a visitor session).
    fn watch_page_info(&self, video_id: &str) -> WatchPageInfo {
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let headers = [(
            "User-Agent".to_string(),
            InnertubeClient::Web.user_agent().to_string(),
        )];
        let html = match self.http.get(&watch_url, &headers) {
            Ok(resp) => String::from_utf8_lossy(&resp.body).into_owned(),
            Err(_) => String::new(),
        };
        let (player_version, player_js_url) = match extract_player_js_path(&html) {
            Some((ver, path)) if path.starts_with("http") => (ver, Some(path)),
            Some((ver, path)) => (ver, Some(format!("https://www.youtube.com{path}"))),
            None => ("default".to_string(), None),
        };
        WatchPageInfo {
            player_version,
            player_js_url,
            visitor_data: extract_visitor_data(&html),
        }
    }
}

/// What the watch page tells us before the player request.
struct WatchPageInfo {
    player_version: String,
    player_js_url: Option<String>,
    visitor_data: Option<String>,
}

/// `ytcfg` `VISITOR_DATA` from YouTube watch-page HTML (the anonymous visitor session).
pub fn extract_visitor_data(html: &str) -> Option<String> {
    let key = "\"VISITOR_DATA\":\"";
    let start = html.find(key)? + key.len();
    let end = html[start..].find('"')? + start;
    let v = &html[start..end];
    (!v.is_empty()).then(|| v.to_string())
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
