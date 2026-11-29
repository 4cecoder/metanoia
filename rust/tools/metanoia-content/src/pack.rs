//! Builds a versioned content pack (`content-<ver>.pack`, or `patch.<ver>.<pkg>.obb`
//! for Android) with `metanoia-assets`. Contents:
//! - `bible.db`: a `VACUUM INTO` copy of the source with `verses_fts` and `strongs_norm` built,
//! - `voices.json`: the voice registry, with each `audio` rewritten to `wav/<file>`,
//! - `wav/*.wav`: every reference WAV, copied from the repo root.

use std::path::{Path, PathBuf};

use metanoia_assets::{desktop_file_name, obb_file_name, Pack, PackBuilder, Tier};
use rusqlite::Connection;
use serde_json::Value;

use crate::error::{io_err, ContentError, Result};
use crate::{fts, strongs};

pub const PACK_ID: &str = "metanoia-content";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentPackOptions {
    /// Source content DB (never modified).
    pub db: PathBuf,
    pub version: u32,
    pub out_dir: PathBuf,
    /// `voices.json` to package.
    pub voices: PathBuf,
    /// Repo root; relative `audio` paths in `voices.json` resolve against it.
    pub root: PathBuf,
    /// Android OBB package name; `None` writes the desktop `.pack` name.
    pub obb_package: Option<String>,
    pub min_core: String,
}

/// Writes the pack into `opts.out_dir` and returns its path.
pub fn build_content_pack(opts: &ContentPackOptions) -> Result<PathBuf> {
    if !opts.db.exists() {
        return Err(ContentError::SourceNotFound(opts.db.display().to_string()));
    }
    std::fs::create_dir_all(&opts.out_dir).map_err(io_err(&opts.out_dir))?;
    let stage = opts.out_dir.join(format!(
        ".stage-content-{}-{}",
        opts.version,
        std::process::id()
    ));
    if stage.exists() {
        std::fs::remove_dir_all(&stage).map_err(io_err(&stage))?;
    }
    std::fs::create_dir_all(stage.join("wav")).map_err(io_err(&stage))?;

    let result = stage_and_pack(opts, &stage);
    let _ = std::fs::remove_dir_all(&stage);
    result
}

fn stage_and_pack(opts: &ContentPackOptions, stage: &Path) -> Result<PathBuf> {
    let bible = stage.join("bible.db");
    {
        let src =
            Connection::open_with_flags(&opts.db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let quoted = bible.display().to_string().replace('\'', "''");
        src.execute_batch(&format!("VACUUM INTO '{quoted}'"))?;
    }
    fts::build_fts(&bible)?;
    strongs::normalize_strongs(&bible)?;
    Connection::open(&bible)?.execute_batch("VACUUM")?;

    let raw = std::fs::read_to_string(&opts.voices).map_err(io_err(&opts.voices))?;
    let mut voices: Value = serde_json::from_str(&raw).map_err(|e| ContentError::Json {
        path: opts.voices.display().to_string(),
        message: e.to_string(),
    })?;
    if let Some(map) = voices.as_object_mut() {
        for entry in map.values_mut() {
            let Some(audio) = entry.get("audio").and_then(Value::as_str) else {
                continue;
            };
            let src = opts.root.join(audio);
            if !src.is_file() {
                return Err(ContentError::FileNotFound(src.display().to_string()));
            }
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| ContentError::FileNotFound(src.display().to_string()))?
                .to_string();
            std::fs::copy(&src, stage.join("wav").join(&name)).map_err(io_err(&src))?;
            entry["audio"] = Value::String(format!("wav/{name}"));
        }
    }
    let mut text = serde_json::to_string_pretty(&voices)?;
    text.push('\n');
    std::fs::write(stage.join("voices.json"), text).map_err(io_err(stage))?;

    let tier = Tier::Content;
    let file_name = match opts.obb_package.as_deref() {
        Some(pkg) => obb_file_name(tier, opts.version, pkg),
        None => desktop_file_name(tier, opts.version),
    };
    let out = opts.out_dir.join(file_name);
    PackBuilder::new(PACK_ID, tier, opts.version)
        .min_core(&opts.min_core)
        .build(stage, &out)?;
    Ok(out)
}

/// Opens a built pack and verifies every file against the manifest for `core_version`.
pub fn verify_pack(path: &Path, core_version: &str) -> Result<()> {
    Pack::open(path)?.verify(core_version)?;
    Ok(())
}
