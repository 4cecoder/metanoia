//! Resumable, sha256-verified one-time model downloads (pure Rust; any [`HttpClient`]).
//!
//! A file is fetched in `Range` chunks into `<name>.part`; an interrupted download resumes from
//! the part file's length. Once complete the whole file is hashed and atomically renamed to its
//! final name; a hash mismatch deletes the part file so the next attempt starts clean.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use mediagrab::download::HttpClient;
use sha2::{Digest, Sha256};

/// One file of a downloadable model, pinned by size and sha256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// Fast Q4_K_M Qwen3-TTS 0.6B talker (629 MB; recommended for Android & lower-RAM laptops).
pub const QWEN3_TALKER_Q4_K_M: ModelFile = ModelFile {
    name: "qwen-talker-0.6b-base-Q4_K_M.gguf",
    url: "https://huggingface.co/Serveurperso/Qwen3-TTS-GGUF/resolve/main/qwen-talker-0.6b-base-Q4_K_M.gguf",
    sha256: "4b468ec7b1f62b90ef4ca316c0aa57deadfd54b2cf9651703ea753cedaf04226",
    size: 628_905_056,
};

/// Studio Q8_0 Qwen3-TTS 0.6B talker (993 MB; maximum fidelity for desktop / flagship phones).
pub const QWEN3_TALKER_Q8_0: ModelFile = ModelFile {
    name: "qwen-talker-0.6b-base-Q8_0.gguf",
    url: "https://huggingface.co/Serveurperso/Qwen3-TTS-GGUF/resolve/main/qwen-talker-0.6b-base-Q8_0.gguf",
    sha256: "d54dbaf10591421fa764ed630d764efa717ae40cd959bd48c66d4eb1af226426",
    size: 992_615_488,
};

/// Compact Q4_K_M Qwen3-TTS 12 Hz codec tokenizer (255 MB).
pub const QWEN3_CODEC_Q4_K_M: ModelFile = ModelFile {
    name: "qwen-tokenizer-12hz-Q4_K_M.gguf",
    url: "https://huggingface.co/Serveurperso/Qwen3-TTS-GGUF/resolve/main/qwen-tokenizer-12hz-Q4_K_M.gguf",
    sha256: "cf3788b4d50aaa665fb6e57c170396aae03a3555fea52d2b5d0cda902d658039",
    size: 254_974_752,
};

/// Studio Q8_0 Qwen3-TTS 12 Hz codec tokenizer (291 MB).
pub const QWEN3_CODEC_Q8_0: ModelFile = ModelFile {
    name: "qwen-tokenizer-12hz-Q8_0.gguf",
    url: "https://huggingface.co/Serveurperso/Qwen3-TTS-GGUF/resolve/main/qwen-tokenizer-12hz-Q8_0.gguf",
    sha256: "1883beeed99348fc35e23dd225e9082f93f6f8c109330a33d935baa8acdbfd94",
    size: 291_150_624,
};

/// Ultra-tiny Edge LLM: Qwen3 0.6B Q4_K_M (378 MiB; fast offline voice call & Greek tutor).
pub const QWEN3_EDGE_LLM_0_6B_Q4_K_M: ModelFile = ModelFile {
    name: "Qwen3-0.6B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q4_K_M.gguf",
    sha256: "",
    size: 396_705_472,
};

/// Compact Edge LLM: Qwen3 1.7B Q4_K_M (1.03 GiB; richer Greek/LXX exegesis on device).
pub const QWEN3_EDGE_LLM_1_7B_Q4_K_M: ModelFile = ModelFile {
    name: "Qwen3-1.7B-Q4_K_M.gguf",
    url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
    sha256: "",
    size: 1_107_409_472,
};

/// Flagship MoE Edge LLM: Qwen4 35B-A3B IQ2_S (11.88 GB core; streams in <= 3.5 GB RSS via `.mmoe`).
pub const QWEN4_35B_A3B_IQ2_S: ModelFile = ModelFile {
    name: "Qwen4-35B-A3B-IQ2_S.gguf",
    url: "https://huggingface.co/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF/resolve/main/Qwen4-35B-A3B-IQ2_S.gguf",
    sha256: "",
    size: 12_756_052_992,
};

/// All supported Qwen3-TTS GGUF files (fast Q4_K_M + studio Q8_0).
pub const QWEN3_MODELS: &[ModelFile] = &[
    QWEN3_TALKER_Q4_K_M,
    QWEN3_TALKER_Q8_0,
    QWEN3_CODEC_Q4_K_M,
    QWEN3_CODEC_Q8_0,
];

/// All supported on-device Edge LLM presets (dense Qwen3 + streaming Qwen4-35B-A3B MoE).
pub const EDGE_LLM_MODELS: &[ModelFile] = &[
    QWEN3_EDGE_LLM_0_6B_Q4_K_M,
    QWEN3_EDGE_LLM_1_7B_Q4_K_M,
    QWEN4_35B_A3B_IQ2_S,
];

/// Voice Pack 1 OBB: 10 Scholars & Icons + Tommy chibi (~6.5 MB).
pub const VOICE_PACK_1_OBB: ModelFile = ModelFile {
    name: "metanoia-voices-2026.12.13.obb",
    url: "https://github.com/4cecoder/metanoia/releases/download/2026.12.13/metanoia-voices-2026.12.13.obb",
    sha256: "33cc009a62ae85471dfd4b62581c3dd21e675556272bd3a19556927ded0687bf",
    size: 6_838_095,
};

/// Voice Pack 2 OBB: Legends (Morgan Freeman, Arnold Schwarzenegger, Sir David Attenborough, Michael Jackson; ~2.0 MB).
pub const VOICE_PACK_2_LEGENDS_OBB: ModelFile = ModelFile {
    name: "metanoia-voices-pack2-2026.12.13.obb",
    url: "https://github.com/4cecoder/metanoia/releases/download/2026.12.13/metanoia-voices-pack2-2026.12.13.obb",
    sha256: "7e1c606c4e0fe75451351a28740ab904d758e56e5e740fa3184817fd7802c70e",
    size: 2_095_813,
};

/// Voice Pack 3 OBB: WWE (The Rock, Stone Cold, Macho Man, Undertaker; ~2.0 MB).
pub const VOICE_PACK_3_WWE_OBB: ModelFile = ModelFile {
    name: "metanoia-voices-pack3-wwe-2026.12.13.obb",
    url: "https://github.com/4cecoder/metanoia/releases/download/2026.12.13/metanoia-voices-pack3-wwe-2026.12.13.obb",
    sha256: "19e6ac5a95b906f3cf73d05f50ad4e83df445edc8100bbd681488ba19e89afa2",
    size: 2_117_685,
};

/// All downloadable Voice Pack OBB add-ons.
pub const VOICE_PACK_OBBS: &[ModelFile] = &[
    VOICE_PACK_1_OBB,
    VOICE_PACK_2_LEGENDS_OBB,
    VOICE_PACK_3_WWE_OBB,
];

/// Download failures.
#[derive(Debug, thiserror::Error)]
pub enum ModelDownloadError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("network: {0}")]
    Network(String),
    #[error("{name}: checksum mismatch (expected {expected}, got {actual})")]
    Checksum {
        name: String,
        expected: String,
        actual: String,
    },
}

/// Bytes requested per `Range` GET.
const CHUNK: u64 = 4 * 1024 * 1024;
const RETRIES: usize = 3;

/// Final on-disk path of `file` inside `dir`.
pub fn model_path(dir: &Path, file: &ModelFile) -> PathBuf {
    dir.join(file.name)
}

/// `true` when `file` is fully present (size check only; hashing happens at download time).
pub fn is_present(dir: &Path, file: &ModelFile) -> bool {
    fs::metadata(model_path(dir, file))
        .is_ok_and(|m| m.len() == file.size || (file.sha256.is_empty() && m.len() > 0))
}

/// Bytes already fetched into `<name>.part` for resumable download display.
pub fn partial_bytes(dir: &Path, file: &ModelFile) -> u64 {
    fs::metadata(dir.join(format!("{}.part", file.name))).map_or(0, |m| m.len())
}

/// Total installed bytes across `files` inside `dir`.
pub fn total_installed_bytes(dir: &Path, files: &[ModelFile]) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    for f in files {
        if let Ok(m) = fs::metadata(model_path(dir, f)) {
            if m.len() > 0 {
                count += 1;
                bytes = bytes.saturating_add(m.len());
            }
        }
    }
    (count, bytes)
}

/// SHA-256 of the file at `path` as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Ensures `file` exists in `dir`, downloading (and resuming) as needed.
///
/// `progress(done, total)` is called after every chunk. Returns the final path.
pub fn ensure_model_file<H: HttpClient>(
    http: &H,
    dir: &Path,
    file: &ModelFile,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, ModelDownloadError> {
    fs::create_dir_all(dir)?;
    let dest = model_path(dir, file);
    // OBBs are extracted directly into the user's catalog, including on reinstall.
    // Verify the cached archive here on the worker, never on each UI frame.
    if is_present(dir, file) && (!file.name.ends_with(".obb") || sha256_file(&dest)? == file.sha256)
    {
        progress(file.size, file.size);
        return Ok(dest);
    }
    let part = dir.join(format!("{}.part", file.name));
    let mut have = fs::metadata(&part).map_or(0, |m| m.len());
    if have > file.size {
        fs::remove_file(&part)?;
        have = 0;
    }
    let mut out = OpenOptions::new().create(true).append(true).open(&part)?;
    // Steam-style LAN cache: probe local Wi-Fi peers first; fall back to internet URL seamlessly.
    let mut lan_url = crate::lan_cache::discover_lan_peer_url(file.name, 300);
    progress(have, file.size);
    while have < file.size {
        let end = (have + CHUNK - 1).min(file.size - 1);
        let headers = [("Range".to_string(), format!("bytes={have}-{end}"))];
        let (status, body) = if let Some(ref peer) = lan_url {
            match fetch(http, peer, &headers) {
                Ok(r) => r,
                Err(_) => {
                    lan_url = None;
                    fetch(http, file.url, &headers)?
                }
            }
        } else {
            fetch(http, file.url, &headers)?
        };
        if body.is_empty() {
            return Err(ModelDownloadError::Network(format!(
                "{}: empty response at byte {have}",
                file.name
            )));
        }
        // If a server ignored Range and returned 200 OK while resuming, restart cleanly from 0
        // instead of corrupting the .part file by appending byte 0 at offset `have`.
        if status == 200 && have > 0 {
            drop(out);
            let _ = fs::remove_file(&part);
            out = OpenOptions::new().create(true).append(true).open(&part)?;
            have = 0;
        }
        let want = (end - have + 1) as usize;
        let slice = if status == 200 && have == 0 {
            &body[..file.size.min(body.len() as u64) as usize]
        } else {
            &body[..body.len().min(want)]
        };
        out.write_all(slice)?;
        have += slice.len() as u64;
        progress(have, file.size);
    }
    out.flush()?;
    drop(out);

    let actual = sha256_file(&part)?;
    if actual != file.sha256 {
        let _ = fs::remove_file(&part);
        return Err(ModelDownloadError::Checksum {
            name: file.name.to_string(),
            expected: file.sha256.to_string(),
            actual,
        });
    }
    fs::rename(&part, &dest)?;
    Ok(dest)
}

fn fetch<H: HttpClient>(
    http: &H,
    url: &str,
    headers: &[(String, String)],
) -> Result<(u16, Vec<u8>), ModelDownloadError> {
    let mut last = String::new();
    for _ in 0..=RETRIES {
        match http.get(url, headers) {
            Ok(r) if r.status == 200 || r.status == 206 => return Ok((r.status, r.body)),
            Ok(r) => last = format!("HTTP {}", r.status),
            Err(e) => last = e.to_string(),
        }
    }
    Err(ModelDownloadError::Network(last))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use mediagrab::download::HttpResponse;
    use mediagrab::error::GrabError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct RangeHttp {
        data: Vec<u8>,
        gets: AtomicUsize,
        fail_first: AtomicUsize,
    }

    impl HttpClient for RangeHttp {
        fn get(
            &self,
            _url: &str,
            headers: &[(String, String)],
        ) -> mediagrab::error::Result<HttpResponse> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            if self.fail_first.load(Ordering::SeqCst) > 0 {
                self.fail_first.fetch_sub(1, Ordering::SeqCst);
                return Err(GrabError::Network("flaky".into()));
            }
            let range = headers.iter().find(|(k, _)| k == "Range").unwrap();
            let spec = range.1.strip_prefix("bytes=").unwrap();
            let (s, e) = spec.split_once('-').unwrap();
            let s: usize = s.parse().unwrap();
            let e: usize = e.parse::<usize>().unwrap().min(self.data.len() - 1);
            Ok(HttpResponse {
                status: 206,
                content_type: None,
                content_length: None,
                content_range_total: Some(self.data.len() as u64),
                body: self.data[s..=e].to_vec(),
            })
        }

        fn post_json(
            &self,
            _: &str,
            _: &[(String, String)],
            _: &str,
        ) -> mediagrab::error::Result<String> {
            Err(GrabError::Network("unused".into()))
        }
    }

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn spec(data: &[u8]) -> ModelFile {
        ModelFile {
            name: "m.bin",
            url: "https://example.invalid/m.bin",
            sha256: leak(hex::encode(Sha256::digest(data))),
            size: data.len() as u64,
        }
    }

    fn payload(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn downloads_in_chunks_verifies_and_reports_progress() {
        let data = payload(CHUNK as usize * 2 + 123);
        let dir = tempfile::tempdir().unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let mut seen = Vec::new();
        let path = ensure_model_file(&http, dir.path(), &spec(&data), &mut |d, t| {
            seen.push((d, t))
        })
        .unwrap();
        assert_eq!(fs::read(path).unwrap(), data);
        assert_eq!(http.gets.load(Ordering::SeqCst), 3);
        assert_eq!(seen.first(), Some(&(0, data.len() as u64)));
        assert_eq!(seen.last(), Some(&(data.len() as u64, data.len() as u64)));
        assert!(!dir.path().join("m.bin.part").exists());
    }

    #[test]
    fn present_file_is_not_refetched() {
        let data = payload(1000);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin"), &data).unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn corrupted_same_length_cached_obb_is_refetched() {
        let dir = tempfile::tempdir().unwrap();
        let data = payload(128);
        let file = ModelFile {
            name: "pack.obb",
            ..spec(&data)
        };
        fs::write(dir.path().join(file.name), vec![0; data.len()]).unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let path = ensure_model_file(&http, dir.path(), &file, &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(path).unwrap(), data);
        ensure_model_file(&http, dir.path(), &file, &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn resumes_from_part_file() {
        let data = payload(CHUNK as usize + 500);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin.part"), &data[..CHUNK as usize]).unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let path = ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
        assert_eq!(http.gets.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(path).unwrap(), data);
    }

    #[test]
    fn retries_transient_errors() {
        let data = payload(100);
        let dir = tempfile::tempdir().unwrap();
        let http = RangeHttp {
            data: data.clone(),
            gets: 0.into(),
            fail_first: 2.into(),
        };
        ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap();
    }

    #[test]
    fn corrupt_download_is_rejected_and_part_removed() {
        let data = payload(100);
        let dir = tempfile::tempdir().unwrap();
        let mut bad = data.clone();
        bad[50] ^= 0xFF;
        let http = RangeHttp {
            data: bad,
            gets: 0.into(),
            fail_first: 0.into(),
        };
        let err = ensure_model_file(&http, dir.path(), &spec(&data), &mut |_, _| {}).unwrap_err();
        assert!(matches!(err, ModelDownloadError::Checksum { .. }));
        assert!(!dir.path().join("m.bin.part").exists());
        assert!(!dir.path().join("m.bin").exists());
    }
}
