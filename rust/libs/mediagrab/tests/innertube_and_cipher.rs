use std::sync::atomic::{AtomicUsize, Ordering};

use mediagrab::cipher::{
    extract_n_function, extract_sig_function, resolve_stream_url, PlayerCache,
};
use mediagrab::download::{HttpClient, HttpResponse};
use mediagrab::error::{GrabError, Result};
use mediagrab::format::select_best_audio;
use mediagrab::innertube::{fetch_player_response, parse_player_response, InnertubeClient};
use mediagrab::js_eval::{JsEvaluator, MiniJsEvaluator};

const PLAYER_JSON_OPUS_AND_AAC: &str = r#"{
  "playabilityStatus": { "status": "OK" },
  "videoDetails": {
    "videoId": "BaW_jenozKc",
    "title": "Public Domain Speech Clip",
    "author": "Archive Channel",
    "lengthSeconds": "62",
    "isLiveContent": false
  },
  "streamingData": {
    "expiresInSeconds": "21540",
    "adaptiveFormats": [
      {
        "itag": 137,
        "url": "https://rr1.googlevideo.com/videoplayback?itag=137",
        "mimeType": "video/mp4; codecs=\"avc1.640028\"",
        "bitrate": 2500000
      },
      {
        "itag": 140,
        "url": "https://rr1.googlevideo.com/videoplayback?itag=140&n=abc123",
        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
        "bitrate": 130000,
        "averageBitrate": 129400,
        "audioSampleRate": "44100",
        "audioChannels": 2,
        "contentLength": "1004000",
        "approxDurationMs": "62000",
        "initRange": { "start": "0", "end": "631" },
        "indexRange": { "start": "632", "end": "900" }
      },
      {
        "itag": 250,
        "url": "https://rr1.googlevideo.com/videoplayback?itag=250",
        "mimeType": "audio/webm; codecs=\"opus\"",
        "bitrate": 72000,
        "averageBitrate": 68000,
        "audioSampleRate": "48000",
        "audioChannels": 2
      },
      {
        "itag": 251,
        "url": "https://rr1.googlevideo.com/videoplayback?itag=251&n=xyz789",
        "mimeType": "audio/webm; codecs=\"opus\"",
        "bitrate": 160000,
        "averageBitrate": 142000,
        "audioSampleRate": "48000",
        "audioChannels": 2,
        "contentLength": "1102000",
        "approxDurationMs": "62000",
        "initRange": { "start": "0", "end": "265" },
        "indexRange": { "start": "266", "end": "512" }
      }
    ]
  }
}"#;

const PLAYER_JSON_AAC_ONLY: &str = r#"{
  "playabilityStatus": { "status": "OK" },
  "videoDetails": {
    "videoId": "aacOnly1234",
    "title": "AAC Only Sample",
    "author": "Test",
    "lengthSeconds": "30"
  },
  "streamingData": {
    "adaptiveFormats": [
      {
        "itag": 139,
        "url": "https://rr1.googlevideo.com/videoplayback?itag=139",
        "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"",
        "bitrate": 48800,
        "audioSampleRate": "22050"
      },
      {
        "itag": 140,
        "signatureCipher": "s=abcdef1234&sp=sig&url=https%3A%2F%2Frr1.googlevideo.com%2Fvideoplayback%3Fitag%3D140%26n%3DorigN",
        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
        "bitrate": 131000,
        "averageBitrate": 129000,
        "audioSampleRate": "44100"
      }
    ]
  }
}"#;

#[test]
fn player_response_parsing_and_bestaudio_selection() {
    let parsed = parse_player_response("BaW_jenozKc", PLAYER_JSON_OPUS_AND_AAC);
    assert!(parsed.is_ok(), "parse failed: {parsed:?}");
    let Ok(resp) = parsed else { return };

    assert_eq!(resp.metadata.title, "Public Domain Speech Clip");
    assert_eq!(resp.metadata.author, "Archive Channel");
    assert_eq!(resp.metadata.duration_secs, 62);
    assert_eq!(resp.adaptive_formats.len(), 4);

    // Decodable first: m4a/aac (140) over opus/webm (251, 250), because the pure-Rust decoder
    // has no Opus support (this deliberately differs from yt-dlp's bestaudio).
    let best = select_best_audio(&resp.adaptive_formats);
    assert_eq!(best.map(|f| f.itag), Some(140));

    // When only m4a/aac exists, must choose highest bitrate m4a (itag 140 with signatureCipher).
    let parsed_aac = parse_player_response("aacOnly1234", PLAYER_JSON_AAC_ONLY);
    assert!(parsed_aac.is_ok());
    if let Ok(r) = parsed_aac {
        let best_aac = select_best_audio(&r.adaptive_formats);
        assert_eq!(best_aac.map(|f| f.itag), Some(140));
    }
}

#[test]
fn playability_errors_map_to_typed_variants() {
    let private_json =
        r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"This video is private."}}"#;
    assert!(matches!(
        parse_player_response("vid00000001", private_json),
        Err(GrabError::Private { .. })
    ));

    let age_json = r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm your age"}}"#;
    assert!(matches!(
        parse_player_response("vid00000002", age_json),
        Err(GrabError::AgeRestricted { .. })
    ));

    let geo_json = r#"{"playabilityStatus":{"status":"UNPLAYABLE","reason":"The uploader has not made this video available in your country"}}"#;
    assert!(matches!(
        parse_player_response("vid00000003", geo_json),
        Err(GrabError::GeoBlocked { .. })
    ));

    let live_json = r#"{"playabilityStatus":{"status":"OK"},"videoDetails":{"videoId":"vid00000004","title":"Live","author":"X","lengthSeconds":"0","isLive":true}}"#;
    assert!(matches!(
        parse_player_response("vid00000004", live_json),
        Err(GrabError::LiveStream { .. })
    ));

    let unavail_json = r#"{"playabilityStatus":{"status":"ERROR","reason":"Video unavailable"}}"#;
    assert!(matches!(
        parse_player_response("vid00000005", unavail_json),
        Err(GrabError::Unavailable { .. })
    ));
}

// 3 player base.js fixtures modeled on yt-dlp signature decipher + n-transform patterns.
const BASE_JS_V1: &str = r#"
var _yt_player={};
var Xk={
  ab:function(a){a.reverse()},
  cd:function(a,b){a.splice(0,b)},
  ef:function(a,b){var c=a[0];a[0]=a[b%a.length];a[b%a.length]=c}
};
var sigDec=function(a){a=a.split("");Xk.ef(a,2);Xk.ab(a);Xk.cd(a,1);return a.join("")};
c&&d.set("sig",encodeURIComponent(sigDec(c)));
var nTrans=function(a){var b=a.split("");b.reverse();return b.join("")};
&&(b=a.get("n"))&&(b=nTrans(b),a.set("n",b));
"#;

const BASE_JS_V2: &str = r#"
var Zq={
  r1:function(a){a.reverse()},
  s2:function(a,b){a.splice(0,b)}
};
function dSig2(a){a=a.split("");Zq.s2(a,2);Zq.r1(a);return a.join("")}
a.set("alr","yes");c&&(c=dSig2(decodeURIComponent(c)));
var nArr=[nFn2];
function nFn2(a){var b=a.split("");var t=b[0];b[0]=b[1];b[1]=t;return b.join("")}
if(b=a.get("n"))&&(b=nArr[0](b),a.set("n",b));
"#;

const BASE_JS_V3: &str = r#"
var H3={
  sw:function(a,b){var c=a[0];a[0]=a[b%a.length];a[b%a.length]=c},
  rv:function(a){a.reverse()}
};
var dec3=function(a){a=a.split("");H3.rv(a);H3.sw(a,3);H3.rv(a);return a.join("")};
s&&f.set("sp",encodeURIComponent(dec3(s)));
var nFn3=function(a){var b=a.split("");b.splice(0,1);return b.join("")};
&&(b=a.get("n"))&&(b=nFn3(b),a.set("n",b));
"#;

#[test]
fn extract_and_evaluate_sig_and_n_across_three_player_versions() {
    let eval = MiniJsEvaluator;

    // V1: input "ABCDEF" -> swap(0,2)="CBADEF" -> reverse="FEDABC" -> splice(0,1)="EDABC"
    let sig1 = extract_sig_function(BASE_JS_V1);
    assert!(sig1.is_ok(), "v1 sig extract failed: {sig1:?}");
    if let Ok(f) = sig1 {
        assert_eq!(f.name, "sigDec");
        let out = eval.eval_sig(&f.script, &f.name, "ABCDEF");
        assert_eq!(out.ok().as_deref(), Some("EDABC"));
    }
    let n1 = extract_n_function(BASE_JS_V1);
    assert!(n1.is_ok(), "v1 n extract failed: {n1:?}");
    if let Ok(f) = n1 {
        assert_eq!(f.name, "nTrans");
        let out = eval.eval_n(&f.script, &f.name, "12345");
        assert_eq!(out.ok().as_deref(), Some("54321"));
    }

    // V2: input "012345" -> splice(0,2)="2345" -> reverse="5432"
    let sig2 = extract_sig_function(BASE_JS_V2);
    assert!(sig2.is_ok(), "v2 sig extract failed: {sig2:?}");
    if let Ok(f) = sig2 {
        assert_eq!(f.name, "dSig2");
        let out = eval.eval_sig(&f.script, &f.name, "012345");
        assert_eq!(out.ok().as_deref(), Some("5432"));
    }
    // V2 n-func resolved through array alias `nArr[0]` -> `nFn2`: swaps first two chars
    let n2 = extract_n_function(BASE_JS_V2);
    assert!(n2.is_ok(), "v2 n extract failed: {n2:?}");
    if let Ok(f) = n2 {
        assert_eq!(f.name, "nFn2");
        let out = eval.eval_n(&f.script, &f.name, "abXYZ");
        assert_eq!(out.ok().as_deref(), Some("baXYZ"));
    }

    // V3: input "ABCDE" -> reverse="EDCBA" -> swap(0,3)="BDC EA" ("BDCEA") -> reverse="AECDB"
    let sig3 = extract_sig_function(BASE_JS_V3);
    assert!(sig3.is_ok(), "v3 sig extract failed: {sig3:?}");
    if let Ok(f) = sig3 {
        assert_eq!(f.name, "dec3");
        let out = eval.eval_sig(&f.script, &f.name, "ABCDE");
        assert_eq!(out.ok().as_deref(), Some("AECDB"));
    }
    let n3 = extract_n_function(BASE_JS_V3);
    assert!(n3.is_ok(), "v3 n extract failed: {n3:?}");
    if let Ok(f) = n3 {
        assert_eq!(f.name, "nFn3");
        let out = eval.eval_n(&f.script, &f.name, "Xhello");
        assert_eq!(out.ok().as_deref(), Some("hello"));
    }
}

#[test]
fn resolve_stream_url_caches_player_js_per_version() {
    let parsed = parse_player_response("aacOnly1234", PLAYER_JSON_AAC_ONLY);
    assert!(parsed.is_ok());
    let Ok(resp) = parsed else { return };
    let fmt = select_best_audio(&resp.adaptive_formats);
    assert!(fmt.is_some(), "expected itag 140");
    let Some(fmt) = fmt else { return };

    let cache = PlayerCache::new();
    let eval = MiniJsEvaluator;
    let fetches = AtomicUsize::new(0);

    let url1 = resolve_stream_url(
        fmt,
        "player-v1",
        || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Ok(BASE_JS_V1.to_string())
        },
        &cache,
        &eval,
    );
    assert!(url1.is_ok(), "resolve 1 failed: {url1:?}");
    if let Ok(u) = &url1 {
        // s="abcdef1234" -> swap(0,2)="cbadef1234" -> reverse="4321fedabc" -> splice(0,1)="321fedabc"
        // Wait: "cbadef1234" reversed is "4321fedabc" -> drop first -> "321fedabc"
        assert!(u.contains("sig=321fedabc"), "unexpected sig in {u}");
        // n="origN" -> reversed -> "Ngiro"
        assert!(u.contains("n=Ngiro"), "unexpected n in {u}");
    }

    // Second call with the same player version must hit cache (0 additional fetches).
    let url2 = resolve_stream_url(
        fmt,
        "player-v1",
        || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Ok(BASE_JS_V1.to_string())
        },
        &cache,
        &eval,
    );
    assert_eq!(url1.ok(), url2.ok());
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
    assert_eq!(cache.len(), 1);
}

struct FallbackMockHttp {
    calls: AtomicUsize,
}

impl HttpClient for FallbackMockHttp {
    fn get(&self, _url: &str, _headers: &[(String, String)]) -> Result<HttpResponse> {
        Err(GrabError::Network("unexpected GET".to_string()))
    }

    fn post_json(&self, _url: &str, _headers: &[(String, String)], _body: &str) -> Result<String> {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        if idx == 0 {
            // First client returns LOGIN_REQUIRED -> should fall back to next client
            Ok(r#"{"playabilityStatus":{"status":"LOGIN_REQUIRED","reason":"Sign in to confirm you're not a bot"}}"#.to_string())
        } else {
            Ok(PLAYER_JSON_OPUS_AND_AAC.to_string())
        }
    }
}

#[test]
fn innertube_client_fallback_succeeds_on_second_client() {
    let http = FallbackMockHttp {
        calls: AtomicUsize::new(0),
    };
    let resp = fetch_player_response(
        &http,
        "BaW_jenozKc",
        &[InnertubeClient::AndroidVr, InnertubeClient::Ios],
    );
    assert!(resp.is_ok(), "fallback failed: {resp:?}");
    assert_eq!(http.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn visitor_data_is_extracted_and_sent_with_the_player_request() {
    let html = r#"<script>ytcfg.set({"INNERTUBE_API_KEY":"k","VISITOR_DATA":"CgtABC_123%3D%3D","X":1});</script>"#;
    assert_eq!(
        mediagrab::extract_visitor_data(html).as_deref(),
        Some("CgtABC_123%3D%3D")
    );
    assert_eq!(mediagrab::extract_visitor_data("<html></html>"), None);

    let req = mediagrab::innertube::build_player_request_with(
        "dQw4w9WgXcQ",
        InnertubeClient::VisionOs,
        Some("CgtABC_123%3D%3D"),
    );
    assert_eq!(
        req.body["context"]["client"]["visitorData"],
        "CgtABC_123%3D%3D"
    );
    assert_eq!(req.body["context"]["client"]["clientName"], "VISIONOS");
    assert!(req
        .headers
        .iter()
        .any(|(k, v)| k == "X-Goog-Visitor-Id" && v == "CgtABC_123%3D%3D"));
}
