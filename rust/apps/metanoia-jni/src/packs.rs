//! OBB pack resolution for Android.
//!
//! Finds the highest valid `patch.<ver>.<pkg>.obb` (content) and
//! `main.<ver>.<pkg>.obb` (models) in the OBB directory, then extracts the
//! content DB into the app files dir when the pack is newer than what is there.
//!
//! `metanoia_assets::Resolver` only matches `*.pack` names, so the OBB naming is
//! handled here with `obb_file_name`. Selection follows the same rule as the
//! Resolver: the highest version that opens, matches its tier and meets
//! `min_core` wins, and corrupt or incompatible files are skipped and reported.
//!
//! Models are not hashed at startup (the pack is about 1 GB). They are only
//! opened and checked for manifest, tier and `min_core`. Their file hashes are
//! checked on first use.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use metanoia_assets::{obb_file_name, Pack, Tier};
use serde_json::{json, Value};

/// Entry inside the content pack that holds the SQLite content DB.
pub const CONTENT_DB_ENTRY: &str = "bible.db";
/// Name of the extracted content DB inside the files dir.
pub const CONTENT_DB_FILE: &str = "content.db";
/// Sidecar that records which pack version was extracted.
pub const CONTENT_VERSION_FILE: &str = "content.version";

/// What the caller knows about the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRequest {
    /// `context.obbDir`, where sideloaded or Play-delivered OBBs live.
    pub obb_dir: PathBuf,
    /// `context.filesDir`, where the content DB is extracted.
    pub files_dir: PathBuf,
    /// `context.packageName`, used in the OBB file name.
    pub package: String,
    /// Version of the running core, checked against each pack's `min_core`.
    pub core_version: String,
}

/// The outcome of resolution. `None` means that tier is not installed or every candidate was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resolution {
    /// Extracted, verified content DB ready to open read-only.
    pub content_db: Option<PathBuf>,
    /// Directory holding the chosen models OBB. Models are read in place.
    pub models_dir: Option<PathBuf>,
    pub content_version: Option<u32>,
    pub models_version: Option<u32>,
    /// One entry per rejected or failed candidate.
    pub errors: Vec<String>,
}

impl Resolution {
    /// The JSON contract read by `AssetPacks.kt`:
    /// `{content_db, models_dir, versions: {content, models}, errors}`.
    pub fn to_json(&self) -> Value {
        json!({
            "content_db": self.content_db.as_deref().map(path_str),
            "models_dir": self.models_dir.as_deref().map(path_str),
            "versions": {
                "content": self.content_version,
                "models": self.models_version,
            },
            "errors": self.errors,
        })
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Resolves both tiers. Never fails: problems are listed in `Resolution::errors`.
pub fn resolve(req: &PackRequest) -> Resolution {
    let mut out = Resolution::default();

    let mut errors = Vec::new();
    if let Some((version, _pack)) = choose(&req.obb_dir, Tier::Models, req, &mut errors) {
        out.models_version = Some(version);
        out.models_dir = Some(req.obb_dir.clone());
    }
    out.errors.extend(errors);

    let mut errors = Vec::new();
    if let Some((version, pack)) = choose(&req.obb_dir, Tier::Content, req, &mut errors) {
        match ensure_content_db(&pack, version, &req.files_dir) {
            Ok(db) => {
                out.content_version = Some(version);
                out.content_db = Some(db);
            }
            Err(e) => errors.push(format!("content pack v{version}: {e}")),
        }
    }
    out.errors.extend(errors);

    out
}

/// Tries candidates from highest version down. Returns the first that opens and passes checks.
fn choose(
    obb_dir: &Path,
    tier: Tier,
    req: &PackRequest,
    errors: &mut Vec<String>,
) -> Option<(u32, Pack)> {
    let candidates = match find_candidates(obb_dir, tier, &req.package) {
        Ok(c) => c,
        Err(e) => {
            errors.push(e);
            return None;
        }
    };
    for (version, path) in candidates {
        match open_checked(&path, tier, &req.core_version) {
            Ok(pack) => return Some((version, pack)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    None
}

/// Lists OBB files for this tier and package, highest version first. A missing dir is not an error.
fn find_candidates(
    obb_dir: &Path,
    tier: Tier,
    package: &str,
) -> Result<Vec<(u32, PathBuf)>, String> {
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
        if let Some(version) = parse_obb_version(name, tier, package) {
            found.push((version, path));
        }
    }
    found.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    Ok(found)
}

/// Returns the version when `name` is exactly the OBB name for `tier`, `package` and that version.
fn parse_obb_version(name: &str, tier: Tier, package: &str) -> Option<u32> {
    let prefix = match tier {
        Tier::Models => "main.",
        Tier::Content => "patch.",
    };
    let middle = name
        .strip_prefix(prefix)?
        .strip_suffix(&format!(".{package}.obb"))?;
    let version: u32 = middle.parse().ok()?;
    (obb_file_name(tier, version, package) == name).then_some(version)
}

fn open_checked(path: &Path, tier: Tier, core_version: &str) -> Result<Pack, String> {
    let pack = Pack::open(path).map_err(|e| e.to_string())?;
    if pack.manifest().tier != tier {
        return Err(format!("wrong tier: {}", pack.manifest().tier.as_str()));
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

/// Makes sure `files_dir/content.db` matches `version`, extracting only when the
/// file is missing or the pack is newer than the recorded version.
fn ensure_content_db(pack: &Pack, version: u32, files_dir: &Path) -> Result<PathBuf, String> {
    let db = files_dir.join(CONTENT_DB_FILE);
    let marker = files_dir.join(CONTENT_VERSION_FILE);
    let installed = fs::read_to_string(&marker)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());
    if db.is_file() && installed.is_some_and(|v| v >= version) {
        return Ok(db);
    }
    fs::create_dir_all(files_dir).map_err(|e| format!("{}: {e}", files_dir.display()))?;
    // extract_to checks the entry's sha256 and renames into place, so a bad pack leaves the old DB alone.
    pack.extract_to(CONTENT_DB_ENTRY, &db)
        .map_err(|e| e.to_string())?;
    fs::write(&marker, version.to_string()).map_err(|e| format!("{}: {e}", marker.display()))?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use metanoia_assets::PackBuilder;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PKG: &str = "com.example.metanoia";

    /// Builds `<obb>/<obb_file_name>` from `files` (name, bytes).
    fn write_pack(
        root: &Path,
        obb: &Path,
        tier: Tier,
        version: u32,
        min_core: &str,
        files: &[(&str, &[u8])],
    ) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let src = root.join(format!("src-{tier:?}-{version}-{min_core}"));
        fs::create_dir_all(&src)?;
        for (name, bytes) in files {
            fs::write(src.join(name), bytes)?;
        }
        fs::create_dir_all(obb)?;
        let out = obb.join(obb_file_name(tier, version, PKG));
        PackBuilder::new("test", tier, version)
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
            parse_obb_version("patch.3.com.a.obb", Tier::Content, "com.a"),
            Some(3)
        );
        assert_eq!(
            parse_obb_version("main.9.com.a.obb", Tier::Models, "com.a"),
            Some(9)
        );
        // Wrong tier prefix, wrong package, leading zero, and trailing junk all fail.
        assert_eq!(
            parse_obb_version("main.3.com.a.obb", Tier::Content, "com.a"),
            None
        );
        assert_eq!(
            parse_obb_version("patch.3.com.b.obb", Tier::Content, "com.a"),
            None
        );
        assert_eq!(
            parse_obb_version("patch.03.com.a.obb", Tier::Content, "com.a"),
            None
        );
        assert_eq!(
            parse_obb_version("patch.3.com.a.obb.part", Tier::Content, "com.a"),
            None
        );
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
    fn resolves_both_tiers_and_extracts_content_db() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            2,
            "0.1.0",
            &[(CONTENT_DB_ENTRY, b"DBv2")],
        )?;
        write_pack(
            root.path(),
            &obb,
            Tier::Models,
            5,
            "0.1.0",
            &[("talker.gguf", b"gguf")],
        )?;

        let r = resolve(&request(&obb, &files));
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.content_version, Some(2));
        assert_eq!(r.models_version, Some(5));
        assert_eq!(r.models_dir.as_deref(), Some(obb.as_path()));
        let db = r.content_db.ok_or("content_db missing")?;
        assert_eq!(fs::read(&db)?, b"DBv2");
        assert_eq!(fs::read_to_string(files.join(CONTENT_VERSION_FILE))?, "2");
        Ok(())
    }

    #[test]
    fn same_version_is_not_re_extracted() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            1,
            "0.1.0",
            &[(CONTENT_DB_ENTRY, b"orig")],
        )?;
        let first = resolve(&request(&obb, &files));
        let db = first.content_db.ok_or("no db")?;
        // Simulate user-side changes to the extracted DB. A second resolve must leave them alone.
        fs::write(&db, b"edited")?;
        let second = resolve(&request(&obb, &files));
        assert_eq!(second.content_db.as_deref(), Some(db.as_path()));
        assert_eq!(fs::read(&db)?, b"edited");
        Ok(())
    }

    #[test]
    fn newer_content_pack_replaces_extracted_db() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            1,
            "0.1.0",
            &[(CONTENT_DB_ENTRY, b"v1")],
        )?;
        resolve(&request(&obb, &files));
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            2,
            "0.1.0",
            &[(CONTENT_DB_ENTRY, b"v2")],
        )?;
        let r = resolve(&request(&obb, &files));
        let db = r.content_db.ok_or("no db")?;
        assert_eq!(fs::read(db)?, b"v2");
        assert_eq!(r.content_version, Some(2));
        Ok(())
    }

    #[test]
    fn falls_back_to_older_valid_pack_and_reports_the_bad_one() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            1,
            "0.1.0",
            &[(CONTENT_DB_ENTRY, b"good")],
        )?;
        // Too new for this core: must be skipped, not chosen.
        write_pack(
            root.path(),
            &obb,
            Tier::Content,
            3,
            "9.0.0",
            &[(CONTENT_DB_ENTRY, b"new")],
        )?;
        let r = resolve(&request(&obb, &files));
        assert_eq!(r.content_version, Some(1));
        assert_eq!(fs::read(r.content_db.ok_or("no db")?)?, b"good");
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
        fs::write(obb.join(obb_file_name(Tier::Content, 4, PKG)), b"not a zip")?;
        let r = resolve(&request(&obb, &root.path().join("files")));
        assert_eq!(r.content_db, None);
        assert_eq!(r.content_version, None);
        assert_eq!(r.errors.len(), 1);
        Ok(())
    }

    #[test]
    fn other_package_and_wrong_tier_are_ignored() -> TestResult {
        let root = tempfile::tempdir()?;
        let obb = root.path().join("obb");
        let files = root.path().join("files");
        fs::create_dir_all(&obb)?;
        // A models pack named like a content OBB, and a pack for a different package.
        write_pack(
            root.path(),
            &obb,
            Tier::Models,
            7,
            "0.1.0",
            &[("m.gguf", b"x")],
        )?;
        fs::rename(
            obb.join(obb_file_name(Tier::Models, 7, PKG)),
            obb.join(obb_file_name(Tier::Content, 7, PKG)),
        )?;
        let r = resolve(&request(&obb, &files));
        assert_eq!(r.content_db, None);
        assert_eq!(r.models_version, None);
        assert!(
            r.errors.iter().any(|e| e.contains("wrong tier")),
            "{:?}",
            r.errors
        );
        Ok(())
    }

    #[test]
    fn resolution_json_contract() {
        let r = Resolution {
            content_db: Some(PathBuf::from("/files/content.db")),
            models_dir: None,
            content_version: Some(2),
            models_version: None,
            errors: vec!["x".into()],
        };
        assert_eq!(
            r.to_json(),
            json!({
                "content_db": "/files/content.db",
                "models_dir": null,
                "versions": {"content": 2, "models": null},
                "errors": ["x"],
            })
        );
    }
}
