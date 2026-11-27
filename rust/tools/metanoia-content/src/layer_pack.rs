//! Layer packs built from volatility shards (`docs/RUST_MIGRATION.md`, "Content packaging
//! by volatility"). Packs by layer: `content-orthodox` (main: carries `core.db`),
//! `content-ethiopian`, `content-second-temple`, `content-fathers`, `content-analysis`,
//! and `lexicon`. Each pack is a stored zip from [`metanoia_assets::PackBuilder`] and
//! holds a `shards.json` manifest: shard file, kind, witness, schema version, sha256,
//! size, license summary and `depends_on`. Layers without witnesses are not built.
//!
//! A witness belongs to the lowest layer any of its works falls in. A work is orthodox
//! when it is in the Protestant, Catholic or Orthodox canon, Ethiopian when it is only
//! in the Ethiopian canon, and second-temple when it is in no church canon.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use metanoia_assets::{Pack, PackBuilder, Tier};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{io_err, ContentError, Result};
use crate::index;
use crate::lexicon;
use crate::shard::{
    self, shard_ids, ANALYSIS_FILE, CORE_FILE, LEXICON_PREFIX, SHARD_SCHEMA_VERSION, WITNESS_PREFIX,
};

const INDEX_FILE: &str = "index.db";
const SHARDS_MANIFEST: &str = "shards.json";
const LICENSE_FILE: &str = "LICENSE.txt";

/// Layer of a witness or work. Ordered: a witness takes the lowest layer it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    Orthodox,
    Ethiopian,
    SecondTemple,
    Fathers,
}

impl Layer {
    pub fn pack_id(self) -> &'static str {
        match self {
            Layer::Orthodox => "content-orthodox",
            Layer::Ethiopian => "content-ethiopian",
            Layer::SecondTemple => "content-second-temple",
            Layer::Fathers => "content-fathers",
        }
    }
}

/// Layer of one work from its `works.canons` value (comma-separated canon names).
pub fn layer_of_canons(canons: &str) -> Layer {
    let members: Vec<&str> = canons.split(',').map(str::trim).collect();
    if members
        .iter()
        .any(|m| matches!(*m, "Protestant" | "Catholic" | "Orthodox"))
    {
        Layer::Orthodox
    } else if members.contains(&"Ethiopian") {
        Layer::Ethiopian
    } else {
        Layer::SecondTemple
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackOptions {
    /// Directory produced by `metanoia-content shard` (plus `lexicon-*.db` files).
    pub shards: PathBuf,
    pub out: PathBuf,
    pub version: u32,
    /// Android OBB package name; `None` writes desktop `<pack>-<ver>.pack`.
    pub obb_package: Option<String>,
    pub min_core: String,
}

/// One shard as listed in a pack's `shards.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardEntry {
    pub file: String,
    pub kind: String,
    pub witness: Option<String>,
    pub schema_version: u32,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseEntry {
    pub id: String,
    pub license: String,
    pub attribution: String,
}

/// The `shards.json` manifest stored inside every pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardsManifest {
    pub pack_id: String,
    pub version: u32,
    pub schema_version: u32,
    pub depends_on: Vec<String>,
    pub shards: Vec<ShardEntry>,
    pub licenses: Vec<LicenseEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackOutput {
    pub pack_id: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub manifest: ShardsManifest,
}

/// Name of a pack file: `<pack>-<ver>.pack`, or `patch.<ver>.<pkg>.<pack>.obb`.
pub fn pack_file_name(pack_id: &str, version: u32, obb_package: Option<&str>) -> String {
    match obb_package {
        Some(pkg) => format!("patch.{version}.{pkg}.{pack_id}.obb"),
        None => format!("{pack_id}-{version}.pack"),
    }
}

fn file_sha256(path: &Path) -> Result<(String, u64)> {
    let mut f = std::fs::File::open(path).map_err(io_err(path))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(io_err(path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

fn witness_layer(core: &Connection, witness: &str) -> Result<Layer> {
    let mut stmt = core.prepare(
        "SELECT DISTINCT w.canons FROM versification v
         JOIN units u ON u.id = v.unit_id JOIN works w ON w.id = u.work
         WHERE v.witness_id = ?1",
    )?;
    let layers = stmt
        .query_map(params![witness], |r| r.get::<_, String>(0))?
        .map(|c| c.map(|c| layer_of_canons(&c)))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(layers.into_iter().min().unwrap_or(Layer::Orthodox))
}

fn witness_license(core: &Connection, witness: &str) -> Result<LicenseEntry> {
    let (license, attribution): (String, String) = core.query_row(
        "SELECT license, attribution FROM witnesses WHERE id = ?1",
        params![witness],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(LicenseEntry {
        id: witness.to_string(),
        license,
        attribution,
    })
}

/// One file to place in a pack: its source, its name in the pack, and its metadata.
struct Part {
    src: PathBuf,
    name: String,
    kind: &'static str,
    witness: Option<String>,
}

/// Stages `parts` (plus an optional index and LICENSE text), writes `shards.json`, builds
/// the pack, verifies it, and returns its output.
#[allow(clippy::too_many_arguments)]
fn build_pack(
    opts: &PackOptions,
    pack_id: &str,
    depends_on: Vec<String>,
    parts: Vec<Part>,
    build_index_from: bool,
    licenses: Vec<LicenseEntry>,
    license_text: Option<String>,
) -> Result<PackOutput> {
    let stage = opts.out.join(format!(
        ".stage-{pack_id}-{}-{}",
        opts.version,
        std::process::id()
    ));
    if stage.exists() {
        std::fs::remove_dir_all(&stage).map_err(io_err(&stage))?;
    }
    std::fs::create_dir_all(&stage).map_err(io_err(&stage))?;
    let result = stage_and_build(
        opts,
        pack_id,
        depends_on,
        parts,
        build_index_from,
        licenses,
        license_text,
        &stage,
    );
    let _ = std::fs::remove_dir_all(&stage);
    result
}

#[allow(clippy::too_many_arguments)]
fn stage_and_build(
    opts: &PackOptions,
    pack_id: &str,
    depends_on: Vec<String>,
    parts: Vec<Part>,
    build_index_from: bool,
    licenses: Vec<LicenseEntry>,
    license_text: Option<String>,
    stage: &Path,
) -> Result<PackOutput> {
    let mut shards = Vec::new();
    for part in &parts {
        let dest = stage.join(&part.name);
        std::fs::copy(&part.src, &dest).map_err(io_err(&part.src))?;
        shards.push((part.name.clone(), part.kind, part.witness.clone()));
    }
    if build_index_from {
        index::build_index(stage, &stage.join(INDEX_FILE))?;
        shards.push((INDEX_FILE.to_string(), "index", None));
    }
    if let Some(text) = license_text {
        std::fs::write(stage.join(LICENSE_FILE), text).map_err(io_err(stage))?;
    }

    let mut entries = Vec::new();
    for (name, kind, witness) in shards {
        let (sha256, bytes) = file_sha256(&stage.join(&name))?;
        entries.push(ShardEntry {
            file: name,
            kind: kind.to_string(),
            witness,
            schema_version: SHARD_SCHEMA_VERSION,
            sha256,
            bytes,
        });
    }
    entries.sort_by(|a, b| a.file.cmp(&b.file));
    let manifest = ShardsManifest {
        pack_id: pack_id.to_string(),
        version: opts.version,
        schema_version: SHARD_SCHEMA_VERSION,
        depends_on,
        shards: entries,
        licenses,
    };
    let mut text = serde_json::to_string_pretty(&manifest)?;
    text.push('\n');
    std::fs::write(stage.join(SHARDS_MANIFEST), text).map_err(io_err(stage))?;

    let file_name = pack_file_name(pack_id, opts.version, opts.obb_package.as_deref());
    let out = opts.out.join(file_name);
    PackBuilder::new(pack_id, Tier::Content, opts.version)
        .min_core(&opts.min_core)
        .build(stage, &out)?;
    Pack::open(&out)?.verify(&opts.min_core)?;
    let bytes = std::fs::metadata(&out).map_err(io_err(&out))?.len();
    Ok(PackOutput {
        pack_id: pack_id.to_string(),
        path: out,
        bytes,
        manifest,
    })
}

fn part(src: PathBuf, name: &str, kind: &'static str, witness: Option<String>) -> Part {
    Part {
        src,
        name: name.to_string(),
        kind,
        witness,
    }
}

/// Builds every layer pack that has content in `opts.shards`.
pub fn build_packs(opts: &PackOptions) -> Result<Vec<PackOutput>> {
    let core_path = opts.shards.join(CORE_FILE);
    let core = metanoia_db::corpus::open_shard(&core_path)?;
    std::fs::create_dir_all(&opts.out).map_err(io_err(&opts.out))?;

    let mut by_layer: BTreeMap<Layer, Vec<String>> = BTreeMap::new();
    // The main pack always exists: it carries core.db.
    by_layer.entry(Layer::Orthodox).or_default();
    for id in shard_ids(&opts.shards, WITNESS_PREFIX)? {
        let layer = witness_layer(&core, &id)?;
        by_layer.entry(layer).or_default().push(id);
    }

    let mut outputs = Vec::new();
    for (layer, ids) in &by_layer {
        let mut parts = Vec::new();
        let mut licenses = Vec::new();
        let mut depends_on = Vec::new();
        if *layer == Layer::Orthodox {
            parts.push(part(core_path.clone(), CORE_FILE, "core", None));
        } else {
            depends_on.push(Layer::Orthodox.pack_id().to_string());
        }
        for id in ids {
            let src = shard::witness_path(&opts.shards, id);
            parts.push(part(
                src,
                &format!("{WITNESS_PREFIX}{id}.db"),
                "witness",
                Some(id.clone()),
            ));
            licenses.push(witness_license(&core, id)?);
        }
        let has_witnesses = !ids.is_empty();
        outputs.push(build_pack(
            opts,
            layer.pack_id(),
            depends_on,
            parts,
            has_witnesses || *layer == Layer::Orthodox,
            licenses,
            None,
        )?);
    }

    let analysis = opts.shards.join(ANALYSIS_FILE);
    if analysis.is_file() {
        outputs.push(build_pack(
            opts,
            "content-analysis",
            vec![Layer::Orthodox.pack_id().to_string()],
            vec![part(analysis, ANALYSIS_FILE, "analysis", None)],
            false,
            Vec::new(),
            None,
        )?);
    }

    let lexicons = shard_ids(&opts.shards, LEXICON_PREFIX)?;
    if !lexicons.is_empty() {
        let mut parts = Vec::new();
        let mut licenses = Vec::new();
        let mut text = String::new();
        for id in &lexicons {
            let path = shard::lexicon_path(&opts.shards, id);
            let conn = metanoia_db::corpus::open_shard(&path)?;
            text.push_str(&lexicon::license_text(&conn)?);
            text.push('\n');
            let (license, attribution): (String, String) = conn.query_row(
                "SELECT
                   (SELECT value FROM lexicon_meta WHERE key = 'license'),
                   (SELECT value FROM lexicon_meta WHERE key = 'attribution')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            licenses.push(LicenseEntry {
                id: id.clone(),
                license,
                attribution,
            });
            parts.push(part(
                path,
                &format!("{LEXICON_PREFIX}{id}.db"),
                "lexicon",
                Some(id.clone()),
            ));
        }
        outputs.push(build_pack(
            opts,
            "lexicon",
            Vec::new(),
            parts,
            false,
            licenses,
            Some(text),
        )?);
    }
    Ok(outputs)
}

/// Reads `shards.json` back out of a built pack.
pub fn read_shards_manifest(pack: &Path) -> Result<ShardsManifest> {
    let bytes = Pack::open(pack)?.read(SHARDS_MANIFEST)?;
    serde_json::from_slice(&bytes).map_err(ContentError::from)
}
