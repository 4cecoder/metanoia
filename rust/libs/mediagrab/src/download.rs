//! Chunked HTTP Range downloader with resume and retry policy.

use std::thread;
use std::time::Duration;

use crate::error::{GrabError, Result};
use crate::format::AudioFormat;

/// Default YouTube-friendly chunk size (10 MiB, mirrors yt-dlp anti-throttle chunking).
pub const DEFAULT_CHUNK_SIZE: usize = 10 * 1024 * 1024;

/// Configuration for chunked downloads.
#[derive(Debug, Clone)]
pub struct DownloadConfig {
    /// Bytes per HTTP Range request.
    pub chunk_size: usize,
    /// Maximum retries per chunk on transient network errors.
    pub max_retries: usize,
    /// Initial retry backoff in milliseconds (doubles on each retry).
    pub initial_backoff_ms: u64,
    /// Request timeout in seconds.
    pub timeout_secs: u64,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            chunk_size: DEFAULT_CHUNK_SIZE,
            max_retries: 3,
            initial_backoff_ms: 250,
            timeout_secs: 30,
        }
    }
}

/// Response from an HTTP GET request.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    pub content_range_total: Option<u64>,
    pub body: Vec<u8>,
}

/// Minimal HTTP client abstraction so all extraction and download logic can be tested offline.
pub trait HttpClient: Send + Sync {
    /// Perform an HTTP GET request with optional extra headers (e.g. `Range`).
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse>;

    /// Perform an HTTP POST with a JSON body and return the UTF-8 response body.
    fn post_json(&self, url: &str, headers: &[(String, String)], body: &str) -> Result<String>;
}

/// Result of a completed download.
#[derive(Debug, Clone)]
pub struct DownloadedMedia {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
    /// True if only a byte sub-range of the remote resource was downloaded.
    pub is_partial: bool,
}

/// Estimate an inclusive byte range `(start_byte, end_byte)` for a requested clip window
/// `[start_sec, end_sec]` when total `content_length` and `approx_duration_ms` are known.
///
/// Adds a small safety margin (1.5 seconds on each side) to account for VBR bitrate drift.
pub fn estimate_byte_range(
    format: &AudioFormat,
    start_sec: f64,
    end_sec: f64,
) -> Option<(u64, u64)> {
    let total_bytes = format.content_length?;
    let dur_ms = format.approx_duration_ms?;
    if total_bytes == 0 || dur_ms == 0 || end_sec <= start_sec {
        return None;
    }
    let total_secs = dur_ms as f64 / 1000.0;
    if total_secs <= 0.0 {
        return None;
    }

    let padded_start = (start_sec - 1.5).max(0.0);
    let padded_end = (end_sec + 1.5).min(total_secs);

    // Include container header/init segment if present so decoders have codec metadata.
    let init_end = format
        .index_range
        .map(|r| r.end)
        .or_else(|| format.init_range.map(|r| r.end))
        .unwrap_or(0);

    let start_byte = if padded_start <= 0.0 {
        0
    } else {
        ((padded_start / total_secs) * total_bytes as f64) as u64
    };
    let end_byte = (((padded_end / total_secs) * total_bytes as f64).ceil() as u64)
        .min(total_bytes.saturating_sub(1));

    // If start_byte is close to the beginning or overlaps init/index, start at 0.
    let effective_start = if start_byte <= init_end.saturating_add(4096) {
        0
    } else {
        start_byte
    };

    if effective_start > end_byte {
        return None;
    }
    Some((effective_start, end_byte))
}

/// Download a media URL in chunked HTTP Range requests with retry and resume.
///
/// - If `byte_range` is `Some((start, end))`, downloads the inclusive byte range `[start, end]`.
/// - If `byte_range` is `None`, downloads the full resource in `cfg.chunk_size` chunks
///   (if the server returns `200 OK` with the full body on the first chunk, stops immediately).
pub fn download_chunked<H: HttpClient>(
    http: &H,
    url: &str,
    byte_range: Option<(u64, u64)>,
    extra_headers: &[(String, String)],
    cfg: &DownloadConfig,
) -> Result<DownloadedMedia> {
    let chunk_size = cfg.chunk_size.max(1024) as u64;
    let mut out = Vec::new();
    let mut content_type: Option<String> = None;

    let mut cursor = byte_range.map_or(0, |(s, _)| s);
    let mut target_end = byte_range.map(|(_, e)| e);
    let is_partial = byte_range.is_some();

    loop {
        let req_end = match target_end {
            Some(end) => (cursor + chunk_size - 1).min(end),
            None => cursor + chunk_size - 1,
        };

        let range_header = format!("bytes={cursor}-{req_end}");
        let mut headers = vec![("Range".to_string(), range_header)];
        headers.extend_from_slice(extra_headers);

        let resp = fetch_with_retry(http, url, &headers, cfg)?;

        if content_type.is_none() {
            content_type = resp.content_type.clone();
        }

        if resp.status == 416 {
            // Range Not Satisfiable: we reached EOF.
            break;
        }
        if resp.status == 403 {
            return Err(GrabError::Forbidden {
                host: url_host(url).to_string(),
            });
        }
        if resp.status != 200 && resp.status != 206 {
            return Err(GrabError::Network(format!(
                "HTTP {} downloading from {}",
                resp.status,
                url_host(url)
            )));
        }

        let received = resp.body.len() as u64;
        if received == 0 {
            break;
        }
        out.extend_from_slice(&resp.body);
        cursor += received;

        // If the server ignored Range and returned 200 OK with the full payload, we are done.
        if resp.status == 200 {
            break;
        }

        // Update total size from Content-Range if we didn't have an explicit end.
        if target_end.is_none() {
            if let Some(total) = resp.content_range_total {
                if total == 0 {
                    break;
                }
                target_end = Some(total.saturating_sub(1));
            }
        }

        if let Some(end) = target_end {
            if cursor > end {
                break;
            }
        } else if received < (req_end - (cursor - received) + 1) {
            // Server returned fewer bytes than requested without Content-Range total -> EOF.
            break;
        }
    }

    Ok(DownloadedMedia {
        bytes: out,
        content_type,
        is_partial,
    })
}

fn fetch_with_retry<H: HttpClient>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
    cfg: &DownloadConfig,
) -> Result<HttpResponse> {
    let mut attempt = 0;
    loop {
        match http.get(url, headers) {
            Ok(resp) if resp.status < 500 && resp.status != 429 => return Ok(resp),
            Ok(resp) => {
                if attempt >= cfg.max_retries {
                    return Err(GrabError::Network(format!(
                        "HTTP {} after {} retries for {url}",
                        resp.status, attempt
                    )));
                }
            }
            Err(e) => {
                if attempt >= cfg.max_retries {
                    return Err(e);
                }
            }
        }
        let backoff = cfg
            .initial_backoff_ms
            .saturating_mul(1_u64 << attempt.min(6));
        if backoff > 0 {
            thread::sleep(Duration::from_millis(backoff));
        }
        attempt += 1;
    }
}

/// Host part of `url` (for short error messages; signed media URLs are kilobytes long).
pub fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Parse the total length from an HTTP `Content-Range` header (e.g. `bytes 0-1023/4096` -> `Some(4096)`).
pub fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total) = header.rsplit_once('/')?;
    let trimmed = total.trim();
    if trimmed == "*" {
        None
    } else {
        trimmed.parse::<u64>().ok()
    }
}

/// Blocking `reqwest`-backed [`HttpClient`].
#[cfg(feature = "net")]
#[derive(Debug, Clone)]
pub struct ReqwestHttpClient {
    client: reqwest::blocking::Client,
}

#[cfg(feature = "net")]
impl ReqwestHttpClient {
    pub fn new(timeout_secs: u64) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| GrabError::Network(format!("build HTTP client: {e}")))?;
        Ok(Self { client })
    }
}

#[cfg(feature = "net")]
impl Default for ReqwestHttpClient {
    fn default() -> Self {
        Self::new(30).unwrap_or_else(|_| Self {
            client: reqwest::blocking::Client::new(),
        })
    }
}

#[cfg(feature = "net")]
impl HttpClient for ReqwestHttpClient {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse> {
        let mut req = self.client.get(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req
            .send()
            .map_err(|e| GrabError::Network(format!("GET {url}: {e}")))?;
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let content_range_total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total);
        let body = resp
            .bytes()
            .map_err(|e| GrabError::Network(format!("read body {url}: {e}")))?
            .to_vec();
        Ok(HttpResponse {
            status,
            content_type,
            content_length,
            content_range_total,
            body,
        })
    }

    fn post_json(&self, url: &str, headers: &[(String, String)], body: &str) -> Result<String> {
        let mut req = self.client.post(url).body(body.to_string());
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req
            .send()
            .map_err(|e| GrabError::Network(format!("POST {url}: {e}")))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .map_err(|e| GrabError::Network(format!("read POST body {url}: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GrabError::Network(format!(
                "POST {url} returned HTTP {status}"
            )));
        }
        Ok(text)
    }
}
