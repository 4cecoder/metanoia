//! Typed errors for `mediagrab`.

use thiserror::Error;

/// Result alias using [`GrabError`].
pub type Result<T> = std::result::Result<T, GrabError>;

/// Errors returned by `mediagrab` operations.
#[derive(Debug, Error)]
pub enum GrabError {
    /// The input string is not a valid supported YouTube or direct media URL.
    #[error("invalid or unsupported URL: {0}")]
    InvalidUrl(String),

    /// The requested video does not exist or is unavailable.
    #[error("video {video_id} is unavailable: {reason}")]
    Unavailable { video_id: String, reason: String },

    /// The requested video is private.
    #[error("video {video_id} is private: {reason}")]
    Private { video_id: String, reason: String },

    /// The requested video requires sign-in / age verification (out of scope).
    #[error("video {video_id} is age-restricted: {reason}")]
    AgeRestricted { video_id: String, reason: String },

    /// The requested video is an active or upcoming live stream (out of scope).
    #[error("video {video_id} is a live stream")]
    LiveStream { video_id: String },

    /// The requested video is blocked in this region.
    #[error("video {video_id} is geo-blocked: {reason}")]
    GeoBlocked { video_id: String, reason: String },

    /// Player JS extraction or cipher/n-param evaluation failed (YouTube changed).
    #[error("player extraction failed: {0}")]
    PlayerChanged(String),

    /// No audio-only stream was available in the player response.
    #[error("no suitable audio format found for video {video_id}")]
    NoSuitableFormat { video_id: String },

    /// Direct media URL has an unsupported or unrecognizable audio format.
    #[error("unsupported media format: {0}")]
    UnsupportedMedia(String),

    /// Audio decoding or resampling failed.
    #[error("audio decode error: {0}")]
    Decode(String),

    /// Every client profile failed; one `CLIENT: reason` line per client, in order.
    #[error("no YouTube client could fetch this video ({0})")]
    AllClientsFailed(String),

    /// Network or HTTP transport error.
    #[error("network error: {0}")]
    Network(String),

    /// The media server refused the download (HTTP 403). For YouTube this usually means the
    /// stream URL was issued to a different client identity or needs a token; the grabber falls
    /// back to the next client. Carries only the host, not the (huge, signed) URL.
    #[error("the media server refused the download (HTTP 403 from {host})")]
    Forbidden { host: String },

    /// Invalid clip time range.
    #[error("invalid clip range: start={start_sec}s end={end_sec}s")]
    InvalidRange { start_sec: f64, end_sec: f64 },

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
