#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Offline and mock-fetcher integration tests for `metanoia_content::sync` (`INGEST.pipeline`).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use metanoia_content::error::ContentError;
use metanoia_content::shard::{self, ShardSet};
use metanoia_content::sync::{
    default_manifest, extract_zip_safe, file_sha256, parse_manifest, sync, sync_with_fetcher,
    verify_sha256, Fetcher, RateLimiter, SourceEntry, SourceKind, SourceStatus, SyncManifest,
    SyncOptions,
};
use rusqlite::Connection;
use tempfile::tempdir;

#[derive(Debug, Default)]
struct MockFetcher {
    /// url -> bytes
    payloads: BTreeMap<String, Vec<u8>>,
    calls: Mutex<Vec<(String, String)>>,
}

impl MockFetcher {
    fn new(payloads: BTreeMap<String, Vec<u8>>) -> Self {
        Self {
            payloads,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.lock().map_or(0, |c| c.len())
    }
}

impl Fetcher for MockFetcher {
    fn fetch(&self, id: &str, url: &str, dest_part: &Path) -> metanoia_content::error::Result<()> {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push((id.to_string(), url.to_string()));
        }
        let bytes = self
            .payloads
            .get(url)
            .ok_or_else(|| ContentError::Download {
                id: id.to_string(),
                url: url.to_string(),
                message: "mock 404".to_string(),
            })?;
        if let Some(parent) = dest_part.parent() {
            fs::create_dir_all(parent).map_err(|e| ContentError::Io {
                path: parent.display().to_string(),
                source: e,
            })?;
        }
        fs::write(dest_part, bytes).map_err(|e| ContentError::Io {
            path: dest_part.display().to_string(),
            source: e,
        })?;
        Ok(())
    }
}

fn make_zip_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, body) in entries {
            zw.start_file(*name, opts).expect("start zip entry");
            zw.write_all(body.as_bytes()).expect("write zip entry");
        }
        zw.finish().expect("finish zip");
    }
    buf.into_inner()
}

fn rp_fixture_entries() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "byzantine-majority-text-master/editions/rp2018-2023/csv/accented/no-variants/JOH.csv",
            "chapter,verse,text\n1,1,\"Ἐν ἀρχῇ ἦν ὁ Λόγος\"\n",
        ),
        (
            "byzantine-majority-text-master/editions/rp2018-2023/csv/strongs/with-parsing/JOH.csv",
            "chapter,verse,text\n1,1,\"εν 1722 {PREP} αρχη 746 {N-DSF} ην 1510 {V-IAI-3S} ο 3588 {T-NSM} λογος 3056 {N-NSM}\"\n",
        ),
    ]
}

fn web_usfm_text() -> &'static str {
    "\\id JHN\n\\c 1\n\\p\n\\v 1 \\w In|strong=\"G1722\"\\w* the beginning was the Word.\n"
}

fn brenton_usfm_text() -> &'static str {
    "\\id GEN\n\\c 1\n\\p\n\\v 1 In the beginning God made the heaven and the earth.\n"
}

fn strongs_js_text() -> &'static str {
    "var strongsGreekDictionary = {\n  \"G3056\": {\"lemma\": \"λόγος\", \"translit\": \"lógos\", \"strongs_def\": \"something said\", \"kjv_def\": \"word\"}\n};\nmodule.exports = strongsGreekDictionary;\n"
}

#[test]
fn default_manifest_has_tier_a_sources() {
    let m = default_manifest();
    let ids: Vec<&str> = m.sources.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["rp2018", "web", "brenton", "strongs"]);
    assert!(m.sources.iter().all(|s| s.enabled && !s.local_only));
}

#[test]
fn mock_download_verifies_sha256_skips_on_second_run_and_builds_shards_and_packs() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    let out_dir = dir.path().join("out");

    let rp_zip = make_zip_bytes(&rp_fixture_entries());
    let web_zip = make_zip_bytes(&[("43-JHNeng-web.usfm", web_usfm_text())]);
    let brenton_zip = make_zip_bytes(&[("02-GENeng-Brenton.usfm", brenton_usfm_text())]);
    let strongs_bytes = strongs_js_text().as_bytes().to_vec();

    let sha = |b: &[u8]| {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(b))
    };

    let manifest = SyncManifest {
        version: 1,
        sources: vec![
            SourceEntry {
                id: "rp2018".into(),
                kind: SourceKind::Rp2018,
                url: Some("https://example.test/rp.zip".into()),
                filename: "rp2018/rp.zip".into(),
                cache_aliases: vec![],
                extract_subpath: Some("byzantine-majority-text-master/editions/rp2018-2023".into()),
                sha256: Some(sha(&rp_zip)),
                license: "CC0".into(),
                attribution: None,
                language: Some("grc".into()),
                script: Some("Grek".into()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "web".into(),
                kind: SourceKind::WebUsfm,
                url: Some("https://example.test/web.zip".into()),
                filename: "web-usfm/web.zip".into(),
                cache_aliases: vec![],
                extract_subpath: None,
                sha256: Some(sha(&web_zip)),
                license: "Public Domain".into(),
                attribution: None,
                language: Some("eng".into()),
                script: Some("Latn".into()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "brenton".into(),
                kind: SourceKind::BrentonUsfm,
                url: Some("https://example.test/brenton.zip".into()),
                filename: "brenton-usfm/br.zip".into(),
                cache_aliases: vec![],
                extract_subpath: None,
                sha256: Some(sha(&brenton_zip)),
                license: "Public Domain".into(),
                attribution: None,
                language: Some("eng".into()),
                script: Some("Latn".into()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "strongs".into(),
                kind: SourceKind::StrongsGreek,
                url: Some("https://example.test/strongs.js".into()),
                filename: "strongs-greek-dictionary.js".into(),
                cache_aliases: vec![],
                extract_subpath: None,
                sha256: Some(sha(&strongs_bytes)),
                license: "CC-BY-SA".into(),
                attribution: None,
                language: Some("grc".into()),
                script: Some("Grek".into()),
                local_only: false,
                enabled: true,
            },
        ],
    };

    let mut payloads = BTreeMap::new();
    payloads.insert("https://example.test/rp.zip".into(), rp_zip);
    payloads.insert("https://example.test/web.zip".into(), web_zip);
    payloads.insert("https://example.test/brenton.zip".into(), brenton_zip);
    payloads.insert("https://example.test/strongs.js".into(), strongs_bytes);
    let fetcher = MockFetcher::new(payloads);

    let mut opts = SyncOptions::new(cache_dir.clone(), out_dir.clone());
    opts.manifest = manifest.clone();
    opts.rate_limit_ms = 0;

    // First run downloads all 4 sources.
    let report1 = sync_with_fetcher(&opts, &fetcher).expect("first sync");
    assert_eq!(fetcher.call_count(), 4);
    assert!(report1
        .sources
        .iter()
        .all(|s| s.status == SourceStatus::Downloaded));
    assert_eq!(report1.lexicon_entries, Some(1));
    assert!(report1
        .packs
        .iter()
        .any(|p| p.pack_id == "content-orthodox"));
    assert!(report1.packs.iter().any(|p| p.pack_id == "lexicon"));

    // Verify shards open cleanly via ShardSet.
    let conn = ShardSet::open(&report1.shards_dir).expect("open shardset");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM w_grc_rp2018.texts", [], |r| r.get(0))
        .expect("query rp texts");
    assert_eq!(count, 1);

    // Second run skips network completely (cache hit) and works in --offline mode.
    opts.offline = true;
    let report2 = sync(&opts).expect("offline cached sync");
    assert_eq!(fetcher.call_count(), 4);
    assert!(report2
        .sources
        .iter()
        .all(|s| s.status == SourceStatus::Cached));
}

#[test]
fn offline_mode_fails_on_cache_miss_without_network() {
    let dir = tempdir().expect("tempdir");
    let mut opts = SyncOptions::new(dir.path().join("empty-cache"), dir.path().join("out"));
    opts.offline = true;
    let err = sync(&opts).expect_err("must fail on offline cache miss");
    assert!(matches!(err, ContentError::OfflineCacheMiss { .. }));
}

#[test]
fn checksum_mismatch_is_rejected() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    fs::create_dir_all(&cache_dir).expect("mkdir");
    let strongs_path = cache_dir.join("strongs-greek-dictionary.js");
    fs::write(&strongs_path, strongs_js_text()).expect("write");

    let mut opts = SyncOptions::new(cache_dir, dir.path().join("out"));
    opts.offline = true;
    opts.manifest = SyncManifest {
        version: 1,
        sources: vec![SourceEntry {
            id: "strongs".into(),
            kind: SourceKind::StrongsGreek,
            url: None,
            filename: "strongs-greek-dictionary.js".into(),
            cache_aliases: vec![],
            extract_subpath: None,
            sha256: Some("0000000000000000000000000000000000000000000000000000000000000000".into()),
            license: "CC-BY-SA".into(),
            attribution: None,
            language: None,
            script: None,
            local_only: false,
            enabled: true,
        }],
    };
    let err = sync(&opts).expect_err("bad sha256 must fail");
    assert!(matches!(err, ContentError::ChecksumMismatch { .. }));
}

#[test]
fn local_only_shard_is_built_when_enabled_and_never_packed() {
    let dir = tempdir().expect("tempdir");
    let cache_dir = dir.path().join("cache");
    let out_dir = dir.path().join("out");

    // Seed a shipping Brenton source + a non-redistributable local_only source.
    let brenton_dir = cache_dir.join("brenton-usfm/x");
    fs::create_dir_all(&brenton_dir).expect("mkdir");
    fs::write(
        brenton_dir.join("02-GENeng-Brenton.usfm"),
        brenton_usfm_text(),
    )
    .expect("write");

    let dss_dir = cache_dir.join("dss-nc");
    fs::create_dir_all(&dss_dir).expect("mkdir");
    fs::write(
        dss_dir.join("Genesis.usfm"),
        "\\id GEN\n\\c 1\n\\p\n\\v 1 Local non-commercial scroll text.\n",
    )
    .expect("write");

    let toml_manifest = r#"
version = 1

[[source]]
id = "brenton"
kind = "brenton-usfm"
filename = "brenton-usfm/br.zip"
cache_aliases = ["brenton-usfm/x"]
license = "Public Domain"

[[source]]
id = "dss-nc"
kind = "local-witness"
filename = "dss-nc"
license = "CC-BY-NC"
local_only = true
"#;
    let manifest = parse_manifest(toml_manifest).expect("parse manifest");

    let mut opts = SyncOptions::new(cache_dir, out_dir);
    opts.manifest = manifest;
    opts.offline = true;
    opts.include_local_only = true;

    let report = sync(&opts).expect("sync with local_only");
    assert_eq!(report.local_shards.len(), 1);
    assert_eq!(report.local_shards[0].0, "local-dss-nc.db");

    // Verify local shard carries local_only=true and ships=0 metadata.
    let local_path = shard::local_witness_path(&report.shards_dir, "dss-nc");
    assert!(local_path.is_file());
    let conn = Connection::open(&local_path).expect("open local shard");
    let local_only: String = conn
        .query_row(
            "SELECT value FROM shard_meta WHERE key = 'local_only'",
            [],
            |r| r.get(0),
        )
        .expect("query local_only");
    assert_eq!(local_only, "true");

    // Verify no redistributable pack contains local-dss-nc.db.
    for pack in &report.packs {
        let f = fs::File::open(&pack.path).expect("open pack");
        let mut zip = zip::ZipArchive::new(f).expect("read pack zip");
        for i in 0..zip.len() {
            let name = zip
                .by_index(i)
                .expect("entry")
                .name()
                .expect("name")
                .to_string();
            assert!(
                !name.contains("local-dss-nc"),
                "local_only shard leaked into pack {}: {name}",
                pack.pack_id
            );
        }
    }
}

#[test]
fn non_shipping_license_without_local_only_is_refused() {
    let dir = tempdir().expect("tempdir");
    let mut opts = SyncOptions::new(dir.path().join("cache"), dir.path().join("out"));
    opts.offline = true;
    opts.manifest = SyncManifest {
        version: 1,
        sources: vec![SourceEntry {
            id: "restricted".into(),
            kind: SourceKind::WebUsfm,
            url: None,
            filename: "restricted.zip".into(),
            cache_aliases: vec![],
            extract_subpath: None,
            sha256: None,
            license: "CC-BY-NC-SA".into(),
            attribution: None,
            language: None,
            script: None,
            local_only: false,
            enabled: true,
        }],
    };
    let err = sync(&opts).expect_err("NC license without local_only must be refused");
    assert!(matches!(err, ContentError::LicenseRefused(_)));
}

#[test]
fn zip_path_traversal_is_rejected() {
    let dir = tempdir().expect("tempdir");
    let zip_path = dir.path().join("evil.zip");
    let bytes = make_zip_bytes(&[("../escape.txt", "boom")]);
    fs::write(&zip_path, bytes).expect("write evil zip");
    let err = extract_zip_safe(&zip_path, &dir.path().join("dest")).expect_err("must reject ..");
    assert!(matches!(err, ContentError::Archive { .. }));
}

#[test]
fn rate_limiter_enforces_spacing_and_sha256_helper_roundtrips() {
    let dir = tempdir().expect("tempdir");
    let p = dir.path().join("sample.txt");
    fs::write(&p, b"metanoia").expect("write");
    let h = file_sha256(&p).expect("hash");
    assert_eq!(
        verify_sha256("sample", &p, &h.to_uppercase()).expect("verify"),
        h
    );

    let mut limiter = RateLimiter::new(25);
    let t0 = Instant::now();
    limiter.wait();
    limiter.wait();
    assert!(t0.elapsed().as_millis() >= 20);
}
