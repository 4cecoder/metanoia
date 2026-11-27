//! OBB pack resolution for Android.
//!
//! Finds the highest valid layer packs (`patch.<ver>.<pkg>.<pack_id>.obb`, e.g.
//! `content-orthodox`, `lexicon`) and models pack (`main.<ver>.<pkg>.obb`) in
//! the OBB directory, then extracts content shards (`.db` files) into
//! `files/content/` when a pack is newer than what is already installed.
//!
//! `metanoia_assets::Resolver` only matches `*.pack` names, so the OBB naming is
//! handled here. Selection follows the same rule as the Resolver: for each pack,
//! the highest version that opens, matches its tier/pack_id and meets `min_core`
//! wins, and corrupt or incompatible files are skipped and reported.
//!
//! Models are not hashed at startup (the pack is about 1 GB). They are only
//! opened and checked for manifest, tier and `min_core`. Their file hashes are
//! checked on first use.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use metanoia_assets::{obb_file_name, Pack, Tier};
use serde_json::{json, Map, Value};

/// Subdirectory under `files_dir` where sharded content DBs are extracted.
pub const CONTENT_SUBDIR: &str = "content";
/// Primary content layer pack ID (carries `core.db`, Orthodox witnesses, `index.db`).
pub const ORTHODOX_PACK_ID: &str = "content-orthodox";
/// Lexicon layer pack ID (carries `lexicon-*.db`).
pub const LEXICON_PACK_ID: &str = "lexicon";
/// Required metadata shard inside the `content-orthodox` pack.
pub const CORE_DB_FILE: &str = "core.db";

/// Android OBB name for a layer pack: `patch.<ver>.<pkg>.<pack_id>.obb`.
pub fn layer_obb_file_name(pack_id: &str, version: u32, package: &str) -> String {
    format!("patch.{version}.{package}.{pack_id}.obb")
}

/// Sidecar file inside `files/content/` recording the extracted version of `pack_id`.
pub fn pack_version_file(pack_id: &str) -> String {
    format!(".{pack_id}.version")
}

/// What the caller knows about the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRequest {
    /// `context.obbDir`, where sideloaded or Play-delivered OBBs live.
    pub obb_dir: PathBuf,
    /// `context.filesDir`, where `content/` shards are extracted.
    pub files_dir: PathBuf,
    /// `context.packageName`, used in the OBB file name.
    pub package: String,
    /// Version of the running core, checked against each pack's `min_core`.
    pub core_version: String,
}

/// The outcome of resolution. `None` means that tier is not installed or every candidate was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resolution {
    /// Directory holding extracted, verified content shards (`files/content`).
    pub content_dir: Option<PathBuf>,
    /// Directory holding the chosen models OBB. Models are read in place.
    pub models_dir: Option<PathBuf>,
    /// Accepted version for each content layer pack (`content-orthodox`, `lexicon`, ...).
    pub pack_versions: BTreeMap<String, u32>,
    pub models_version: Option<u32>,
    /// One entry per rejected or failed candidate.
    pub errors: Vec<String>,
}

impl Resolution {
    /// The JSON contract read by `AssetPacks.kt`:
    /// `{content_dir, models_dir, versions: {"content-orthodox", "lexicon", "models", ...}, errors}`.
    pub fn to_json(&self) -> Value {
        let mut versions = Map::new();
        versions.insert(
            ORTHODOX_PACK_ID.to_string(),
            json!(self.pack_versions.get(ORTHODOX_PACK_ID).copied()),
        );
        versions.insert(
            LEXICON_PACK_ID.to_string(),
            json!(self.pack_versions.get(LEXICON_PACK_ID).copied()),
        );
        for (pack_id, ver) in &self.pack_versions {
            if pack_id != ORTHODOX_PACK_ID && pack_id != LEXICON_PACK_ID {
                versions.insert(pack_id.clone(), json!(ver));
            }
        }
        versions.insert("models".to_string(), json!(self.models_version));
        json!({
            "content_dir": self.content_dir.as_deref().map(path_str),
            "models_dir": self.models_dir.as_deref().map(path_str),
            "versions": Value::Object(versions),
            "errors": self.errors,
        })
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Resolves models and all content layer packs. Never fails: problems are listed in `Resolution::errors`.
pub fn resolve(req: &PackRequest) -> Resolution {
    let mut out = Resolution::default();

    let mut errors = Vec::new();
    if let Some((version, _pack)) = choose_models(&req.obb_dir, req, &mut errors) {
        out.models_version = Some(version);
        out.models_dir = Some(req.obb_dir.clone());
    }
    out.errors.extend(errors);

    let mut errors = Vec::new();
    let content_dir = req.files_dir.join(CONTENT_SUBDIR);
    match find_layer_candidates(&req.obb_dir, &req.package) {
        Ok(by_pack) => {
            for (pack_id, candidates) in by_pack {
                for (version, path) in candidates {
                    let pack =
                        match open_checked(&path, Tier::Content, Some(&pack_id), &req.core_version)
                        {
                            Ok(p) => p,
                            Err(e) => {
                                errors.push(format!("{}: {e}", path.display()));
                                continue;
                            }
                        };
                    match ensure_layer_pack(&pack, &pack_id, version, &content_dir) {
                        Ok(()) => {
                            out.pack_versions.insert(pack_id.clone(), version);
                            if pack_id == ORTHODOX_PACK_ID {
                                out.content_dir = Some(content_dir.clone());
                            }
                            break;
                        }
                        Err(e) => {
                            errors.push(format!("{pack_id} v{version}: {e}"));
                        }
                    }
                }
            }
        }
        Err(e) => errors.push(e),
    }
    out.errors.extend(errors);

    out
}

/// Tries models OBB candidates from highest version down.
fn choose_models(
    obb_dir: &Path,
    req: &PackRequest,
    errors: &mut Vec<String>,
) -> Option<(u32, Pack)> {
    let candidates = match find_models_candidates(obb_dir, &req.package) {
        Ok(c) => c,
        Err(e) => {
            errors.push(e);
            return None;
        }
    };
    for (version, path) in candidates {
        match open_checked(&path, Tier::Models, None, &req.core_version) {
            Ok(pack) => return Some((version, pack)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    None
}

/// Lists models OBB files for this package, highest version first. A missing dir is not an error.
fn find_models_candidates(obb_dir: &Path, package: &str) -> Result<Vec<(u32, PathBuf)>, String> {
    let entries = match fs::read_dir(obb_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", obb_dir.display())),
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(version) = parse_models_obb_version(name, package) {
            found.push((version, path));
        }
    }
    found.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    Ok(found)
}

/// Lists content layer OBB files grouped by `pack_id`, highest version first per pack.
fn find_layer_candidates(
    obb_dir: &Path,
    package: &str,
) -> Result<BTreeMap<String, Vec<(u32, PathBuf)>>, String> {
    let entries = match fs::read_dir(obb_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("{}: {e}", obb_dir.display())),
    };
    let mut grouped: BTreeMap<String, Vec<(u32, PathBuf)>> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some((pack_id, version)) = parse_layer_obb_name(name, package) {
            grouped.entry(pack_id).or_default().push((version, path));
        }
    }
    for candidates in grouped.values_mut() {
        candidates.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    }
    Ok(grouped)
}

/// Returns the version when `name` is exactly `main.<ver>.<pkg>.obb`.
fn parse_models_obb_version(name: &str, package: &str) -> Option<u32> {
    let middle = name
        .strip_prefix("main.")?
        .strip_suffix(&format!(".{package}.obb"))?;
    let version: u32 = middle.parse().ok()?;
    (obb_file_name(Tier::Models, version, package) == name).then_some(version)
}

/// Parses `patch.<ver>.<pkg>.<pack_id>.obb` (or legacy `patch.<ver>.<pkg>.obb` as `content-orthodox`).
fn parse_layer_obb_name(name: &str, package: &str) -> Option<(String, u32)> {
    let body = name.strip_prefix("patch.")?.strip_suffix(".obb")?;
    let (ver_str, rest) = body.split_once('.')?;
    let version: u32 = ver_str.parse().ok()?;
    if version.to_string() != ver_str {
        return None;
    }
    if rest == package {
        return (obb_file_name(Tier::Content, version, package) == name)
            .then_some((ORTHODOX_PACK_ID.to_string(), version));
    }
    let pack_id = rest.strip_prefix(&format!("{package}."))?;
    let valid_id = !pack_id.is_empty()
        && pack_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !valid_id {
        return None;
    }
    (layer_obb_file_name(pack_id, version, package) == name)
        .then_some((pack_id.to_string(), version))
}

fn open_checked(
    path: &Path,
    tier: Tier,
    expected_pack_id: Option<&str>,
    core_version: &str,
) -> Result<Pack, String> {
    let pack = Pack::open(path).map_err(|e| e.to_string())?;
    if pack.manifest().tier != tier {
        return Err(format!("wrong tier: {}", pack.manifest().tier.as_str()));
    }
    if let Some(expected) = expected_pack_id {
        if pack.manifest().pack_id != expected {
            return Err(format!(
                "wrong pack_id: expected {expected}, got {}",
                pack.manifest().pack_id
            ));
        }
    }
    check_min_core(&pack.manifest().min_core, core_version)?;
    Ok(pack)
}

fn check_min_core(min_core: &str, core_version: &str) -> Result<(), String> {
    let required =
        parse_triple(min_core).ok_or_else(|| format!("invalid min_core {min_core:?}"))?;
    let current = parse_triple(core_version)
        .ok_or_else(|| format!("invalid core version {core_version:?}"))?;
    if current < required {
        return Err(format!(
            "pack requires core >= {min_core}, running {core_version}"
        ));
    }
    Ok(())
}

fn parse_triple(s: &str) -> Option<(u64, u64, u64)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((major, minor, patch))
}

/// Extracts all `.db` shards from `pack` into `content_dir` when any shard is
/// missing or the pack is newer than the recorded sidecar version.
fn ensure_layer_pack(
    pack: &Pack,
    pack_id: &str,
    version: u32,
    content_dir: &Path,
) -> Result<(), String> {
    let shard_entries: Vec<&str> = pack
        .manifest()
        .files
        .iter()
        .map(|f| f.path.as_str())
        .filter(|p| p.ends_with(".db") && !p.contains('/'))
        .collect();
    if shard_entries.is_empty() {
        return Err("pack contains no .db shards".to_string());
    }
    if pack_id == ORTHODOX_PACK_ID && !shard_entries.contains(&CORE_DB_FILE) {
        return Err(format!("missing {CORE_DB_FILE}"));
    }

    let marker = content_dir.join(pack_version_file(pack_id));
    let installed = fs::read_to_string(&marker)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    let all_present = shard_entries
        .iter()
        .all(|name| content_dir.join(name).is_file());
    if all_present && installed.is_some_and(|v| v >= version) {
        return Ok(());
    }

    fs::create_dir_all(content_dir).map_err(|e| format!("{}: {e}", content_dir.display()))?;
    for entry in &shard_entries {
        let dest = content_dir.join(entry);
        // extract_to checks the entry's sha256 and renames into place, so a bad pack leaves old shards alone.
        pack.extract_to(entry, &dest).map_err(|e| e.to_string())?;
    }
    fs::write(&marker, version.to_string()).map_err(|e| format!("{}: {e}", marker.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use metanoia_assets::PackBuilder;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PKG: &str = "com.example.metanoia";

    fn write_layer_pack(
        root: &Path,
        obb: &Path,
        pack_id: &str,
        version: u32,
        min_core: &str,
        files: &[(&str, &[u8])],
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let src = root.join(format!("src-{pack_id}-{version}-{min_core}"));
        fs::create_dir_all(&src)?;
        for (name, bytes) in files {
            fs::write(src.join(name), bytes)?;
        }
        fs::create_dir_all(obb)?;
        let out = obb.join(layer_obb_file_name(pack_id, version, PKG));
        PackBuilder::new(pack_id, Tier::Content, version)
            .min_core(min_core)
            .build(&src, &out)?;
        Ok(out)
    }

    fn write_models_pack(
        root: &Path,
        obb: &Path,
        version: u32,
        min_core: &str,
        files: &[(&str, &[u8])],
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let src = root.join(format!("src-models-{version}-{min_core}"));
        fs::create_dir_all(&src)?;
        for (name, bytes) in files {
            fs::write(src.join(name), bytes)?;
        }
        fs::create_dir_all(obb)?;
        let out = obb.join(obb_file_name(Tier::Models, version, PKG));
        PackBuilder::new("models", Tier::Models, version)
            .min_core(min_core)
            .build(&src, &out)?;
        Ok(out)
    }

    fn request(obb: &Path, files: &Path) -> PackRequest {
        PackRequest {
            obb_dir: obb.to_path_buf(),
            files_dir: files.to_path_buf(),
            package: PKG.to_string(),
            core_version: "0.1.0".to_string(),
        }
    }

    #[test]
    fn obb_names_round_trip_and_reject_lookalikes() {
        assert_eq!(
            parse_layer_obb_name("patch.3.com.a.content-orthodox.obb", "com.a"),
            Some(("content-orthodox".to_string(), 3))
        );
        assert_eq!(
            parse_layer_obb_name("patch.2.com.a.lexicon.obb", "com.a"),
            Some(("lexicon".to_string(), 2))
        );
        assert_eq!(
            parse_layer_obb_name("patch.3.com.a.obb", "com.a"),
            Some(("content-orthodox".to_string(), 3))
        );
        assert_eq!(
            parse_models_obb_version("main.9.com.a.obb", "com.a"),
            Some(9)
        );

        // Wrong tier prefix, wrong package, leading zero, bad pack_id, and trailing junk all fail.
        assert_eq!(
            parse_layer_obb_name("main.3.com.a.content-orthodox.obb", "com.a"),
            None
        );
        assert_eq!(
            parse_layer_obb_name("patch.3.com.b.content-orthodox.obb", "com.a"),
            None
        );
        assert_eq!(
            parse_layer_obb_name("patch.03.com.a.content-orthodox.obb", "com.a"),
            None
        );
        assert_eq!(
            parse_layer_obb_name("patch.3.com.a.content-orthodox.obb.part", "com.a"),
            None
        );
        assert_eq!(
            parse_layer_obb_name("patch.3.com.a.BAD_ID.obb", "com.a"),
            None
        );
        assert_eq!(parse_models_obb_version("patch.9.com.a.obb", "com.a"), None);
    }

    #[test]
    fn min_core_compares_semver_triples() -> Result<(), String> {
        assert!(check_min_core("0.1.0", "0.1.0").is_ok());
        assert!(check_min_core("0.2.0", "0.1.9").is_err());
        assert!(check_min_core("1.0", "1.0.0").is_err());
        assert!(check_min_core("0.1.0", "x").is_err());
        Ok(())
    }

    #[test]
    fn missing_obb_dir_resolves_to_nothing_without_errors() -> TestResult {
        let root = tempfile::tempdir()?;
        let r = resolve(&request(
            &root.path().join("nope"),
            &root.path().join("files"),
        ));
        assert_eq!(r, Resolution::default());
        Ok(())
    }

    #[test]
    fn resolves_layer_packs_and_models_into_files_content() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            2,
            "0.1.0",
            &[
                (CORE_DB_FILE, b"core-v2"),
                ("witness-eng-web.db", b"web-v2"),
                ("index.db", b"idx-v2"),
                ("shards.json", b"{}"),
            ],
        )?;
        write_layer_pack(
            root.path(),
            &obb,
            LEXICON_PACK_ID,
            1,
            "0.1.0",
            &[
                ("lexicon-strongs-greek.db", b"lex-v1"),
                ("LICENSE.txt", b"CC-BY-SA"),
                ("shards.json", b"{}"),
            ],
        )?;
        write_models_pack(root.path(), &obb, 5, "0.1.0", &[("talker.gguf", b"gguf")])?;

        let r = resolve(&request(&obb, &files));
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.pack_versions.get(ORTHODOX_PACK_ID), Some(&2));
        assert_eq!(r.pack_versions.get(LEXICON_PACK_ID), Some(&1));
        assert_eq!(r.models_version, Some(5));
        assert_eq!(r.models_dir.as_deref(), Some(obb.as_path()));

        let content_dir = r.content_dir.ok_or("content_dir missing")?;
        assert_eq!(content_dir, files.join(CONTENT_SUBDIR));
        assert_eq!(fs::read(content_dir.join(CORE_DB_FILE))?, b"core-v2");
        assert_eq!(fs::read(content_dir.join("witness-eng-web.db"))?, b"web-v2");
        assert_eq!(fs::read(content_dir.join("index.db"))?, b"idx-v2");
        assert_eq!(
            fs::read(content_dir.join("lexicon-strongs-greek.db"))?,
            b"lex-v1"
        );
        assert_eq!(
            fs::read_to_string(content_dir.join(pack_version_file(ORTHODOX_PACK_ID)))?,
            "2"
        );
        assert_eq!(
            fs::read_to_string(content_dir.join(pack_version_file(LEXICON_PACK_ID)))?,
            "1"
        );
        Ok(())
    }

    #[test]
    fn same_version_is_not_re_extracted() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            1,
            "0.1.0",
            &[(CORE_DB_FILE, b"orig")],
        )?;
        let first = resolve(&request(&obb, &files));
        let content_dir = first.content_dir.ok_or("no content_dir")?;
        let core_db = content_dir.join(CORE_DB_FILE);
        fs::write(&core_db, b"edited")?;
        let second = resolve(&request(&obb, &files));
        assert_eq!(second.content_dir.as_deref(), Some(content_dir.as_path()));
        assert_eq!(fs::read(&core_db)?, b"edited");
        Ok(())
    }

    #[test]
    fn newer_layer_pack_replaces_extracted_shards() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            1,
            "0.1.0",
            &[(CORE_DB_FILE, b"v1")],
        )?;
        resolve(&request(&obb, &files));
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            2,
            "0.1.0",
            &[(CORE_DB_FILE, b"v2")],
        )?;
        let r = resolve(&request(&obb, &files));
        let content_dir = r.content_dir.ok_or("no content_dir")?;
        assert_eq!(fs::read(content_dir.join(CORE_DB_FILE))?, b"v2");
        assert_eq!(r.pack_versions.get(ORTHODOX_PACK_ID), Some(&2));
        Ok(())
    }

    #[test]
    fn falls_back_to_older_valid_pack_and_reports_the_bad_one() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            1,
            "0.1.0",
            &[(CORE_DB_FILE, b"good")],
        )?;
        // Too new for this core: must be skipped, not chosen.
        write_layer_pack(
            root.path(),
            &obb,
            ORTHODOX_PACK_ID,
            3,
            "9.0.0",
            &[(CORE_DB_FILE, b"new")],
        )?;
        let r = resolve(&request(&obb, &files));
        assert_eq!(r.pack_versions.get(ORTHODOX_PACK_ID), Some(&1));
        let content_dir = r.content_dir.ok_or("no content_dir")?;
        assert_eq!(fs::read(content_dir.join(CORE_DB_FILE))?, b"good");
        assert_eq!(r.errors.len(), 1);
        assert!(
            r.errors[0].contains("requires core >= 9.0.0"),
            "{:?}",
            r.errors
        );
        Ok(())
    }

    #[test]
    fn corrupt_pack_is_reported_not_fatal() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        fs::create_dir_all(&obb)?;
        fs::write(
            obb.join(layer_obb_file_name(ORTHODOX_PACK_ID, 4, PKG)),
            b"not a zip",
        )?;
        let r = resolve(&request(&obb, &root.path().join("files")));
        assert_eq!(r.content_dir, None);
        assert!(r.pack_versions.is_empty());
        assert_eq!(r.errors.len(), 1);
        Ok(())
    }

    #[test]
    fn wrong_tier_and_wrong_pack_id_are_rejected() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        fs::create_dir_all(&obb)?;
        write_models_pack(root.path(), &obb, 7, "0.1.0", &[("m.gguf", b"x")])?;
        fs::rename(
            obb.join(obb_file_name(Tier::Models, 7, PKG)),
            obb.join(layer_obb_file_name(ORTHODOX_PACK_ID, 7, PKG)),
        )?;
        // A lexicon pack renamed as content-orthodox must fail pack_id check.
        write_layer_pack(
            root.path(),
            &obb,
            LEXICON_PACK_ID,
            2,
            "0.1.0",
            &[("lexicon-strongs-greek.db", b"lex")],
        )?;
        fs::rename(
            obb.join(layer_obb_file_name(LEXICON_PACK_ID, 2, PKG)),
            obb.join(layer_obb_file_name(ORTHODOX_PACK_ID, 2, PKG)),
        )?;
        let r = resolve(&request(&obb, &files));
        assert_eq!(r.content_dir, None);
        assert_eq!(r.models_version, None);
        assert!(
            r.errors.iter().any(|e| e.contains("wrong tier")),
            "{:?}",
            r.errors
        );
        assert!(
            r.errors.iter().any(|e| e.contains("wrong pack_id")),
            "{:?}",
            r.errors
        );
        Ok(())
    }

    #[test]
    fn resolution_json_contract() {
        let mut pack_versions = BTreeMap::new();
        pack_versions.insert(ORTHODOX_PACK_ID.to_string(), 2);
        pack_versions.insert(LEXICON_PACK_ID.to_string(), 1);
        let r = Resolution {
            content_dir: Some(PathBuf::from("/files/content")),
            models_dir: None,
            pack_versions,
            models_version: None,
            errors: vec!["x".into()],
        };
        assert_eq!(
            r.to_json(),
            json!({
                "content_dir": "/files/content",
                "models_dir": null,
                "versions": {
                    "content-orthodox": 2,
                    "lexicon": 1,
                    "models": null,
                },
                "errors": ["x"],
            })
        );
    }
}
