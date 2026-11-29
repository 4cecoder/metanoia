//! Asset packs: stored (uncompressed) zips with a `manifest.json` at the root.
//!
//! Stored entries let large GGUF files be memory-mapped straight out of the
//! pack (see [`Pack::entry_offset`]) while SQLite files are extracted once.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

const MANIFEST_NAME: &str = "manifest.json";
const CHUNK: usize = 64 * 1024;

/// Asset tiers that ship as packs. Code and user data are not packs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Content,
    Models,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Content => "content",
            Tier::Models => "models",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub pack_id: String,
    pub tier: Tier,
    pub version: u32,
    pub min_core: String,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Error)]
pub enum AssetError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("manifest json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("missing entry: {0}")]
    Missing(String),
    #[error("size mismatch for {path}: expected {expected}, got {actual}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("sha256 mismatch for {path}: expected {expected}, got {actual}")]
    HashMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("pack requires core >= {required}, running {current}")]
    IncompatibleCore { required: String, current: String },
    #[error("entry is compressed, not stored: {0}")]
    NotStored(String),
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("invalid semver: {0:?}")]
    InvalidVersion(String),
}

pub type Result<T> = std::result::Result<T, AssetError>;

/// Builds a stored zip pack from a directory tree.
#[derive(Debug)]
pub struct PackBuilder {
    pack_id: String,
    tier: Tier,
    version: u32,
    min_core: String,
}

impl PackBuilder {
    pub fn new(pack_id: &str, tier: Tier, version: u32) -> Self {
        Self {
            pack_id: pack_id.to_string(),
            tier,
            version,
            min_core: "0.0.0".to_string(),
        }
    }

    pub fn min_core(mut self, v: &str) -> Self {
        self.min_core = v.to_string();
        self
    }

    /// Writes `out` (via a `.part` temp file and rename) from every file under `src_dir`.
    /// Entries are sorted by relative path so output is deterministic.
    pub fn build(&self, src_dir: &Path, out: &Path) -> Result<Manifest> {
        parse_semver(&self.min_core)?;
        let mut rel_paths = Vec::new();
        collect_files(src_dir, src_dir, &mut rel_paths)?;
        rel_paths.sort();
        if rel_paths.iter().any(|p| p == MANIFEST_NAME) {
            return Err(AssetError::InvalidManifest(format!(
                "{MANIFEST_NAME} is reserved"
            )));
        }

        let mut files = Vec::with_capacity(rel_paths.len());
        for rel in &rel_paths {
            let full = src_dir.join(rel);
            let mut f = File::open(&full)?;
            let mut hasher = Sha256::new();
            let mut size = 0u64;
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                size += n as u64;
            }
            files.push(FileEntry {
                path: rel.clone(),
                size,
                sha256: hex::encode(hasher.finalize()),
            });
        }

        let manifest = Manifest {
            pack_id: self.pack_id.clone(),
            tier: self.tier,
            version: self.version,
            min_core: self.min_core.clone(),
            files,
        };
        manifest.validate()?;

        let mut part_os = out.as_os_str().to_owned();
        part_os.push(".part");
        let part = PathBuf::from(part_os);
        {
            let file = File::create(&part)?;
            let mut zw = zip::ZipWriter::new(file);
            let opts = stored_options();
            zw.start_file(MANIFEST_NAME, opts)?;
            zw.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
            for entry in &manifest.files {
                zw.start_file(entry.path.as_str(), opts)?;
                let mut f = File::open(src_dir.join(&entry.path))?;
                io::copy(&mut f, &mut zw)?;
            }
            zw.finish()?.sync_all()?;
        }
        fs::rename(&part, out)?;
        Ok(manifest)
    }
}

fn stored_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            collect_files(root, &path, out)?;
        } else if ty.is_file() {
            let rel = path.strip_prefix(root).map_err(io::Error::other)?;
            let parts: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            out.push(parts.join("/"));
        }
    }
    Ok(())
}

/// An opened pack. Opening reads and validates the manifest only; call
/// [`Pack::verify`] to check every file.
#[derive(Debug)]
pub struct Pack {
    path: PathBuf,
    manifest: Manifest,
}

/// Byte range of a stored entry's data inside the pack file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryOffset {
    pub offset: u64,
    pub len: u64,
}

impl Pack {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut archive = zip::ZipArchive::new(File::open(&path)?)?;
        let mut raw = Vec::new();
        match archive.by_name(MANIFEST_NAME) {
            Ok(mut f) => {
                f.read_to_end(&mut raw)?;
            }
            Err(zip::result::ZipError::FileNotFound) => {
                return Err(AssetError::Missing(MANIFEST_NAME.to_string()))
            }
            Err(e) => return Err(e.into()),
        }
        let manifest: Manifest = serde_json::from_slice(&raw)?;
        manifest.validate()?;
        Ok(Self { path, manifest })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Checks the pack's `min_core` against `core_version`, then recomputes the
    /// size and sha256 of every listed file from the stored bytes on disk.
    pub fn verify(&self, core_version: &str) -> Result<()> {
        let required = parse_semver(&self.manifest.min_core)?;
        let current = parse_semver(core_version)?;
        if current < required {
            return Err(AssetError::IncompatibleCore {
                required: self.manifest.min_core.clone(),
                current: core_version.to_string(),
            });
        }
        let mut file = File::open(&self.path)?;
        for entry in &self.manifest.files {
            let loc = self.entry_offset(&entry.path)?;
            if loc.len != entry.size {
                return Err(AssetError::SizeMismatch {
                    path: entry.path.clone(),
                    expected: entry.size,
                    actual: loc.len,
                });
            }
            file.seek(SeekFrom::Start(loc.offset))?;
            let mut reader = (&mut file).take(loc.len);
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            let actual = hex::encode(hasher.finalize());
            if actual != entry.sha256 {
                return Err(AssetError::HashMismatch {
                    path: entry.path.clone(),
                    expected: entry.sha256.clone(),
                    actual,
                });
            }
        }
        Ok(())
    }

    /// Reads one entry fully (zip CRC is checked by the zip crate).
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let mut archive = zip::ZipArchive::new(File::open(&self.path)?)?;
        let mut f = archive.by_name(path).map_err(|e| map_not_found(e, path))?;
        let mut out = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut out)?;
        Ok(out)
    }

    /// Streams one entry to `dest`. Writes `dest.part`, checks the manifest sha256,
    /// then renames into place. On failure nothing is left at `dest`.
    pub fn extract_to(&self, path: &str, dest: &Path) -> Result<()> {
        let expected = self
            .manifest
            .files
            .iter()
            .find(|f| f.path == path)
            .ok_or_else(|| AssetError::Missing(path.to_string()))?;
        let mut archive = zip::ZipArchive::new(File::open(&self.path)?)?;
        let mut src = archive.by_name(path).map_err(|e| map_not_found(e, path))?;

        let mut part_os = dest.as_os_str().to_owned();
        part_os.push(".part");
        let part = PathBuf::from(part_os);
        let mut hasher = Sha256::new();
        let write_result = (|| -> Result<()> {
            let mut out = File::create(&part)?;
            let mut buf = vec![0u8; CHUNK];
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
            out.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_result {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        let actual = hex::encode(hasher.finalize());
        if actual != expected.sha256 {
            let _ = fs::remove_file(&part);
            return Err(AssetError::HashMismatch {
                path: path.to_string(),
                expected: expected.sha256.clone(),
                actual,
            });
        }
        fs::rename(&part, dest)?;
        Ok(())
    }

    /// Byte offset and length of a stored entry's data within the pack file.
    pub fn entry_offset(&self, path: &str) -> Result<EntryOffset> {
        let mut archive = zip::ZipArchive::new(File::open(&self.path)?)?;
        let f = archive.by_name(path).map_err(|e| map_not_found(e, path))?;
        if f.compression() != zip::CompressionMethod::Stored {
            return Err(AssetError::NotStored(path.to_string()));
        }
        let header_start = f.header_start();
        let len = f.size();
        drop(f);
        let mut file = archive.into_inner();
        Ok(EntryOffset {
            offset: local_data_start(&mut file, header_start)?,
            len,
        })
    }
}

/// Offset of an entry's data, computed from its local file header (PKZIP
/// spec: 30 fixed bytes, then name and extra field). zip 9 only reports the
/// data start once it has been read, so it is derived here instead.
fn local_data_start(file: &mut File, header_start: u64) -> Result<u64> {
    const LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
    const FIXED_LEN: u64 = 30;
    let mut hdr = [0u8; FIXED_LEN as usize];
    file.seek(SeekFrom::Start(header_start))?;
    file.read_exact(&mut hdr)?;
    if u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) != LOCAL_HEADER_SIG {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad local file header").into());
    }
    let name_len = u64::from(u16::from_le_bytes([hdr[26], hdr[27]]));
    let extra_len = u64::from(u16::from_le_bytes([hdr[28], hdr[29]]));
    Ok(header_start + FIXED_LEN + name_len + extra_len)
}

fn map_not_found(e: zip::result::ZipError, path: &str) -> AssetError {
    match e {
        zip::result::ZipError::FileNotFound => AssetError::Missing(path.to_string()),
        other => other.into(),
    }
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        for f in &self.files {
            let p = &f.path;
            let bad = p.is_empty()
                || p == MANIFEST_NAME
                || p.starts_with('/')
                || p.contains('\\')
                || p.split('/').any(|c| c.is_empty() || c == "." || c == "..");
            if bad {
                return Err(AssetError::InvalidManifest(format!("unsafe path: {p:?}")));
            }
        }
        Ok(())
    }
}

/// Finds the highest-version valid pack of a tier across search directories.
/// Corrupt, incompatible or wrong-tier packs are skipped.
#[derive(Debug)]
pub struct Resolver {
    pub search_dirs: Vec<PathBuf>,
}

impl Resolver {
    pub fn resolve(&self, tier: Tier, core_version: &str) -> Option<Pack> {
        let mut best: Option<Pack> = None;
        for dir in &self.search_dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("pack") || !path.is_file() {
                    continue;
                }
                let Ok(pack) = Pack::open(&path) else {
                    continue;
                };
                if pack.manifest.tier != tier || pack.verify(core_version).is_err() {
                    continue;
                }
                let better = match &best {
                    None => true,
                    Some(b) => pack.manifest.version > b.manifest.version,
                };
                if better {
                    best = Some(pack);
                }
            }
        }
        best
    }
}

/// Android OBB name: `main.<ver>.<pkg>.obb` for models, `patch.<ver>.<pkg>.obb` for content.
pub fn obb_file_name(tier: Tier, version: u32, package: &str) -> String {
    let prefix = match tier {
        Tier::Models => "main",
        Tier::Content => "patch",
    };
    format!("{prefix}.{version}.{package}.obb")
}

/// Desktop pack name: `content-<ver>.pack` or `models-<ver>.pack`.
pub fn desktop_file_name(tier: Tier, version: u32) -> String {
    format!("{}-{version}.pack", tier.as_str())
}

/// Parses `major.minor.patch` (numeric components only).
fn parse_semver(s: &str) -> Result<(u64, u64, u64)> {
    let bad = || AssetError::InvalidVersion(s.to_string());
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 3 {
        return Err(bad());
    }
    let mut nums = [0u64; 3];
    for (i, p) in parts.iter().enumerate() {
        nums[i] = p.parse().map_err(|_| bad())?;
    }
    Ok((nums[0], nums[1], nums[2]))
}
