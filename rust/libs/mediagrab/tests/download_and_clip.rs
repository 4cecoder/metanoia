use std::io::{Cursor, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use mediagrab::audio::{decode_and_clip, ClipRange, TARGET_SAMPLE_RATE};
use mediagrab::download::{
    download_chunked, estimate_byte_range, DownloadConfig, HttpClient, HttpResponse,
};
use mediagrab::error::{GrabError, Result};
use mediagrab::format::{AudioFormat, ByteRange};
use mediagrab::url::MediaKind;
use mediagrab::{GrabRequest, MediaGrabber};

fn make_sine_wav(sample_rate: u32, channels: u16, duration_secs: f64, freq_hz: f64) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let writer = hound::WavWriter::new(&mut cursor, spec);
        assert!(writer.is_ok(), "failed to create test WavWriter");
        if let Ok(mut writer) = writer {
            let total_frames = (sample_rate as f64 * duration_secs).round() as usize;
            for i in 0..total_frames {
                let t = i as f64 / sample_rate as f64;
                let sample = (2.0 * std::f64::consts::PI * freq_hz * t).sin() * 0.5;
                let s16 = (sample * i16::MAX as f64).round() as i16;
                for _ in 0..channels {
                    assert!(writer.write_sample(s16).is_ok());
                }
            }
            assert!(writer.finalize().is_ok());
        }
    }
    cursor.into_inner()
}

#[test]
fn decode_trim_and_resample_48khz_stereo_to_24khz_mono() {
    let wav = make_sine_wav(48_000, 2, 4.0, 440.0);
    let clip = decode_and_clip(
        &wav,
        Some(MediaKind::Wav),
        ClipRange {
            start_sec: Some(1.0),
            end_sec: Some(2.5),
        },
    );
    assert!(clip.is_ok(), "decode_and_clip failed: {clip:?}");
    let Ok(clip) = clip else { return };

    assert_eq!(clip.sample_rate, TARGET_SAMPLE_RATE);
    // 1.5 seconds at 24 kHz = 36,000 samples (within 1 frame tolerance)
    let expected = 36_000_isize;
    let actual = clip.samples.len() as isize;
    assert!(
        (actual - expected).abs() <= 1,
        "expected ~{expected} samples, got {actual}"
    );
    assert!((clip.duration_secs() - 1.5).abs() < 0.001);

    // Round-trip WAV write + read
    let out_bytes = clip.to_wav_bytes();
    assert!(out_bytes.is_ok());
    if let Ok(bytes) = out_bytes {
        let reader = hound::WavReader::new(Cursor::new(bytes));
        assert!(reader.is_ok());
        if let Ok(r) = reader {
            assert_eq!(r.spec().channels, 1);
            assert_eq!(r.spec().sample_rate, TARGET_SAMPLE_RATE);
            assert_eq!(r.spec().bits_per_sample, 16);
        }
    }
}

struct ChunkedMockHttp {
    payload: Vec<u8>,
    fail_first_n: usize,
    attempts: AtomicUsize,
}

impl HttpClient for ChunkedMockHttp {
    fn get(&self, _url: &str, headers: &[(String, String)]) -> Result<HttpResponse> {
        let n = self.attempts.fetch_add(1, Ordering::SeqCst);
        if n < self.fail_first_n {
            return Ok(HttpResponse {
                status: 503,
                content_type: None,
                content_length: None,
                content_range_total: None,
                body: Vec::new(),
            });
        }

        let range = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("range"))
            .map(|(_, v)| v.as_str());

        if let Some(r) = range.and_then(|v| v.strip_prefix("bytes=")) {
            if let Some((s, e)) = r.split_once('-') {
                let start: usize = s.parse().unwrap_or(0);
                let end: usize = e.parse().unwrap_or(self.payload.len().saturating_sub(1));
                if start >= self.payload.len() {
                    return Ok(HttpResponse {
                        status: 416,
                        content_type: None,
                        content_length: Some(0),
                        content_range_total: Some(self.payload.len() as u64),
                        body: Vec::new(),
                    });
                }
                let clamped_end = end.min(self.payload.len() - 1);
                let slice = self.payload[start..=clamped_end].to_vec();
                return Ok(HttpResponse {
                    status: 206,
                    content_type: Some("audio/wav".to_string()),
                    content_length: Some(slice.len() as u64),
                    content_range_total: Some(self.payload.len() as u64),
                    body: slice,
                });
            }
        }

        Ok(HttpResponse {
            status: 200,
            content_type: Some("audio/wav".to_string()),
            content_length: Some(self.payload.len() as u64),
            content_range_total: None,
            body: self.payload.clone(),
        })
    }

    fn post_json(&self, _url: &str, _headers: &[(String, String)], _body: &str) -> Result<String> {
        Err(GrabError::Network("not implemented".to_string()))
    }
}

#[test]
fn chunked_range_download_retries_and_reassembles() {
    let payload: Vec<u8> = (0..5000).map(|i| (i % 251) as u8).collect();
    let http = ChunkedMockHttp {
        payload: payload.clone(),
        fail_first_n: 2,
        attempts: AtomicUsize::new(0),
    };
    let cfg = DownloadConfig {
        chunk_size: 1024,
        max_retries: 3,
        initial_backoff_ms: 0,
        timeout_secs: 5,
    };
    let dl = download_chunked(&http, "https://example.com/audio.wav", None, &[], &cfg);
    assert!(dl.is_ok(), "chunked download failed: {dl:?}");
    if let Ok(m) = dl {
        assert_eq!(m.bytes, payload);
        assert_eq!(m.content_type.as_deref(), Some("audio/wav"));
    }
    // 2 failed attempts + 5 chunk fetches (5000 / 1024 = 5) = 7 attempts
    assert_eq!(http.attempts.load(Ordering::SeqCst), 7);
}

#[test]
fn byte_range_estimation_respects_init_and_bounds() {
    let fmt = AudioFormat {
        itag: 251,
        url: Some("https://example.com/stream".to_string()),
        signature_cipher: None,
        mime_type: "audio/webm; codecs=\"opus\"".to_string(),
        codec: "opus".to_string(),
        container: MediaKind::Webm,
        bitrate: 160_000,
        average_bitrate: Some(128_000),
        audio_sample_rate: Some(48_000),
        audio_channels: Some(2),
        content_length: Some(1_000_000),
        approx_duration_ms: Some(100_000),
        init_range: Some(ByteRange { start: 0, end: 256 }),
        index_range: Some(ByteRange {
            start: 257,
            end: 512,
        }),
    };

    let range = estimate_byte_range(&fmt, 20.0, 30.0);
    assert!(range.is_some());
    if let Some((start, end)) = range {
        // padded [18.5s, 31.5s] of 100s -> [185_000, 315_000]
        assert_eq!(start, 185_000);
        assert_eq!(end, 315_000);
    }
}

#[test]
fn end_to_end_grab_direct_url_via_local_http_server() {
    let wav = make_sine_wav(44_100, 1, 2.0, 220.0);
    let listener = TcpListener::bind("127.0.0.1:0");
    assert!(listener.is_ok(), "bind local test server: {listener:?}");
    let Ok(listener) = listener else { return };
    let addr = listener.local_addr();
    assert!(addr.is_ok(), "local_addr failed: {addr:?}");
    let Ok(addr) = addr else { return };
    let wav_clone = wav.clone();

    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0_u8; 1024];
            let _ = stream.read(&mut req_buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                wav_clone.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&wav_clone);
            let _ = stream.flush();
        }
    });

    #[cfg(feature = "net")]
    {
        let client = mediagrab::download::ReqwestHttpClient::default();
        let grabber = MediaGrabber::new(client);
        let url = format!("http://{addr}/clip");
        let req = GrabRequest {
            url,
            start_sec: Some(0.25),
            end_sec: Some(1.25),
            max_duration_sec: None,
        };
        let res = grabber.grab(&req);
        assert!(res.is_ok(), "local HTTP grab failed: {res:?}");
        if let Ok(r) = res {
            assert_eq!(r.clip.sample_rate, TARGET_SAMPLE_RATE);
            assert!((r.clip.duration_secs() - 1.0).abs() < 0.002);
        }
    }

    let _ = handle.join();
}

struct FullYouTubeMockHttp {
    wav_bytes: Vec<u8>,
}

impl HttpClient for FullYouTubeMockHttp {
    fn get(&self, url: &str, _headers: &[(String, String)]) -> Result<HttpResponse> {
        if url.contains("watch?v=") {
            return Ok(HttpResponse {
                status: 200,
                content_type: Some("text/html".to_string()),
                content_length: None,
                content_range_total: None,
                body: br#"{"jsUrl":"/s/player/v99/base.js"}"#.to_vec(),
            });
        }
        if url.contains("base.js") {
            return Ok(HttpResponse {
                status: 200,
                content_type: Some("application/javascript".to_string()),
                content_length: None,
                content_range_total: None,
                body: br#"
var H={rv:function(a){a.reverse()}};
var dec=function(a){a=a.split("");H.rv(a);return a.join("")};
c&&d.set("sig",encodeURIComponent(dec(c)));
var nf=function(a){var b=a.split("");b.reverse();return b.join("")};
&&(b=a.get("n"))&&(b=nf(b),a.set("n",b));
"#
                .to_vec(),
            });
        }
        // Stream download: verify sig & n were deciphered!
        assert!(
            url.contains("sig=321cba"),
            "missing deciphered sig in {url}"
        );
        assert!(url.contains("n=zyx"), "missing transformed n in {url}");
        Ok(HttpResponse {
            status: 200,
            content_type: Some("audio/wav".to_string()),
            content_length: Some(self.wav_bytes.len() as u64),
            content_range_total: None,
            body: self.wav_bytes.clone(),
        })
    }

    fn post_json(&self, _url: &str, _headers: &[(String, String)], _body: &str) -> Result<String> {
        Ok(r#"{
          "playabilityStatus": { "status": "OK" },
          "videoDetails": {
            "videoId": "dQw4w9WgXcQ",
            "title": "Sample Sermon",
            "author": "Parish Archive",
            "lengthSeconds": "3"
          },
          "streamingData": {
            "adaptiveFormats": [
              {
                "itag": 251,
                "signatureCipher": "s=abc123&sp=sig&url=https%3A%2F%2Frr1.googlevideo.com%2Fvideoplayback%3Fitag%3D251%26n%3Dxyz",
                "mimeType": "audio/wav",
                "bitrate": 160000,
                "audioSampleRate": "24000"
              }
            ]
          }
        }"#
        .to_string())
    }
}

#[test]
fn end_to_end_youtube_grab_offline_mock() {
    let wav = make_sine_wav(24_000, 1, 3.0, 330.0);
    let grabber = MediaGrabber::new(FullYouTubeMockHttp { wav_bytes: wav });
    let req = GrabRequest {
        url: "https://youtu.be/dQw4w9WgXcQ?t=1".to_string(),
        start_sec: None, // should inherit t=1 from URL
        end_sec: None,
        max_duration_sec: Some(1.5),
    };
    let res = grabber.grab(&req);
    assert!(res.is_ok(), "youtube mock grab failed: {res:?}");
    if let Ok(r) = res {
        assert_eq!(r.video_id.as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(r.title.as_deref(), Some("Sample Sermon"));
        assert_eq!(r.author.as_deref(), Some("Parish Archive"));
        assert_eq!(r.format_itag, Some(251));
        assert_eq!(r.clip.sample_rate, TARGET_SAMPLE_RATE);
        assert!((r.clip.duration_secs() - 1.5).abs() < 0.001);
    }
}

/// YouTube where ANDROID_VR's stream URL is refused (403, as with token-gated URLs) and the
/// IOS stream is only served to the iOS client's User-Agent - the founder's real failure mode
/// ("Grab failed: network error: HTTP 403 downloading https://rr1---...googlevideo.com/...c=IOS").
struct PerClientMockHttp {
    wav_bytes: Vec<u8>,
    stream_user_agents: std::sync::Mutex<Vec<String>>,
}

impl HttpClient for PerClientMockHttp {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<HttpResponse> {
        let ok = |body: Vec<u8>, ct: &str| HttpResponse {
            status: 200,
            content_type: Some(ct.to_string()),
            content_length: None,
            content_range_total: None,
            body,
        };
        if url.contains("watch?v=") {
            return Ok(ok(Vec::new(), "text/html"));
        }
        let ua = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("User-Agent"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        if let Ok(mut seen) = self.stream_user_agents.lock() {
            seen.push(ua.clone());
        }
        let forbidden = HttpResponse {
            status: 403,
            content_type: None,
            content_length: None,
            content_range_total: None,
            body: Vec::new(),
        };
        if url.contains("c=VISIONOS") || url.contains("c=TVHTML5") || url.contains("c=ANDROID_VR") {
            return Ok(forbidden);
        }
        if url.contains("c=IOS") && !ua.contains("com.google.ios.youtube") {
            return Ok(forbidden);
        }
        let mut resp = ok(self.wav_bytes.clone(), "audio/wav");
        resp.content_length = Some(self.wav_bytes.len() as u64);
        Ok(resp)
    }

    fn post_json(&self, _url: &str, _headers: &[(String, String)], body: &str) -> Result<String> {
        let client = ["VISIONOS", "TVHTML5", "ANDROID_VR", "IOS", "WEB"]
            .into_iter()
            .find(|c| body.contains(&format!("\"{c}\"")))
            .unwrap_or("WEB");
        Ok(format!(
            r#"{{
          "playabilityStatus": {{ "status": "OK" }},
          "videoDetails": {{ "videoId": "dQw4w9WgXcQ", "title": "T", "author": "A", "lengthSeconds": "3" }},
          "streamingData": {{ "adaptiveFormats": [ {{
            "itag": 251,
            "url": "https://rr1.googlevideo.com/videoplayback?itag=251&c={client}",
            "mimeType": "audio/wav", "bitrate": 160000, "audioSampleRate": "24000"
          }} ] }}
        }}"#
        ))
    }
}

#[test]
fn youtube_grab_uses_the_issuing_clients_identity_and_falls_back_on_403() {
    let wav = make_sine_wav(24_000, 1, 3.0, 330.0);
    let http = PerClientMockHttp {
        wav_bytes: wav,
        stream_user_agents: std::sync::Mutex::new(Vec::new()),
    };
    let grabber = MediaGrabber::new(http);
    let req = GrabRequest {
        url: "https://youtu.be/dQw4w9WgXcQ".to_string(),
        start_sec: None,
        end_sec: None,
        max_duration_sec: Some(1.5),
    };
    let res = grabber.grab(&req);
    assert!(
        res.is_ok(),
        "grab should fall back to a working client: {res:?}"
    );
}

#[test]
fn forbidden_media_download_is_a_typed_short_error() {
    let http = PerClientMockHttp {
        wav_bytes: Vec::new(),
        stream_user_agents: std::sync::Mutex::new(Vec::new()),
    };
    let err = download_chunked(
        &http,
        "https://rr1---sn-x.googlevideo.com/videoplayback?c=ANDROID_VR&sig=very-long",
        None,
        &[],
        &DownloadConfig::default(),
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, GrabError::Forbidden { .. }), "{msg}");
    assert!(msg.contains("rr1---sn-x.googlevideo.com"), "{msg}");
    assert!(!msg.contains("sig="), "no giant URL in the message: {msg}");
}
