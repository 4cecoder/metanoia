//! Reproducible offline content ingestion pipeline (`cargo mh content sync`).
//!
//! Manifest-driven source download (local cache, sha256 verification, rate
//! limiting, resume/skip-if-cached, `--offline` mode), Tier-A importers
//! (`rp2018`, `web`, `brenton`, `strongs`), optional Swete OCR assembly hook,
//! volatility shards (`core.db`, `witness-*.db`, `analysis.db`, `index.db`,
//! `lexicon-*.db`), explicit `local_only` shards (`local-<id>.db`, never
//! packed), and layer packs (`content-orthodox`, `lexicon`, ...).

use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::corpus::{self, WitnessSpec};
use crate::error::{io_err, ContentError, Result};
use crate::layer_pack::{build_packs, PackOptions};
use crate::lexicon;
use crate::rp;
use crate::shard::{self, ShardFile, ShardReport};
use crate::swete_assemble::{self, AssembleConfig};
use crate::usfm::parse_usfm_tokens;
use crate::witness_usfm::{self, UsfmSource};

/// Kind of content source in a [`SyncManifest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    Rp2018,
    WebUsfm,
    BrentonUsfm,
    StrongsGreek,
    SweteOcr,
    LocalWitness,
}

/// One source entry in a [`SyncManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceEntry {
    pub id: String,
    pub kind: SourceKind,
    /// Remote download URL (not needed when `--offline` and cached, or for local sources).
    #[serde(default)]
    pub url: Option<String>,
    /// Canonical relative path inside `--cache-dir` for the downloaded artifact.
    pub filename: String,
    /// Alternate relative paths checked under `--cache-dir` (for pre-populated offline caches).
    #[serde(default)]
    pub cache_aliases: Vec<String>,
    /// Subdirectory inside an extracted zip archive containing the importer input.
    #[serde(default)]
    pub extract_subpath: Option<String>,
    /// Optional expected lowercase/uppercase hex SHA-256 of the cached/downloaded file.
    #[serde(default)]
    pub sha256: Option<String>,
    /// License identifier (e.g. `CC0`, `Public Domain`, `CC-BY-SA`, `CC-BY-NC`).
    pub license: String,
    /// Optional attribution string (used for `LocalWitness` entries).
    #[serde(default)]
    pub attribution: Option<String>,
    /// Optional ISO 639-3 language code (used for `LocalWitness` entries, default `und`).
    #[serde(default)]
    pub language: Option<String>,
    /// Optional ISO 15924 script code (used for `LocalWitness` entries, default `Latn`).
    #[serde(default)]
    pub script: Option<String>,
    /// When true, the source is non-redistributable: written to `local-<id>.db` and never packed.
    #[serde(default)]
    pub local_only: bool,
    /// Whether this entry runs by default.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// Top-level ingestion manifest (TOML).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncManifest {
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    #[serde(default, rename = "source")]
    pub sources: Vec<SourceEntry>,
}

fn default_manifest_version() -> u32 {
    1
}

/// Default Tier-A manifest matching `docs/CONTENT_SOURCES.md` and the standard
/// offline cache layout (including `metanoia-cache/*/sources`).
pub fn default_manifest() -> SyncManifest {
    SyncManifest {
        version: 1,
        sources: vec![
            SourceEntry {
                id: "rp2018".to_string(),
                kind: SourceKind::Rp2018,
                url: Some(
                    "https://github.com/byztxt/byzantine-majority-text/archive/refs/heads/master.zip"
                        .to_string(),
                ),
                filename: "rp2018/rp.zip".to_string(),
                cache_aliases: vec![
                    "rp2018/x/byzantine-majority-text-master/editions/rp2018-2023".to_string(),
                    "rp2018/rp.zip".to_string(),
                ],
                extract_subpath: Some(
                    "byzantine-majority-text-master/editions/rp2018-2023".to_string(),
                ),
                sha256: None,
                license: "CC0".to_string(),
                attribution: None,
                language: Some("grc".to_string()),
                script: Some("Grek".to_string()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "web".to_string(),
                kind: SourceKind::WebUsfm,
                url: Some("https://eBible.org/Scriptures/eng-web_usfm.zip".to_string()),
                filename: "web-usfm/eng-web_usfm.zip".to_string(),
                cache_aliases: vec![
                    "v2-web/x".to_string(),
                    "web-usfm/x".to_string(),
                    "v2-web/eng-web_usfm.zip".to_string(),
                    "web-usfm/web.zip".to_string(),
                ],
                extract_subpath: None,
                sha256: None,
                license: "Public Domain".to_string(),
                attribution: None,
                language: Some("eng".to_string()),
                script: Some("Latn".to_string()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "brenton".to_string(),
                kind: SourceKind::BrentonUsfm,
                url: Some("https://ebible.org/Scriptures/eng-Brenton_usfm.zip".to_string()),
                filename: "brenton-usfm/eng-Brenton_usfm.zip".to_string(),
                cache_aliases: vec![
                    "v2-brenton/x".to_string(),
                    "brenton-usfm/x".to_string(),
                    "v2-brenton/eng-Brenton_usfm.zip".to_string(),
                    "brenton-usfm/br.zip".to_string(),
                ],
                extract_subpath: None,
                sha256: None,
                license: "Public Domain".to_string(),
                attribution: None,
                language: Some("eng".to_string()),
                script: Some("Latn".to_string()),
                local_only: false,
                enabled: true,
            },
            SourceEntry {
                id: "strongs".to_string(),
                kind: SourceKind::StrongsGreek,
                url: Some(
                    "https://raw.githubusercontent.com/openscriptures/strongs/master/greek/strongs-greek-dictionary.js"
                        .to_string(),
                ),
                filename: "strongs-greek-dictionary.js".to_string(),
                cache_aliases: vec!["strongs-greek-dictionary.js".to_string()],
                extract_subpath: None,
                sha256: None,
                license: "CC-BY-SA".to_string(),
                attribution: None,
                language: Some("grc".to_string()),
                script: Some("Grek".to_string()),
                local_only: false,
                enabled: true,
            },
        ],
    }
}

/// Parses a TOML [`SyncManifest`].
pub fn parse_manifest(text: &str) -> Result<SyncManifest> {
    let manifest: SyncManifest = toml::from_str(text)?;
    Ok(manifest)
}

/// Loads a TOML [`SyncManifest`] from disk.
pub fn load_manifest(path: &Path) -> Result<SyncManifest> {
    let text = fs::read_to_string(path).map_err(io_err(path))?;
    parse_manifest(&text)
}

/// Transport seam for downloading remote sources into a `.part` file (with resume).
pub trait Fetcher: fmt::Debug {
    /// Downloads `url` into `dest_part` (resuming if `dest_part` already exists).
    fn fetch(&self, id: &str, url: &str, dest_part: &Path) -> Result<()>;
}

/// Real HTTP fetcher backed by `curl -fsSL --retry 3 -C -` (supports resume).
#[derive(Debug, Default, Clone, Copy)]
pub struct CurlFetcher;

impl Fetcher for CurlFetcher {
    fn fetch(&self, id: &str, url: &str, dest_part: &Path) -> Result<()> {
        if let Some(parent) = dest_part.parent() {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        let output = Command::new("curl")
            .args([
                "-fsSL",
                "--retry",
                "3",
                "--retry-delay",
                "2",
                "-C",
                "-",
                "-o",
            ])
            .arg(dest_part)
            .arg(url)
            .output()
            .map_err(|e| ContentError::Download {
                id: id.to_string(),
                url: url.to_string(),
                message: format!("failed to spawn curl: {e}"),
            })?;
        if !output.status.success() {
            return Err(ContentError::Download {
                id: id.to_string(),
                url: url.to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }
}

/// Fetcher that never touches the network; always fails with [`ContentError::OfflineCacheMiss`].
#[derive(Debug, Clone)]
pub struct OfflineFetcher {
    pub cache_dir: PathBuf,
}

impl Fetcher for OfflineFetcher {
    fn fetch(&self, id: &str, _url: &str, _dest_part: &Path) -> Result<()> {
        Err(ContentError::OfflineCacheMiss {
            id: id.to_string(),
            cache_dir: self.cache_dir.display().to_string(),
        })
    }
}

/// Polite per-request rate limiter for remote source fetches.
#[derive(Debug)]
pub struct RateLimiter {
    min_delay: Duration,
    last_request: Option<Instant>,
}

impl RateLimiter {
    pub fn new(min_delay_ms: u64) -> Self {
        Self {
            min_delay: Duration::from_millis(min_delay_ms),
            last_request: None,
        }
    }

    /// Waits until at least `min_delay` has elapsed since the previous request.
    pub fn wait(&mut self) {
        if let Some(last) = self.last_request {
            let elapsed = last.elapsed();
            if let Some(rem) = self.min_delay.checked_sub(elapsed) {
                if !rem.is_zero() {
                    std::thread::sleep(rem);
                }
            }
        }
        self.last_request = Some(Instant::now());
    }
}

/// Computes lowercase hex SHA-256 of a file.
pub fn file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(io_err(path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(io_err(path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verifies `path` matches `expected` hex SHA-256 (case-insensitive).
pub fn verify_sha256(id: &str, path: &Path, expected: &str) -> Result<String> {
    let actual = file_sha256(path)?;
    if !actual.eq_ignore_ascii_case(expected.trim()) {
        return Err(ContentError::ChecksumMismatch {
            id: id.to_string(),
            path: path.display().to_string(),
            expected: expected.trim().to_ascii_lowercase(),
            actual,
        });
    }
    Ok(actual)
}

/// Extracts a zip archive into `dest_dir`, rejecting path traversal entries.
pub fn extract_zip_safe(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = File::open(zip_path).map_err(io_err(zip_path))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| ContentError::Archive {
        path: zip_path.display().to_string(),
        message: e.to_string(),
    })?;
    fs::create_dir_all(dest_dir).map_err(io_err(dest_dir))?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| ContentError::Archive {
            path: zip_path.display().to_string(),
            message: e.to_string(),
        })?;
        let entry_name = entry
            .name()
            .map_err(|e| ContentError::Archive {
                path: zip_path.display().to_string(),
                message: e.to_string(),
            })?
            .into_owned();
        let rel = Path::new(&entry_name);
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(ContentError::Archive {
                path: zip_path.display().to_string(),
                message: format!("unsafe zip path {entry_name:?}"),
            });
        }
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(io_err(&out_path))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(io_err(parent))?;
            }
            let mut out = File::create(&out_path).map_err(io_err(&out_path))?;
            std::io::copy(&mut entry, &mut out).map_err(io_err(&out_path))?;
            out.flush().map_err(io_err(&out_path))?;
        }
    }
    Ok(())
}

/// Options for running the ingestion pipeline.
#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub manifest: SyncManifest,
    pub cache_dir: PathBuf,
    pub out_dir: PathBuf,
    pub offline: bool,
    pub rate_limit_ms: u64,
    pub pack_version: u32,
    pub obb_package: Option<String>,
    pub min_core: String,
    pub skip_packs: bool,
    pub only: Option<Vec<String>>,
    /// Optional Swete OCR work dir (containing `ocr/`). When provided, runs Swete assembly.
    pub swete_work_dir: Option<PathBuf>,
    /// Include `local_only = true` entries (written as `local-<id>.db`, never packed).
    pub include_local_only: bool,
}

impl SyncOptions {
    pub fn new(cache_dir: PathBuf, out_dir: PathBuf) -> Self {
        Self {
            manifest: default_manifest(),
            cache_dir,
            out_dir,
            offline: false,
            rate_limit_ms: 500,
            pack_version: 1,
            obb_package: None,
            min_core: "0.1.0".to_string(),
            skip_packs: false,
            only: None,
            swete_work_dir: None,
            include_local_only: false,
        }
    }
}

/// Resolution status of one source during sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceStatus {
    Cached,
    Downloaded,
    Skipped,
    LocalOnly,
}

/// Per-source outcome in [`SyncReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceOutcome {
    pub id: String,
    pub kind: SourceKind,
    pub status: SourceStatus,
    pub resolved_path: Option<PathBuf>,
    pub sha256: Option<String>,
    pub local_only: bool,
}

/// Summary of one built layer pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackSummary {
    pub pack_id: String,
    pub path: PathBuf,
    pub bytes: u64,
}

/// Summary of the optional Swete OCR hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweteHookSummary {
    pub work_dir: PathBuf,
    pub out_dir: PathBuf,
    pub books_assembled: usize,
}

/// Full report returned by [`sync`] / [`sync_with_fetcher`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncReport {
    pub corpus_db: PathBuf,
    pub shards_dir: PathBuf,
    pub packs_dir: PathBuf,
    pub sources: Vec<SourceOutcome>,
    pub shard_files: Vec<(String, u64)>,
    pub refused_witnesses: Vec<String>,
    pub local_shards: Vec<(String, u64)>,
    pub lexicon_entries: Option<usize>,
    pub packs: Vec<PackSummary>,
    pub swete: Option<SweteHookSummary>,
}

fn dir_non_empty(path: &Path) -> bool {
    fs::read_dir(path)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

fn resolve_cached_artifact(cache_dir: &Path, entry: &SourceEntry) -> Option<PathBuf> {
    // 1. Check aliases first when they point to an already-extracted directory or file,
    //    unless sha256 is required (in which case prefer the archive file to verify).
    if entry.sha256.is_none() {
        for alias in &entry.cache_aliases {
            let p = cache_dir.join(alias);
            if p.is_dir() && dir_non_empty(&p) {
                return Some(p);
            }
        }
    }
    let primary = cache_dir.join(&entry.filename);
    if primary.exists() {
        return Some(primary);
    }
    for alias in &entry.cache_aliases {
        let p = cache_dir.join(alias);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn materialize_input(cache_dir: &Path, entry: &SourceEntry, artifact: &Path) -> Result<PathBuf> {
    if artifact.is_dir() {
        if let Some(sub) = &entry.extract_subpath {
            let nested = artifact.join(sub);
            if nested.is_dir() {
                return Ok(nested);
            }
        }
        return Ok(artifact.to_path_buf());
    }

    let is_zip = artifact
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !is_zip {
        return Ok(artifact.to_path_buf());
    }

    let extract_root = cache_dir.join(&entry.id).join("x");
    if !dir_non_empty(&extract_root) {
        extract_zip_safe(artifact, &extract_root)?;
    }
    if let Some(sub) = &entry.extract_subpath {
        let nested = extract_root.join(sub);
        if nested.is_dir() {
            return Ok(nested);
        }
    }
    Ok(extract_root)
}

fn fetch_or_cache(
    entry: &SourceEntry,
    opts: &SyncOptions,
    fetcher: &dyn Fetcher,
    limiter: &mut RateLimiter,
) -> Result<(PathBuf, SourceStatus, Option<String>)> {
    if let Some(existing) = resolve_cached_artifact(&opts.cache_dir, entry) {
        let verified_hash = if existing.is_file() {
            if let Some(expected) = &entry.sha256 {
                Some(verify_sha256(&entry.id, &existing, expected)?)
            } else {
                Some(file_sha256(&existing)?)
            }
        } else {
            None
        };
        let input = materialize_input(&opts.cache_dir, entry, &existing)?;
        let status = if entry.local_only {
            SourceStatus::LocalOnly
        } else {
            SourceStatus::Cached
        };
        return Ok((input, status, verified_hash));
    }

    if opts.offline {
        return Err(ContentError::OfflineCacheMiss {
            id: entry.id.clone(),
            cache_dir: opts.cache_dir.display().to_string(),
        });
    }

    let url = entry.url.as_deref().ok_or_else(|| {
        ContentError::Sync(format!(
            "source {:?} is not cached and has no download URL",
            entry.id
        ))
    })?;

    let dest = opts.cache_dir.join(&entry.filename);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let part = dest.with_extension(format!(
        "{}.part",
        dest.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("download")
    ));

    limiter.wait();
    fetcher.fetch(&entry.id, url, &part)?;

    let hash = if let Some(expected) = &entry.sha256 {
        verify_sha256(&entry.id, &part, expected)?
    } else {
        file_sha256(&part)?
    };
    fs::rename(&part, &dest).map_err(io_err(&dest))?;

    let input = materialize_input(&opts.cache_dir, entry, &dest)?;
    let status = if entry.local_only {
        SourceStatus::LocalOnly
    } else {
        SourceStatus::Downloaded
    };
    Ok((input, status, Some(hash)))
}

/// Imports a local-only USFM directory into `corpus_db` with `ships = 0` (license-gated)
/// and writes `local-<id>.db` into `shards_dir`.
fn import_local_witness(
    entry: &SourceEntry,
    src_dir: &Path,
    corpus_db: &Path,
    shards_dir: &Path,
) -> Result<ShardFile> {
    let spec = WitnessSpec {
        id: entry.id.clone(),
        name: format!("{} (local-only)", entry.id),
        language: entry.language.clone().unwrap_or_else(|| "und".to_string()),
        script: entry.script.clone().unwrap_or_else(|| "Latn".to_string()),
        edition: format!("local import: {}", entry.id),
        source_url: entry.url.clone().unwrap_or_else(|| "local".to_string()),
        license: entry.license.clone(),
        attribution: entry
            .attribution
            .clone()
            .unwrap_or_else(|| "Local-only user dataset; not for redistribution.".to_string()),
    };

    let mut conn = corpus::open_v2(corpus_db)?;

    let mut usfm_files = Vec::new();
    if src_dir.is_file() {
        usfm_files.push(src_dir.to_path_buf());
    } else if src_dir.is_dir() {
        for item in fs::read_dir(src_dir).map_err(io_err(src_dir))? {
            let path = item.map_err(io_err(src_dir))?.path();
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("usfm"))
            {
                usfm_files.push(path);
            }
        }
        usfm_files.sort();
    }

    let mut records = Vec::new();
    for file in usfm_files {
        let raw = fs::read_to_string(&file).map_err(io_err(&file))?;
        let work = file
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|stem| {
                if metanoia_core::canon::books().iter().any(|b| b.name == stem) {
                    Some(stem.to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "Genesis".to_string());
        for ch in parse_usfm_tokens(&raw) {
            for v in ch.verses {
                records.push(corpus::VerseRecord {
                    work: work.clone(),
                    chapter: ch.chapter,
                    verse: v.verse,
                    native_ref: format!("{work} {}:{}", ch.chapter, v.verse),
                    text: v.text,
                    tokens: v
                        .tokens
                        .into_iter()
                        .map(|t| corpus::Token {
                            surface: t.surface,
                            lemma: None,
                            morph: None,
                            strongs: t.strongs,
                            gloss: None,
                        })
                        .collect(),
                });
            }
        }
    }
    corpus::replace_witness(&mut conn, &spec, &records)?;
    // Force ships = 0 even if license looks permissive, because local_only is explicit.
    conn.execute(
        "UPDATE witnesses SET ships = 0 WHERE id = ?1",
        rusqlite::params![&entry.id],
    )?;
    drop(conn);

    let shard_path = shard::write_local_witness_shard(corpus_db, &entry.id, shards_dir)?;
    let bytes = fs::metadata(&shard_path)
        .map_err(io_err(&shard_path))?
        .len();
    let name = shard_path
        .file_name()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    Ok(ShardFile { name, bytes })
}

/// Runs the ingestion pipeline using the default fetcher (`OfflineFetcher` when
/// `opts.offline` is true, otherwise `CurlFetcher`).
pub fn sync(opts: &SyncOptions) -> Result<SyncReport> {
    if opts.offline {
        let fetcher = OfflineFetcher {
            cache_dir: opts.cache_dir.clone(),
        };
        sync_with_fetcher(opts, &fetcher)
    } else {
        sync_with_fetcher(opts, &CurlFetcher)
    }
}

/// Runs the ingestion pipeline with an injected [`Fetcher`] (for deterministic
/// offline/mock tests).
pub fn sync_with_fetcher(opts: &SyncOptions, fetcher: &dyn Fetcher) -> Result<SyncReport> {
    fs::create_dir_all(&opts.out_dir).map_err(io_err(&opts.out_dir))?;
    let corpus_db = opts.out_dir.join("corpus.db");
    let shards_dir = opts.out_dir.join("shards");
    let packs_dir = opts.out_dir.join("packs");
    fs::create_dir_all(&shards_dir).map_err(io_err(&shards_dir))?;

    // Ensure corpus DB exists even if only lexicon or swete is synced.
    let _ = corpus::open_v2(&corpus_db)?;

    let mut limiter = RateLimiter::new(opts.rate_limit_ms);
    let mut outcomes = Vec::new();
    let mut strongs_path: Option<PathBuf> = None;
    let mut brenton_dir: Option<PathBuf> = None;
    let mut local_entries: Vec<(SourceEntry, PathBuf)> = Vec::new();

    for entry in &opts.manifest.sources {
        let selected = opts
            .only
            .as_ref()
            .is_none_or(|list| list.iter().any(|id| id == &entry.id));
        if !entry.enabled || !selected {
            outcomes.push(SourceOutcome {
                id: entry.id.clone(),
                kind: entry.kind,
                status: SourceStatus::Skipped,
                resolved_path: None,
                sha256: None,
                local_only: entry.local_only,
            });
            continue;
        }

        // License gate: non-shipping licenses are refused unless explicitly marked local_only.
        if !entry.local_only && !corpus::license_ships(&entry.license) {
            return Err(ContentError::LicenseRefused(format!(
                "{} (license: {})",
                entry.id, entry.license
            )));
        }

        if entry.local_only && !opts.include_local_only {
            outcomes.push(SourceOutcome {
                id: entry.id.clone(),
                kind: entry.kind,
                status: SourceStatus::Skipped,
                resolved_path: None,
                sha256: None,
                local_only: true,
            });
            continue;
        }

        if entry.kind == SourceKind::SweteOcr {
            // Handled via the Swete OCR hook below.
            continue;
        }

        let (input_path, status, sha256) = fetch_or_cache(entry, opts, fetcher, &mut limiter)?;
        match entry.kind {
            SourceKind::Rp2018 => {
                rp::import_rp(&input_path, &corpus_db)?;
            }
            SourceKind::WebUsfm => {
                witness_usfm::import_usfm_dir(&input_path, &corpus_db, UsfmSource::Web)?;
            }
            SourceKind::BrentonUsfm => {
                brenton_dir = Some(input_path.clone());
                witness_usfm::import_usfm_dir(&input_path, &corpus_db, UsfmSource::Brenton)?;
            }
            SourceKind::StrongsGreek => {
                strongs_path = Some(input_path.clone());
            }
            SourceKind::LocalWitness => {
                local_entries.push((entry.clone(), input_path.clone()));
            }
            SourceKind::SweteOcr => {}
        }

        outcomes.push(SourceOutcome {
            id: entry.id.clone(),
            kind: entry.kind,
            status,
            resolved_path: Some(input_path),
            sha256,
            local_only: entry.local_only,
        });
    }

    // Optional Swete OCR assembly hook.
    let swete_summary = if let Some(work_dir) = &opts.swete_work_dir {
        let swete_out = opts.out_dir.join("swete");
        let reports = swete_assemble::assemble(&AssembleConfig {
            work_dir: work_dir.clone(),
            out_dir: swete_out.clone(),
            brenton_dir: brenton_dir.clone(),
            ref_dir: None,
            vols: vec![1, 2, 3],
            low_conf: 85.0,
            only: None,
        })?;
        Some(SweteHookSummary {
            work_dir: work_dir.clone(),
            out_dir: swete_out,
            books_assembled: reports.len(),
        })
    } else {
        None
    };

    // Build volatility shards from corpus_db.
    let ShardReport { files, refused } = shard::build_shards(&corpus_db, &shards_dir)?;

    // Import Strong's Greek lexicon shard if resolved.
    let lexicon_entries = if let Some(js_path) = &strongs_path {
        let rep = lexicon::import_strongs_greek(js_path, &shards_dir)?;
        Some(rep.entries)
    } else {
        None
    };

    // Import local-only shards (never packed).
    let mut local_shards = Vec::new();
    for (entry, input_path) in &local_entries {
        let sf = import_local_witness(entry, input_path, &corpus_db, &shards_dir)?;
        local_shards.push((sf.name, sf.bytes));
    }

    // Build redistributable layer packs (local-*.db are excluded by design).
    let packs = if opts.skip_packs {
        Vec::new()
    } else {
        fs::create_dir_all(&packs_dir).map_err(io_err(&packs_dir))?;
        let built = build_packs(&PackOptions {
            shards: shards_dir.clone(),
            out: packs_dir.clone(),
            version: opts.pack_version,
            obb_package: opts.obb_package.clone(),
            min_core: opts.min_core.clone(),
        })?;
        built
            .into_iter()
            .map(|p| PackSummary {
                pack_id: p.pack_id,
                path: p.path,
                bytes: p.bytes,
            })
            .collect()
    };

    let shard_files = files.into_iter().map(|f| (f.name, f.bytes)).collect();

    Ok(SyncReport {
        corpus_db,
        shards_dir,
        packs_dir,
        sources: outcomes,
        shard_files,
        refused_witnesses: refused,
        local_shards,
        lexicon_entries,
        packs,
        swete: swete_summary,
    })
}
