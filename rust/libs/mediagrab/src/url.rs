//! URL parsing for YouTube links and direct media URLs.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{GrabError, Result};

/// Supported direct audio container/codec hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Wav,
    Mp3,
    M4a,
    Ogg,
    Opus,
    Flac,
    Webm,
    Aac,
    Unknown,
}

impl MediaKind {
    /// File extension typically associated with this media kind.
    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::Wav => Some("wav"),
            Self::Mp3 => Some("mp3"),
            Self::M4a => Some("m4a"),
            Self::Ogg => Some("ogg"),
            Self::Opus => Some("opus"),
            Self::Flac => Some("flac"),
            Self::Webm => Some("webm"),
            Self::Aac => Some("aac"),
            Self::Unknown => None,
        }
    }

    /// Infer [`MediaKind`] from a URL path extension.
    pub fn from_extension(ext: &str) -> Self {
        match ext
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "wav" | "wave" => Self::Wav,
            "mp3" => Self::Mp3,
            "m4a" | "mp4" | "m4b" => Self::M4a,
            "ogg" | "oga" => Self::Ogg,
            "opus" => Self::Opus,
            "flac" => Self::Flac,
            "webm" | "weba" => Self::Webm,
            "aac" => Self::Aac,
            _ => Self::Unknown,
        }
    }

    /// Infer [`MediaKind`] from an HTTP `Content-Type` header value.
    pub fn from_content_type(content_type: &str) -> Self {
        let mime = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Self::Wav,
            "audio/mpeg" | "audio/mp3" => Self::Mp3,
            "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Self::M4a,
            "audio/ogg" | "application/ogg" => Self::Ogg,
            "audio/opus" => Self::Opus,
            "audio/flac" | "audio/x-flac" => Self::Flac,
            "audio/webm" => Self::Webm,
            "audio/aac" | "audio/aacp" => Self::Aac,
            _ => Self::Unknown,
        }
    }

    /// Sniff magic bytes at the start of an audio payload.
    pub fn from_magic_bytes(bytes: &[u8]) -> Self {
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
            return Self::Wav;
        }
        if bytes.len() >= 4 && &bytes[0..4] == b"OggS" {
            return Self::Ogg;
        }
        if bytes.len() >= 4 && &bytes[0..4] == b"fLaC" {
            return Self::Flac;
        }
        if bytes.len() >= 4 && &bytes[0..4] == b"\x1A\x45\xDF\xA3" {
            return Self::Webm;
        }
        if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
            return Self::M4a;
        }
        if bytes.len() >= 3 && &bytes[0..3] == b"ID3" {
            return Self::Mp3;
        }
        if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
            return Self::Mp3;
        }
        Self::Unknown
    }
}

/// Parsed YouTube video reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct YouTubeRef {
    /// 11-character YouTube video ID.
    pub video_id: String,
    /// Optional timestamp start in seconds (`t=` or `start=`).
    pub start_sec: Option<f64>,
}

/// Parsed input target: either a YouTube video or a direct media URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ParsedTarget {
    YouTube(YouTubeRef),
    DirectMedia {
        url: String,
        hint: MediaKind,
        start_sec: Option<f64>,
    },
}

impl ParsedTarget {
    /// Default clip start time extracted from the URL (`t=` / `start=`), if present.
    pub fn start_sec(&self) -> Option<f64> {
        match self {
            Self::YouTube(r) => r.start_sec,
            Self::DirectMedia { start_sec, .. } => *start_sec,
        }
    }
}

/// Validate a YouTube 11-character video ID (`[A-Za-z0-9_-]{11}`).
pub fn is_valid_youtube_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Parse a YouTube timestamp string such as `"90"`, `"90s"`, `"1m30s"`, `"1h2m3s"`, `"12.5"`.
pub fn parse_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(secs) = s.parse::<f64>() {
        return (secs.is_finite() && secs >= 0.0).then_some(secs);
    }

    let mut total = 0.0_f64;
    let mut num_buf = String::new();
    let mut saw_unit = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num_buf.push(ch);
        } else {
            let val: f64 = num_buf.parse().ok()?;
            num_buf.clear();
            match ch.to_ascii_lowercase() {
                'h' => total += val * 3600.0,
                'm' => total += val * 60.0,
                's' => total += val,
                _ => return None,
            }
            saw_unit = true;
        }
    }
    if !num_buf.is_empty() {
        if !saw_unit {
            return None;
        }
        let val: f64 = num_buf.parse().ok()?;
        total += val;
    }
    (saw_unit && total.is_finite() && total >= 0.0).then_some(total)
}

/// Parse a URL string into a [`ParsedTarget`].
///
/// Supports:
/// - YouTube: `youtube.com/watch?v=`, `youtu.be/`, `/shorts/`, `/embed/`, `/v/`, `/e/`, `/live/`,
///   `www.`, `m.`, `music.`, `youtube-nocookie.com`, and `t=`/`start=` query or fragment timestamps.
/// - Direct media URLs: `http://` or `https://` URLs with a recognized audio extension or any
///   HTTP(S) non-YouTube URL (which will be content-type sniffed during download).
pub fn parse_url(input: &str) -> Result<ParsedTarget> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(GrabError::InvalidUrl("empty URL".to_string()));
    }

    // Allow bare 11-char IDs only if explicitly not a URL? No, require valid URLs (or scheme-less youtube hosts).
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if looks_like_youtube_host(trimmed) {
        format!("https://{trimmed}")
    } else {
        return Err(GrabError::InvalidUrl(format!(
            "missing http:// or https:// scheme: {trimmed}"
        )));
    };

    let parsed =
        Url::parse(&normalized).map_err(|e| GrabError::InvalidUrl(format!("{trimmed}: {e}")))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(GrabError::InvalidUrl(format!(
                "unsupported scheme '{other}'"
            )));
        }
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| GrabError::InvalidUrl(format!("missing host in {trimmed}")))?
        .to_ascii_lowercase();

    let start_sec = extract_start_timestamp(&parsed);

    if is_youtube_host(&host) {
        let video_id = extract_youtube_id(&parsed, &host).ok_or_else(|| {
            GrabError::InvalidUrl(format!("no valid YouTube video id in {trimmed}"))
        })?;
        return Ok(ParsedTarget::YouTube(YouTubeRef {
            video_id,
            start_sec,
        }));
    }

    let hint = sniff_extension_from_url(&parsed);
    Ok(ParsedTarget::DirectMedia {
        url: parsed.to_string(),
        hint,
        start_sec,
    })
}

/// Extract only the YouTube video ID from a URL (mirrors `YoutubeIE._match_id`).
pub fn extract_youtube_video_id(input: &str) -> Result<String> {
    match parse_url(input)? {
        ParsedTarget::YouTube(r) => Ok(r.video_id),
        ParsedTarget::DirectMedia { .. } => {
            Err(GrabError::InvalidUrl(format!("not a YouTube URL: {input}")))
        }
    }
}

fn looks_like_youtube_host(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("youtube.com/")
        || lower.starts_with("www.youtube.com/")
        || lower.starts_with("m.youtube.com/")
        || lower.starts_with("music.youtube.com/")
        || lower.starts_with("youtu.be/")
        || lower.starts_with("youtube-nocookie.com/")
        || lower.starts_with("www.youtube-nocookie.com/")
}

fn is_youtube_host(host: &str) -> bool {
    matches!(
        host,
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "www.youtu.be"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    )
}

fn extract_youtube_id(url: &Url, host: &str) -> Option<String> {
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    if host == "youtu.be" || host == "www.youtu.be" {
        let candidate = segments.first().copied()?;
        return is_valid_youtube_id(candidate).then(|| candidate.to_string());
    }

    // /watch?v=ID
    if segments.first().copied() == Some("watch") || segments.is_empty() {
        for (k, v) in url.query_pairs() {
            if k == "v" && is_valid_youtube_id(&v) {
                return Some(v.into_owned());
            }
        }
    }

    // /shorts/ID, /embed/ID, /v/ID, /e/ID, /live/ID
    if segments.len() >= 2
        && matches!(segments[0], "shorts" | "embed" | "v" | "e" | "live")
        && is_valid_youtube_id(segments[1])
    {
        return Some(segments[1].to_string());
    }

    // /attribution_link?u=/watch%3Fv%3DID...
    if segments.first().copied() == Some("attribution_link") {
        for (k, v) in url.query_pairs() {
            if k == "u" {
                let inner = format!("https://www.youtube.com{v}");
                if let Ok(inner_url) = Url::parse(&inner) {
                    if let Some(id) = extract_youtube_id(&inner_url, "www.youtube.com") {
                        return Some(id);
                    }
                }
            }
        }
    }

    None
}

fn extract_start_timestamp(url: &Url) -> Option<f64> {
    for (k, v) in url.query_pairs() {
        if k == "t" || k == "start" {
            if let Some(secs) = parse_timestamp(&v) {
                return Some(secs);
            }
        }
    }
    if let Some(frag) = url.fragment() {
        for part in frag.split('&') {
            if let Some(val) = part
                .strip_prefix("t=")
                .or_else(|| part.strip_prefix("start="))
            {
                if let Some(secs) = parse_timestamp(val) {
                    return Some(secs);
                }
            }
        }
    }
    None
}

fn sniff_extension_from_url(url: &Url) -> MediaKind {
    let path = url.path();
    let filename = path.rsplit('/').next().unwrap_or("");
    if let Some((_, ext)) = filename.rsplit_once('.') {
        MediaKind::from_extension(ext)
    } else {
        MediaKind::Unknown
    }
}
