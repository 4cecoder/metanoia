//! Innertube `player` API client profiles, request builder, and response parser.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::download::HttpClient;
use crate::error::{GrabError, Result};
use crate::format::{parse_mime_type, AudioFormat, ByteRange};

/// Innertube player endpoint.
pub const INNERTUBE_PLAYER_URL: &str =
    "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";

/// Innertube client profiles in yt-dlp's default audio-extraction fallback order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InnertubeClient {
    /// Apple Vision Pro client: no player JS and no PO token needed (yt-dlp default, 2026).
    VisionOs,
    /// Samsung Tizen TV (TVHTML5): yt-dlp's other default client (2026).
    TvSamsung,
    AndroidVr,
    Ios,
    Android,
    TvEmbedded,
    Web,
}

impl InnertubeClient {
    /// Default fallback sequence used when fetching a player response.
    /// Mirrors yt-dlp's defaults (`visionos`, `tv_samsung`) as of 2026-07, then older clients.
    /// Versions are refreshed from yt-dlp's `INNERTUBE_CLIENTS`; stale versions get "YouTube is
    /// no longer supported in this application or device".
    pub const DEFAULT_ORDER: [Self; 5] = [
        Self::VisionOs,
        Self::TvSamsung,
        Self::AndroidVr,
        Self::Ios,
        Self::Web,
    ];

    pub fn client_name(self) -> &'static str {
        match self {
            Self::VisionOs => "VISIONOS",
            Self::TvSamsung => "TVHTML5",
            Self::AndroidVr => "ANDROID_VR",
            Self::Ios => "IOS",
            Self::Android => "ANDROID",
            Self::TvEmbedded => "TVHTML5_SIMPLY_EMBEDDED_PLAYER",
            Self::Web => "WEB",
        }
    }

    pub fn client_version(self) -> &'static str {
        match self {
            Self::VisionOs => "1.02",
            Self::TvSamsung => "5.20260707",
            Self::AndroidVr => "1.65.10",
            Self::Ios => "21.26.4",
            Self::Android => "21.26.364",
            Self::TvEmbedded => "2.0",
            Self::Web => "2.20260708.00.00",
        }
    }

    pub fn user_agent(self) -> &'static str {
        match self {
            Self::VisionOs => "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
            Self::TvSamsung => "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
            Self::AndroidVr => "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
            Self::Ios => "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
            Self::Android => "com.google.android.youtube/21.26.364 (Linux; U; Android 11) gzip",
            Self::TvEmbedded => "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version",
            Self::Web => "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36",
        }
    }

    pub fn client_id(self) -> &'static str {
        match self {
            Self::VisionOs => "101",
            Self::TvSamsung => "7",
            Self::AndroidVr => "28",
            Self::Ios => "5",
            Self::Android => "3",
            Self::TvEmbedded => "85",
            Self::Web => "1",
        }
    }
}

/// Constructed HTTP POST request for Innertube `/youtubei/v1/player`.
#[derive(Debug, Clone)]
pub struct PlayerRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

/// Build an Innertube `player` API request for the given video ID and client profile.
pub fn build_player_request(video_id: &str, client: InnertubeClient) -> PlayerRequest {
    build_player_request_with(video_id, client, None)
}

/// [`build_player_request`] with the watch page's `VISITOR_DATA`. Without a visitor session
/// YouTube answers every client with "Sign in to confirm you're not a bot" (2026-11-30).
pub fn build_player_request_with(
    video_id: &str,
    client: InnertubeClient,
    visitor_data: Option<&str>,
) -> PlayerRequest {
    let mut client_ctx = json!({
        "clientName": client.client_name(),
        "clientVersion": client.client_version(),
        "hl": "en",
        "gl": "US",
    });
    if let (Some(v), Some(obj)) = (visitor_data, client_ctx.as_object_mut()) {
        obj.insert("visitorData".into(), json!(v));
    }

    if let Some(obj) = client_ctx.as_object_mut() {
        match client {
            InnertubeClient::VisionOs => {
                obj.insert("deviceMake".into(), json!("Apple"));
                obj.insert("deviceModel".into(), json!("RealityDevice17,1"));
                obj.insert("osName".into(), json!("visionOS"));
                obj.insert("osVersion".into(), json!("26.5.23O471"));
            }
            InnertubeClient::TvSamsung => {
                obj.insert("deviceMake".into(), json!("Samsung"));
                obj.insert("deviceModel".into(), json!("UKS9800"));
                obj.insert("osName".into(), json!("Tizen"));
                obj.insert("osVersion".into(), json!("2.4.0"));
            }
            InnertubeClient::AndroidVr => {
                obj.insert("deviceMake".into(), json!("Oculus"));
                obj.insert("deviceModel".into(), json!("Quest 3"));
                obj.insert("androidSdkVersion".into(), json!(32));
                obj.insert("osName".into(), json!("Android"));
                obj.insert("osVersion".into(), json!("12L"));
            }
            InnertubeClient::Ios => {
                obj.insert("deviceMake".into(), json!("Apple"));
                obj.insert("deviceModel".into(), json!("iPhone16,2"));
                obj.insert("osName".into(), json!("iPhone"));
                obj.insert("osVersion".into(), json!("18.3.2.22D82"));
            }
            InnertubeClient::Android => {
                obj.insert("androidSdkVersion".into(), json!(30));
                obj.insert("osName".into(), json!("Android"));
                obj.insert("osVersion".into(), json!("11"));
            }
            InnertubeClient::TvEmbedded | InnertubeClient::Web => {}
        }
    }

    let mut context = json!({ "client": client_ctx });
    if client == InnertubeClient::TvEmbedded {
        if let Some(obj) = context.as_object_mut() {
            obj.insert(
                "thirdParty".into(),
                json!({ "embedUrl": "https://www.youtube.com/" }),
            );
        }
    }

    let body = json!({
        "videoId": video_id,
        "context": context,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });

    let headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("User-Agent".to_string(), client.user_agent().to_string()),
        (
            "X-YouTube-Client-Name".to_string(),
            client.client_id().to_string(),
        ),
        (
            "X-YouTube-Client-Version".to_string(),
            client.client_version().to_string(),
        ),
        ("Origin".to_string(), "https://www.youtube.com".to_string()),
    ];
    let mut headers = headers;
    if let Some(v) = visitor_data {
        headers.push(("X-Goog-Visitor-Id".to_string(), v.to_string()));
    }

    PlayerRequest {
        url: INNERTUBE_PLAYER_URL.to_string(),
        headers,
        body,
    }
}

/// Metadata extracted from `videoDetails`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoMetadata {
    pub video_id: String,
    pub title: String,
    pub author: String,
    pub duration_secs: u64,
    pub is_live: bool,
}

/// Parsed Innertube `player` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerResponse {
    pub metadata: VideoMetadata,
    pub adaptive_formats: Vec<AudioFormat>,
    pub expires_in_seconds: Option<u64>,
}

/// Parse an Innertube `player` JSON payload into [`PlayerResponse`],
/// mapping `playabilityStatus` failures to typed [`GrabError`] variants.
pub fn parse_player_response(video_id: &str, json_str: &str) -> Result<PlayerResponse> {
    let root: Value = serde_json::from_str(json_str)
        .map_err(|e| GrabError::PlayerChanged(format!("invalid player JSON: {e}")))?;
    parse_player_value(video_id, &root)
}

/// Parse an already-deserialized Innertube `player` JSON [`Value`].
pub fn parse_player_value(video_id: &str, root: &Value) -> Result<PlayerResponse> {
    // 1. Check playabilityStatus
    let playability = root.get("playabilityStatus").ok_or_else(|| {
        GrabError::PlayerChanged("missing playabilityStatus in player response".to_string())
    })?;
    let status = playability
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("ERROR");
    let reason = playability
        .get("reason")
        .and_then(Value::as_str)
        .or_else(|| {
            playability
                .pointer("/errorScreen/playerErrorMessageRenderer/reason/simpleText")
                .and_then(Value::as_str)
        })
        .unwrap_or("")
        .to_string();

    if status != "OK" {
        return Err(classify_playability_error(video_id, status, &reason));
    }

    // 2. Parse videoDetails
    let details = root.get("videoDetails").ok_or_else(|| {
        GrabError::PlayerChanged("missing videoDetails in player response".to_string())
    })?;

    let is_live = details
        .get("isLive")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || details
            .get("isLiveContent")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && details
                .get("lengthSeconds")
                .and_then(parse_u64_field)
                .unwrap_or(0)
                == 0;

    if is_live {
        return Err(GrabError::LiveStream {
            video_id: video_id.to_string(),
        });
    }

    let metadata = VideoMetadata {
        video_id: details
            .get("videoId")
            .and_then(Value::as_str)
            .unwrap_or(video_id)
            .to_string(),
        title: details
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        author: details
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        duration_secs: details
            .get("lengthSeconds")
            .and_then(parse_u64_field)
            .unwrap_or(0),
        is_live: false,
    };

    // 3. Parse streamingData.adaptiveFormats (and formats fallback)
    let streaming = root.get("streamingData");
    let expires_in_seconds = streaming
        .and_then(|s| s.get("expiresInSeconds"))
        .and_then(parse_u64_field);

    let mut adaptive_formats = Vec::new();
    if let Some(arr) = streaming
        .and_then(|s| s.get("adaptiveFormats"))
        .and_then(Value::as_array)
    {
        for entry in arr {
            if let Some(fmt) = parse_format_entry(entry) {
                adaptive_formats.push(fmt);
            }
        }
    }

    Ok(PlayerResponse {
        metadata,
        adaptive_formats,
        expires_in_seconds,
    })
}

/// Fetch a [`PlayerResponse`] by trying client profiles in order until one succeeds
/// with playable audio formats (or returning the most specific terminal error).
pub fn fetch_player_response<H: HttpClient>(
    http: &H,
    video_id: &str,
    clients: &[InnertubeClient],
) -> Result<PlayerResponse> {
    fetch_player_response_with(http, video_id, clients, None)
}

/// [`fetch_player_response`] sending the watch page's visitor data (see
/// [`build_player_request_with`]).
pub fn fetch_player_response_with<H: HttpClient>(
    http: &H,
    video_id: &str,
    clients: &[InnertubeClient],
    visitor_data: Option<&str>,
) -> Result<PlayerResponse> {
    let mut last_err: Option<GrabError> = None;

    for &client in clients {
        let req = build_player_request_with(video_id, client, visitor_data);
        let body_str = serde_json::to_string(&req.body)
            .map_err(|e| GrabError::PlayerChanged(format!("serialize player request: {e}")))?;

        match http.post_json(&req.url, &req.headers, &body_str) {
            Ok(resp_body) => match parse_player_response(video_id, &resp_body) {
                Ok(parsed) => {
                    if crate::format::select_best_audio(&parsed.adaptive_formats).is_some() {
                        return Ok(parsed);
                    }
                    last_err = Some(GrabError::NoSuitableFormat {
                        video_id: video_id.to_string(),
                    });
                }
                Err(e @ (GrabError::Private { .. } | GrabError::LiveStream { .. })) => {
                    // Terminal video-level errors do not change across clients.
                    return Err(e);
                }
                Err(e) => {
                    // LOGIN_REQUIRED / PlayerChanged may succeed with another client profile.
                    last_err = Some(e);
                }
            },
            Err(e) => {
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| GrabError::NoSuitableFormat {
        video_id: video_id.to_string(),
    }))
}

fn classify_playability_error(video_id: &str, status: &str, reason: &str) -> GrabError {
    let lower = reason.to_ascii_lowercase();
    let vid = video_id.to_string();
    let msg = if reason.is_empty() {
        status.to_string()
    } else {
        reason.to_string()
    };

    if status == "LIVE_STREAM_OFFLINE" || lower.contains("live event will begin") {
        return GrabError::LiveStream { video_id: vid };
    }
    if lower.contains("private video") || lower.contains("this video is private") {
        return GrabError::Private {
            video_id: vid,
            reason: msg,
        };
    }
    if lower.contains("not available in your country")
        || lower.contains("blocked it in your country")
        || lower.contains("uploader has not made this video available in your country")
    {
        return GrabError::GeoBlocked {
            video_id: vid,
            reason: msg,
        };
    }
    if status == "LOGIN_REQUIRED"
        || lower.contains("confirm your age")
        || lower.contains("sign in to confirm")
        || lower.contains("age-restricted")
    {
        return GrabError::AgeRestricted {
            video_id: vid,
            reason: msg,
        };
    }
    GrabError::Unavailable {
        video_id: vid,
        reason: msg,
    }
}

fn parse_format_entry(v: &Value) -> Option<AudioFormat> {
    let itag = v.get("itag").and_then(parse_u64_field)? as u32;
    let mime_type = v.get("mimeType").and_then(Value::as_str)?.to_string();
    let (container, codec) = parse_mime_type(&mime_type);
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let signature_cipher = v
        .get("signatureCipher")
        .or_else(|| v.get("cipher"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let bitrate = v.get("bitrate").and_then(parse_u64_field).unwrap_or(0);
    let average_bitrate = v.get("averageBitrate").and_then(parse_u64_field);
    let audio_sample_rate = v
        .get("audioSampleRate")
        .and_then(parse_u64_field)
        .and_then(|n| u32::try_from(n).ok());
    let audio_channels = v
        .get("audioChannels")
        .and_then(parse_u64_field)
        .and_then(|n| u8::try_from(n).ok());
    let content_length = v.get("contentLength").and_then(parse_u64_field);
    let approx_duration_ms = v.get("approxDurationMs").and_then(parse_u64_field);
    let init_range = v.get("initRange").and_then(parse_byte_range);
    let index_range = v.get("indexRange").and_then(parse_byte_range);

    Some(AudioFormat {
        itag,
        url,
        signature_cipher,
        mime_type,
        codec,
        container,
        bitrate,
        average_bitrate,
        audio_sample_rate,
        audio_channels,
        content_length,
        approx_duration_ms,
        init_range,
        index_range,
    })
}

fn parse_u64_field(v: &Value) -> Option<u64> {
    if let Some(n) = v.as_u64() {
        Some(n)
    } else if let Some(s) = v.as_str() {
        s.parse::<u64>().ok()
    } else {
        None
    }
}

fn parse_byte_range(v: &Value) -> Option<ByteRange> {
    let start = v.get("start").and_then(parse_u64_field)?;
    let end = v.get("end").and_then(parse_u64_field)?;
    Some(ByteRange { start, end })
}
