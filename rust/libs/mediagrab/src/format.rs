//! Audio format metadata and yt-dlp-style `bestaudio` selection.

use serde::{Deserialize, Serialize};

use crate::url::MediaKind;

/// Byte range inside a fragmented container (init segment or index/sidx/cues).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// An audio stream candidate extracted from YouTube's `streamingData`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFormat {
    pub itag: u32,
    /// Direct stream URL if present (otherwise resolved from `signature_cipher`).
    pub url: Option<String>,
    /// Raw `signatureCipher` / `cipher` query string if signature deciphering is needed.
    pub signature_cipher: Option<String>,
    /// Full MIME type string, e.g. `audio/webm; codecs="opus"`.
    pub mime_type: String,
    /// Normalized audio codec name, e.g. `"opus"`, `"mp4a.40.2"`, `"vorbis"`.
    pub codec: String,
    /// Container inferred from MIME type.
    pub container: MediaKind,
    /// Peak bitrate in bits/sec.
    pub bitrate: u64,
    /// Average bitrate in bits/sec (preferred over peak when present).
    pub average_bitrate: Option<u64>,
    /// Sample rate in Hz (e.g. 48000, 44100).
    pub audio_sample_rate: Option<u32>,
    /// Channel count (e.g. 2).
    pub audio_channels: Option<u8>,
    /// Total stream byte length if advertised.
    pub content_length: Option<u64>,
    /// Approximate duration in milliseconds if advertised.
    pub approx_duration_ms: Option<u64>,
    /// Container init segment byte range (`initRange`).
    pub init_range: Option<ByteRange>,
    /// Container index/sidx/cues byte range (`indexRange`).
    pub index_range: Option<ByteRange>,
}

impl AudioFormat {
    /// Effective bitrate used for ranking (average bitrate when available, else peak bitrate).
    pub fn effective_bitrate(&self) -> u64 {
        self.average_bitrate.unwrap_or(self.bitrate)
    }

    /// True if this format is an audio-only stream.
    pub fn is_audio_only(&self) -> bool {
        self.mime_type.to_ascii_lowercase().starts_with("audio/")
    }

    /// True if this format has either a direct URL or a signature cipher to decipher.
    pub fn is_playable(&self) -> bool {
        self.url.as_deref().is_some_and(|u| !u.is_empty())
            || self
                .signature_cipher
                .as_deref()
                .is_some_and(|c| !c.is_empty())
    }

    /// Codec preference rank per `docs/MEDIAGRAB.md`:
    /// prefer `opus`/`webm`, then `m4a`/`aac`, then any other audio format.
    pub fn codec_preference_rank(&self) -> u8 {
        let codec_lower = self.codec.to_ascii_lowercase();
        let mime_lower = self.mime_type.to_ascii_lowercase();
        // Decodable first: symphonia (pure Rust) decodes AAC in MP4 but has no Opus decoder, so
        // m4a/aac outranks opus/webm, unlike yt-dlp's bestaudio (founder's grab failed decoding
        // WebM/Opus, 2026-11-30).
        if codec_lower.contains("mp4a")
            || codec_lower.contains("aac")
            || mime_lower.contains("audio/mp4")
        {
            3
        } else if codec_lower.contains("opus") || mime_lower.contains("audio/webm") {
            2
        } else if self.is_audio_only() {
            1
        } else {
            0
        }
    }
}

/// Select the best audio-only format we can decode: prefer `m4a`/`aac`, then `opus`/`webm`,
/// then other audio codecs, ordered by bitrate
/// (then sample rate, then itag as deterministic tiebreaker).
pub fn select_best_audio(formats: &[AudioFormat]) -> Option<&AudioFormat> {
    formats
        .iter()
        .filter(|f| f.is_audio_only() && f.is_playable())
        .max_by_key(|f| {
            (
                f.codec_preference_rank(),
                f.effective_bitrate(),
                f.audio_sample_rate.unwrap_or(0),
                f.itag,
            )
        })
}

/// Parse codec and container from a YouTube MIME type string like
/// `audio/webm; codecs="opus"` or `audio/mp4; codecs="mp4a.40.2"`.
pub fn parse_mime_type(mime_type: &str) -> (MediaKind, String) {
    let base = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let mut codec = String::new();
    for part in mime_type.split(';').skip(1) {
        let trimmed = part.trim();
        if let Some(rest) = trimmed.strip_prefix("codecs=") {
            codec = rest.trim_matches('"').trim_matches('\'').to_string();
            break;
        }
    }

    let container = match base.as_str() {
        "audio/webm" => MediaKind::Webm,
        "audio/mp4" => MediaKind::M4a,
        "audio/ogg" => MediaKind::Ogg,
        "audio/mpeg" => MediaKind::Mp3,
        "audio/flac" => MediaKind::Flac,
        "audio/wav" | "audio/x-wav" => MediaKind::Wav,
        _ => MediaKind::from_content_type(&base),
    };

    (container, codec)
}
