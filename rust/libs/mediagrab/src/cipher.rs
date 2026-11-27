//! Extraction and per-player caching of YouTube signature decipher and
//! `n`-parameter transform functions from `base.js`.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use regex::Regex;
use url::Url;

use crate::error::{GrabError, Result};
use crate::format::AudioFormat;
use crate::js_eval::JsEvaluator;

/// An extracted JS function name + self-contained script (function + helper object if any).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedFunction {
    pub name: String,
    pub script: String,
}

/// Cached extracted functions for a single YouTube player version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedPlayer {
    pub version: String,
    pub sig_func: Option<ExtractedFunction>,
    pub n_func: Option<ExtractedFunction>,
}

/// Thread-safe per-player-version cache of extracted JS functions.
#[derive(Debug, Default, Clone)]
pub struct PlayerCache {
    inner: Arc<RwLock<HashMap<String, CachedPlayer>>>,
}

impl PlayerCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, player_version: &str) -> Option<CachedPlayer> {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.get(player_version).cloned())
    }

    pub fn insert(&self, cached: CachedPlayer) {
        if let Ok(mut g) = self.inner.write() {
            g.insert(cached.version.clone(), cached);
        }
    }

    pub fn len(&self) -> usize {
        self.inner.read().map_or(0, |g| g.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Extract the signature-decipher function and its helper object from YouTube `base.js`
/// using yt-dlp's pattern set.
pub fn extract_sig_function(player_js: &str) -> Result<ExtractedFunction> {
    let call_patterns = [
        r#"\b[cs]\s*&&\s*[adf]\.set\([^,]+\s*,\s*encodeURIComponent\(([a-zA-Z0-9$]+)\("#,
        r#"\b[a-zA-Z0-9]+\s*&&\s*[a-zA-Z0-9]+\.set\([^,]+\s*,\s*encodeURIComponent\(([a-zA-Z0-9$]+)\("#,
        r#"(?m)\b([a-zA-Z0-9$]{2,})\s*=\s*function\(\s*a\s*\)\s*\{\s*a\s*=\s*a\.split\(\s*""\s*\)"#,
        r#"\.set\("alr","yes"\);c&&\(c=([a-zA-Z0-9$]+)\(decodeURIComponent\(c\)\)\)"#,
    ];

    let mut func_name = None;
    for pat in call_patterns {
        let re = Regex::new(pat)
            .map_err(|e| GrabError::PlayerChanged(format!("sig regex compile: {e}")))?;
        if let Some(caps) = re.captures(player_js) {
            if let Some(m) = caps.get(1) {
                func_name = Some(m.as_str().to_string());
                break;
            }
        }
    }

    let name = func_name.ok_or_else(|| {
        GrabError::PlayerChanged("could not locate signature decipher function name".to_string())
    })?;

    let func_def = extract_named_function_def(player_js, &name)?;

    // Check if the function body references a helper object like `XX.yy(a, 3);`
    let helper_re = Regex::new(r"([a-zA-Z0-9$]+)\.[a-zA-Z0-9$]+\([^)]*\)")
        .map_err(|e| GrabError::PlayerChanged(format!("helper regex compile: {e}")))?;
    let mut script = String::new();
    let mut seen_helpers = Vec::new();
    for caps in helper_re.captures_iter(&func_def) {
        if let Some(h) = caps.get(1) {
            let helper_name = h.as_str();
            if helper_name == "a" || seen_helpers.iter().any(|s| s == helper_name) {
                continue;
            }
            if let Some(obj_def) = extract_named_object_def(player_js, helper_name) {
                seen_helpers.push(helper_name.to_string());
                script.push_str(&obj_def);
                script.push('\n');
            }
        }
    }
    script.push_str(&func_def);

    Ok(ExtractedFunction { name, script })
}

/// Extract the `n`-parameter transform function from YouTube `base.js`
/// using yt-dlp's pattern set.
pub fn extract_n_function(player_js: &str) -> Result<ExtractedFunction> {
    let patterns = [
        r#"\.get\("n"\)\)&&\(b=([a-zA-Z0-9$]+)(?:\[\d+\])?\(b\)"#,
        r#"&&\(b=a\.get\("n"\)\)&&\(b=([a-zA-Z0-9$]+)(?:\[\d+\])?\(b\),a\.set\("n",b\)"#,
        r#"var\s+([a-zA-Z0-9$]+)\s*=\s*function\(\s*a\s*\)\s*\{\s*var\s+b\s*=\s*a\.split\(\s*""\s*\)"#,
    ];

    let mut func_name = None;
    for pat in patterns {
        let re = Regex::new(pat)
            .map_err(|e| GrabError::PlayerChanged(format!("n-func regex compile: {e}")))?;
        if let Some(caps) = re.captures(player_js) {
            if let Some(m) = caps.get(1) {
                func_name = Some(m.as_str().to_string());
                break;
            }
        }
    }

    let raw_name = func_name.ok_or_else(|| {
        GrabError::PlayerChanged("could not locate n-transform function name".to_string())
    })?;

    // If `raw_name` is an array alias `var foo = [bar];`, resolve `bar`.
    let resolved_name = resolve_array_alias(player_js, &raw_name).unwrap_or(raw_name);
    let func_def = extract_named_function_def(player_js, &resolved_name)?;

    Ok(ExtractedFunction {
        name: resolved_name,
        script: func_def,
    })
}

/// Parse a `signatureCipher` query string (`url=...&s=...&sp=sig`) into `(url, s, sp)`.
pub fn parse_signature_cipher(cipher: &str) -> Result<(String, String, String)> {
    let mut url_val = None;
    let mut sig_val = None;
    let mut sp_val = "signature".to_string();

    for (k, v) in url::form_urlencoded::parse(cipher.as_bytes()) {
        match k.as_ref() {
            "url" => url_val = Some(v.into_owned()),
            "s" => sig_val = Some(v.into_owned()),
            "sp" => sp_val = v.into_owned(),
            _ => {}
        }
    }

    let url = url_val.ok_or_else(|| {
        GrabError::PlayerChanged("signatureCipher missing 'url' parameter".to_string())
    })?;
    let sig = sig_val.ok_or_else(|| {
        GrabError::PlayerChanged("signatureCipher missing 's' parameter".to_string())
    })?;
    Ok((url, sig, sp_val))
}

/// Resolve an [`AudioFormat`]'s playable URL, deciphering `signatureCipher` and
/// transforming the `n` query parameter if present, using `cache` and `evaluator`.
pub fn resolve_stream_url<F, J>(
    format: &AudioFormat,
    player_version: &str,
    fetch_player_js: F,
    cache: &PlayerCache,
    evaluator: &J,
) -> Result<String>
where
    F: FnOnce() -> Result<String>,
    J: JsEvaluator,
{
    let mut needs_sig = false;
    let (base_url, raw_sig, sp_param) = if let Some(u) = &format.url {
        (u.clone(), None, String::new())
    } else if let Some(cipher) = &format.signature_cipher {
        needs_sig = true;
        let (u, s, sp) = parse_signature_cipher(cipher)?;
        (u, Some(s), sp)
    } else {
        return Err(GrabError::PlayerChanged(
            "format has neither url nor signatureCipher".to_string(),
        ));
    };

    let mut parsed_url = Url::parse(&base_url)
        .map_err(|e| GrabError::PlayerChanged(format!("invalid stream URL: {e}")))?;

    let existing_n: Option<String> = parsed_url
        .query_pairs()
        .find(|(k, _)| k == "n")
        .map(|(_, v)| v.into_owned());

    let needs_n = existing_n.is_some();

    if !needs_sig && !needs_n {
        return Ok(parsed_url.to_string());
    }

    let cached = if let Some(c) = cache.get(player_version) {
        c
    } else {
        let js = fetch_player_js()?;
        let sig_func = extract_sig_function(&js).ok();
        let n_func = extract_n_function(&js).ok();
        let entry = CachedPlayer {
            version: player_version.to_string(),
            sig_func,
            n_func,
        };
        cache.insert(entry.clone());
        entry
    };

    if let Some(s) = raw_sig {
        let sig_fn = cached.sig_func.as_ref().ok_or_else(|| {
            GrabError::PlayerChanged(format!(
                "missing sig decipher function for player {player_version}"
            ))
        })?;
        let deciphered = evaluator.eval_sig(&sig_fn.script, &sig_fn.name, &s)?;
        parsed_url
            .query_pairs_mut()
            .append_pair(&sp_param, &deciphered);
    }

    if let Some(n_val) = existing_n {
        if let Some(n_fn) = cached.n_func.as_ref() {
            let transformed = evaluator.eval_n(&n_fn.script, &n_fn.name, &n_val)?;
            replace_query_param(&mut parsed_url, "n", &transformed);
        }
    }

    Ok(parsed_url.to_string())
}

fn replace_query_param(url: &mut Url, key: &str, new_val: &str) {
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            if k == key {
                (k.into_owned(), new_val.to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    url.query_pairs_mut().clear().extend_pairs(pairs);
}

fn resolve_array_alias(player_js: &str, name: &str) -> Option<String> {
    let escaped = regex::escape(name);
    let pat = format!(r"var\s+{escaped}\s*=\s*\[\s*([a-zA-Z0-9$]+)\s*\]");
    let re = Regex::new(&pat).ok()?;
    re.captures(player_js)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn extract_named_function_def(player_js: &str, name: &str) -> Result<String> {
    let escaped = regex::escape(name);
    let patterns = [
        format!(r"(?:var|let|const)?\s*{escaped}\s*=\s*function\s*\([^)]*\)\s*\{{"),
        format!(r"function\s+{escaped}\s*\([^)]*\)\s*\{{"),
    ];

    for pat in patterns {
        let re = Regex::new(&pat)
            .map_err(|e| GrabError::PlayerChanged(format!("func def regex: {e}")))?;
        if let Some(m) = re.find(player_js) {
            let open_brace = m.end() - 1;
            let end = find_matching_brace(player_js, open_brace)?;
            return Ok(format!("{};", &player_js[m.start()..=end]));
        }
    }
    Err(GrabError::PlayerChanged(format!(
        "could not extract definition for function '{name}'"
    )))
}

fn extract_named_object_def(player_js: &str, name: &str) -> Option<String> {
    let escaped = regex::escape(name);
    let pat = format!(r"var\s+{escaped}\s*=\s*\{{");
    let re = Regex::new(&pat).ok()?;
    let m = re.find(player_js)?;
    let open_brace = m.end() - 1;
    let end = find_matching_brace(player_js, open_brace).ok()?;
    Some(format!("{};", &player_js[m.start()..=end]))
}

fn find_matching_brace(src: &str, open_pos: usize) -> Result<usize> {
    let bytes = src.as_bytes();
    let mut depth = 0_i32;
    let mut in_quote: Option<u8> = None;
    let mut i = open_pos;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => in_quote = Some(b),
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    Err(GrabError::PlayerChanged(
        "unterminated JS brace block".to_string(),
    ))
}
