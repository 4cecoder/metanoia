//! Release checks and issue links for the public repository `4cecoder/metanoia`.
//!
//! `check` asks the GitHub releases API for the newest stable release (or the newest release
//! of any kind when nightly builds are opted in) and reports it only when it is newer than the
//! running version. The request carries a generic User-Agent and nothing about the user.

pub mod fetch;
pub mod plan;
pub mod stage;
pub mod swap;
pub mod updater;

use std::time::Duration;

use serde_json::Value;
use thiserror::Error;

pub const REPO: &str = "4cecoder/metanoia";
/// Public API root. Tests point `check_at` at a local mock instead.
pub const API_BASE: &str = "https://api.github.com";
const ISSUES_NEW: &str = "https://github.com/4cecoder/metanoia/issues/new";
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UpdateError {
    #[error("could not reach GitHub: {0}")]
    Transport(String),
    #[error("GitHub answered with HTTP {0}")]
    Status(u16),
    #[error("unexpected release data: {0}")]
    Parse(String),
}

/// A published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub url: String,
    pub prerelease: bool,
    /// Downloadable files attached to the release (may be empty).
    pub assets: Vec<plan::Asset>,
}

/// Parses one release object (`/releases/latest`).
pub fn parse_release(value: &Value) -> Result<Release, UpdateError> {
    let tag = field(value, "tag_name")?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&tag)
        .to_string();
    let url = field(value, "html_url")?;
    let prerelease = value
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(Release {
        tag,
        name,
        url,
        prerelease,
        assets: plan::parse_assets(value),
    })
}

fn field(value: &Value, key: &str) -> Result<String, UpdateError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| UpdateError::Parse(format!("missing {key}")))
}

/// Parses a release list (`/releases?per_page=1`) and returns its first entry, if any.
pub fn parse_release_list(body: &str) -> Result<Option<Release>, UpdateError> {
    let value: Value = serde_json::from_str(body).map_err(|e| UpdateError::Parse(e.to_string()))?;
    let items = value
        .as_array()
        .ok_or_else(|| UpdateError::Parse("expected a list".to_string()))?;
    items.first().map(parse_release).transpose()
}

/// Core numeric components and whether the tag is a pre-release (`-rc.1`, `-nightly`, ...).
/// Leading `v` is ignored. `None` when the tag has no numeric core.
pub fn parse_version(tag: &str) -> Option<(Vec<u64>, bool)> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    // `2026.11.30-g3a38858` (an app build of the 2026.11.30 tag) carries the commit as build
    // metadata; it is the release itself, not a pre-release of it.
    let t = match t.rsplit_once("-g") {
        Some((core, sha)) if sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit()) => core,
        _ => t,
    };
    let (core, pre) = match t.find(['-', '+']) {
        Some(i) => (&t[..i], true),
        None => (t, false),
    };
    let parts = core
        .split('.')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.is_empty() {
        return None;
    }
    Some((parts, pre))
}

/// True when `candidate` is a strictly newer version than `current`. A pre-release is older
/// than the final release with the same core. Unparseable tags are never newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some((mut a, a_pre)), Some((mut b, b_pre))) =
        (parse_version(candidate), parse_version(current))
    else {
        return false;
    };
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    (a, !a_pre) > (b, !b_pre)
}

/// Returns `release` when it is newer than `current`.
pub fn newer_than(release: Option<Release>, current: &str) -> Option<Release> {
    release.filter(|r| is_newer(&r.tag, current))
}

/// Checks GitHub for an update to `current`. `nightly` also considers pre-releases.
pub fn check(current: &str, nightly: bool) -> Result<Option<Release>, UpdateError> {
    check_at(API_BASE, current, nightly)
}

/// `check` against an explicit API root (used by tests with a local mock).
pub fn check_at(
    api_base: &str,
    current: &str,
    nightly: bool,
) -> Result<Option<Release>, UpdateError> {
    let base = api_base.trim_end_matches('/');
    if nightly {
        let body = get(&format!("{base}/repos/{REPO}/releases?per_page=1"))?;
        return Ok(newer_than(parse_release_list(&body)?, current));
    }
    let body = get(&format!("{base}/repos/{REPO}/releases/latest"))?;
    let value: Value =
        serde_json::from_str(&body).map_err(|e| UpdateError::Parse(e.to_string()))?;
    Ok(newer_than(Some(parse_release(&value)?), current))
}

fn get(url: &str) -> Result<String, UpdateError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .no_proxy()
        .user_agent("metanoia-update-check")
        .build()
        .map_err(|e| UpdateError::Transport(e.to_string()))?;
    let response = client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| UpdateError::Transport(e.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(UpdateError::Status(status.as_u16()));
    }
    response
        .text()
        .map_err(|e| UpdateError::Transport(e.to_string()))
}

/// The latest release, parsed.
fn latest_release() -> Result<Release, String> {
    let body =
        get(&format!("{API_BASE}/repos/{REPO}/releases/latest")).map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    parse_release(&value).map_err(|e| e.to_string())
}

/// Downloads `asset` of `release` into `dir` and verifies its SHA-256 (GitHub's asset digest,
/// else the release's `SHA256SUMS`). Returns the file path. An unverifiable file is refused.
fn download_verified_asset(
    release: &Release,
    asset: &plan::Asset,
    dir: &std::path::Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<std::path::PathBuf, String> {
    let sums = match plan::sums_asset(&release.assets) {
        Some(s) if asset.sha256.is_none() => Some(plan::parse_sums(
            &fetch::get_text(&s.url).map_err(|e| e.to_string())?,
        )),
        _ => None,
    };
    let expected = plan::expected_digest(asset, sums.as_ref())
        .ok_or_else(|| format!("{} has no checksum; refusing to install it", asset.name))?;
    if !plan::is_trusted_url(&asset.url, false) {
        return Err(format!("untrusted download URL: {}", asset.url));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!("{}.part", asset.name));
    fetch::download_verified(
        &asset.url,
        &part,
        &expected,
        fetch::Limits::default(),
        progress,
    )
    .map_err(|e| e.to_string())?;
    let out = dir.join(&asset.name);
    std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Downloads the latest release's Android APK into `dir` (verified). Returns the APK path.
pub fn download_android_apk(
    dir: &std::path::Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<std::path::PathBuf, String> {
    let release = latest_release()?;
    let asset = plan::pick_asset(&release.assets, &release.tag, "android", "aarch64")
        .ok_or_else(|| format!("release {} has no Android APK", release.tag))?
        .clone();
    download_verified_asset(&release, &asset, dir, progress)
}

/// Android asset packs (`main.*.obb` models, `patch.*.obb` content) of the latest release:
/// `(tag, packs)`.
pub fn latest_android_packs() -> Result<(String, Vec<plan::Asset>), String> {
    let release = latest_release()?;
    let packs = android_packs(&release.assets);
    Ok((release.tag, packs))
}

/// The `.obb` assets among `assets`, content packs first.
pub fn android_packs(assets: &[plan::Asset]) -> Vec<plan::Asset> {
    let mut packs: Vec<plan::Asset> = assets
        .iter()
        .filter(|a| {
            a.name.ends_with(".obb")
                && (a.name.starts_with("main.") || a.name.starts_with("patch."))
        })
        .cloned()
        .collect();
    packs.sort_by_key(|a| (a.name.starts_with("main."), a.name.clone()));
    packs
}

/// Downloads the latest release's pack `name` into `dir` (the app's OBB directory), verified.
pub fn download_android_pack(
    name: &str,
    dir: &std::path::Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<std::path::PathBuf, String> {
    let release = latest_release()?;
    let asset = android_packs(&release.assets)
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("release {} has no pack {name}", release.tag))?;
    download_verified_asset(&release, &asset, dir, progress)
}

/// Prefilled "new issue" link. Carries only what the user typed plus the app version and
/// platform; the caller must not add personal data.
pub fn report_issue_url(title: &str, body: &str, app_version: &str, platform: &str) -> String {
    let full_body = format!("{body}\n\n---\nApp version: {app_version}\nPlatform: {platform}");
    format!(
        "{ISSUES_NEW}?title={}&body={}",
        percent_encode(title),
        percent_encode(&full_body)
    )
}

/// RFC 3986 percent-encoding of everything outside the unreserved set.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically_not_lexically() {
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.2", "1.1.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn prerelease_is_older_than_final_of_same_core() {
        assert!(!is_newer("1.0.0-rc.1", "1.0.0"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(is_newer("1.0.1-rc.1", "1.0.0"));
    }

    #[test]
    fn a_build_of_a_tag_is_that_release() {
        assert!(!is_newer("2026.11.30", "2026.11.30-g3a38858"));
        assert!(is_newer("2026.12.01", "2026.11.30-g3a38858"));
        assert!(!is_newer("2026.11.29", "2026.11.30-g3a38858"));
        assert!(!is_newer("1.0.0-rc.1", "1.0.0-g3a38858"));
    }

    #[test]
    fn same_day_patch_reaches_old_clients_once_and_has_a_canonical_apk() {
        let tag = "2026.12.31.5";
        for installed in ["2026.12.13", "2026.12.31-gabf92ed", "2026.12.31-g1f92d97"] {
            assert!(is_newer(tag, installed));
        }
        assert!(!is_newer(tag, "2026.12.31.5-gabcdef0"));
        assert!(!is_newer(tag, "2026.12.31.5"));
        assert!(is_newer("2027.1.1", tag));
        let assets = plan::parse_assets(&serde_json::json!({"assets":[
            {"name":"metanoia-android-2026.12.31-04.apk","browser_download_url":"old"},
            {"name":"metanoia-android-2026.12.31.5.apk","browser_download_url":"new"}
        ]}));
        assert_eq!(
            plan::pick_asset(&assets, tag, "android", "aarch64").map(|a| a.url.as_str()),
            Some("new")
        );
    }

    #[test]
    fn android_packs_are_the_obb_assets_content_first() {
        let a = |n: &str| plan::Asset {
            name: n.into(),
            url: format!("https://github.com/x/{n}"),
            size: 1,
            sha256: None,
        };
        let assets = vec![
            a("main.2026120101.com.bytecats.metanoia.obb"),
            a("metanoia-android-2026.12.01.apk"),
            a("patch.2026120101.com.bytecats.metanoia.lexicon.obb"),
            a("patch.2026120101.com.bytecats.metanoia.content-orthodox.obb"),
            a("SHA256SUMS"),
            a("other.obb"),
        ];
        let names: Vec<_> = android_packs(&assets).into_iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            [
                "patch.2026120101.com.bytecats.metanoia.content-orthodox.obb",
                "patch.2026120101.com.bytecats.metanoia.lexicon.obb",
                "main.2026120101.com.bytecats.metanoia.obb",
            ]
        );
    }

    #[test]
    fn unparseable_tags_are_never_newer() {
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(!is_newer("1.0.0", "dev"));
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn parses_latest_release_object() {
        let v: Value = serde_json::from_str(
            r#"{"tag_name":"v0.2.0","name":"Metanoia 0.2","html_url":"https://github.com/4cecoder/metanoia/releases/tag/v0.2.0","prerelease":false}"#,
        )
        .unwrap();
        let r = parse_release(&v).unwrap();
        assert_eq!(r.tag, "v0.2.0");
        assert_eq!(r.name, "Metanoia 0.2");
        assert!(!r.prerelease);
    }

    #[test]
    fn missing_tag_is_a_parse_error() {
        let v: Value = serde_json::from_str(r#"{"html_url":"x"}"#).unwrap();
        assert!(matches!(parse_release(&v), Err(UpdateError::Parse(_))));
    }

    #[test]
    fn release_list_first_entry_or_none() {
        assert_eq!(parse_release_list("[]").unwrap(), None);
        let one = r#"[{"tag_name":"v9","html_url":"u","prerelease":true}]"#;
        assert!(parse_release_list(one).unwrap().unwrap().prerelease);
    }

    #[test]
    fn newer_than_filters_out_current_and_older() {
        let rel = |tag: &str| Release {
            tag: tag.into(),
            name: tag.into(),
            url: "u".into(),
            prerelease: false,
            assets: vec![],
        };
        assert_eq!(newer_than(Some(rel("0.1.0")), "0.1.0"), None);
        assert_eq!(newer_than(Some(rel("0.2.0")), "0.1.0"), Some(rel("0.2.0")));
    }

    #[test]
    fn issue_url_is_prefilled_and_encoded() {
        let url = report_issue_url("Crash & bug", "line one\nline two", "0.1.0", "macos");
        assert!(url.starts_with(
            "https://github.com/4cecoder/metanoia/issues/new?title=Crash%20%26%20bug&body="
        ));
        assert!(url.contains("line%20one%0Aline%20two"));
        assert!(url.contains("App%20version%3A%200.1.0"));
        assert!(!url.contains(' '));
    }

    #[test]
    fn percent_encode_keeps_unreserved_and_encodes_utf8() {
        assert_eq!(percent_encode("a-b_c.d~E9"), "a-b_c.d~E9");
        assert_eq!(percent_encode("é"), "%C3%A9");
    }
}
