//! Pure update planning: which asset to fetch, how to verify it, whether this install may
//! update itself, and what to do at startup. No I/O except `UpdateState` (de)serialisation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex SHA-256 from GitHub's `digest` field (`sha256:<hex>`), when present.
    pub sha256: Option<String>,
}

/// Reads `assets` from a release object. Entries without a name or URL are dropped.
pub fn parse_assets(release: &Value) -> Vec<Asset> {
    let Some(items) = release.get("assets").and_then(Value::as_array) else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?.to_string();
            let url = a.get("browser_download_url")?.as_str()?.to_string();
            let size = a.get("size").and_then(Value::as_u64).unwrap_or(0);
            let sha256 = a
                .get("digest")
                .and_then(Value::as_str)
                .and_then(|d| d.strip_prefix("sha256:"))
                .filter(|h| is_hex_sha256(h))
                .map(str::to_ascii_lowercase);
            Some(Asset {
                name,
                url,
                size,
                sha256,
            })
        })
        .collect()
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Release asset name for a platform (`std::env::consts` OS/ARCH values), as built by release.yml.
pub fn asset_name(tag: &str, os: &str, arch: &str) -> Option<String> {
    if (os, arch) == ("android", "aarch64") {
        return Some(format!("metanoia-android-{tag}.apk"));
    }
    let (plat, ext) = match (os, arch) {
        ("macos", "aarch64") => ("macos-arm64", "zip"),
        ("linux", "x86_64") => ("linux-x64", "tar.gz"),
        ("windows", "x86_64") => ("windows-x64", "zip"),
        _ => return None,
    };
    Some(format!("Metanoia-{tag}-{plat}.{ext}"))
}

pub fn pick_asset<'a>(assets: &'a [Asset], tag: &str, os: &str, arch: &str) -> Option<&'a Asset> {
    let want = asset_name(tag, os, arch)?;
    assets.iter().find(|a| a.name == want)
}

pub const SUMS_NAME: &str = "SHA256SUMS";

pub fn sums_asset(assets: &[Asset]) -> Option<&Asset> {
    assets.iter().find(|a| a.name == SUMS_NAME)
}

/// Parses `sha256sum` output (`<hex>  <name>` or `<hex> *<name>`) into name -> lower-case hex.
pub fn parse_sums(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let (hash, rest) = line.trim().split_once(char::is_whitespace)?;
            let name = rest.trim_start().trim_start_matches('*').trim();
            (is_hex_sha256(hash) && !name.is_empty())
                .then(|| (name.to_string(), hash.to_ascii_lowercase()))
        })
        .collect()
}

/// Where the expected digest for `asset` comes from. `None` means unverifiable: never install.
pub fn expected_digest(asset: &Asset, sums: Option<&HashMap<String, String>>) -> Option<String> {
    asset
        .sha256
        .clone()
        .or_else(|| sums.and_then(|m| m.get(&asset.name).cloned()))
}

/// Downloads must come from GitHub over https; tests pass `allow_local` for a mock server.
pub fn is_trusted_url(url: &str, allow_local: bool) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    if allow_local && matches!(host.as_str(), "127.0.0.1" | "localhost") {
        return true;
    }
    scheme == "https"
        && (host == "github.com"
            || host.ends_with(".github.com")
            || host.ends_with(".githubusercontent.com"))
}

/// What kind of installation this process is running from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallKind {
    /// `<name>.app/Contents/MacOS/<exe>`; `app` is the bundle directory.
    MacBundle { app: PathBuf },
    /// Running out of a cargo target dir: never self-update.
    Dev,
    /// Anything else (Linux/Windows installs, unknown layouts): no self-swap; the banner path applies.
    Unsupported,
}

pub fn classify_exe(exe: &Path, os: &str) -> InstallKind {
    let comps: Vec<String> = exe
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let in_target = comps
        .windows(2)
        .any(|w| w[0] == "target" && matches!(w[1].as_str(), "debug" | "release"))
        || comps
            .windows(3)
            .any(|w| w[0] == "target" && matches!(w[2].as_str(), "debug" | "release"));
    if in_target {
        return InstallKind::Dev;
    }
    if os == "macos" {
        // .../X.app/Contents/MacOS/exe
        let macos_dir = exe.parent();
        let contents = macos_dir.and_then(Path::parent);
        let app = contents.and_then(Path::parent);
        if let (Some(m), Some(c), Some(a)) = (macos_dir, contents, app) {
            if m.file_name().is_some_and(|n| n == "MacOS")
                && c.file_name().is_some_and(|n| n == "Contents")
                && a.extension().is_some_and(|e| e == "app")
            {
                return InstallKind::MacBundle {
                    app: a.to_path_buf(),
                };
            }
        }
    }
    InstallKind::Unsupported
}

/// Persisted updater state (`<updates>/state.json`). Never contains user data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// Verified, extracted and ready to swap in.
    pub staged: Option<String>,
    /// Tags that failed to launch; never installed again.
    pub bad: Vec<String>,
    /// Set by a swap, cleared by the first successful frame.
    pub pending: Option<Pending>,
    /// Version the app was swapped away from (rollback target), for display.
    pub previous: Option<String>,
    pub last_check_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub tag: String,
    /// Starts that did not reach a first frame.
    pub attempts: u32,
}

/// Failed starts of a fresh version before it is rolled back.
pub const MAX_FAILED_STARTS: u32 = 2;

impl UpdateState {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }
}

/// How often the running app re-checks.
pub const CHECK_INTERVAL_MS: i64 = 6 * 60 * 60 * 1000;

pub fn check_due(now_ms: i64, last_ms: i64) -> bool {
    last_ms == 0 || now_ms.saturating_sub(last_ms) >= CHECK_INTERVAL_MS
}

/// What a check result means for this install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Nothing to do (up to date, or this install cannot update).
    Nothing,
    /// The newer release is already staged.
    AlreadyStaged,
    /// Download and stage this release.
    Download,
    /// Skipped, with a log line.
    Skip(&'static str),
}

pub fn plan(
    current: &str,
    release_tag: &str,
    state: &UpdateState,
    kind: &InstallKind,
    auto: bool,
) -> Plan {
    if !crate::is_newer(release_tag, current) {
        return Plan::Nothing;
    }
    match kind {
        InstallKind::Dev => return Plan::Skip("dev build: auto-update disabled"),
        InstallKind::Unsupported => return Plan::Skip("this install layout cannot self-update"),
        InstallKind::MacBundle { .. } => {}
    }
    if !auto {
        return Plan::Skip("automatic updates are off");
    }
    if state.bad.iter().any(|t| t == release_tag) {
        return Plan::Skip("that release failed to launch before");
    }
    if state.staged.as_deref() == Some(release_tag) {
        return Plan::AlreadyStaged;
    }
    Plan::Download
}

/// What to do when the app starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    /// Start normally; `count_attempt` when a fresh version has not yet proven itself.
    Normal { count_attempt: bool },
    /// Swap the staged version in and relaunch.
    ApplyStaged { tag: String },
    /// The fresh version failed to start repeatedly: restore the previous one.
    Rollback { bad_tag: String },
    /// A staged update is obsolete (not newer than what runs, or marked bad): delete it.
    DropStaged,
}

pub fn startup(
    current: &str,
    state: &UpdateState,
    kind: &InstallKind,
    has_previous: bool,
) -> Startup {
    if !matches!(kind, InstallKind::MacBundle { .. }) {
        return Startup::Normal {
            count_attempt: false,
        };
    }
    if let Some(p) = &state.pending {
        if p.tag == current {
            if p.attempts >= MAX_FAILED_STARTS && has_previous {
                return Startup::Rollback {
                    bad_tag: p.tag.clone(),
                };
            }
            return Startup::Normal {
                count_attempt: true,
            };
        }
    }
    if let Some(tag) = &state.staged {
        if crate::is_newer(tag, current) && !state.bad.contains(tag) {
            return Startup::ApplyStaged { tag: tag.clone() };
        }
        return Startup::DropStaged;
    }
    Startup::Normal {
        count_attempt: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> InstallKind {
        InstallKind::MacBundle {
            app: PathBuf::from("/Applications/Metanoia.app"),
        }
    }

    #[test]
    fn parses_asset_digest_and_drops_malformed() {
        let v: Value = serde_json::from_str(
            r#"{"assets":[
              {"name":"a.zip","browser_download_url":"https://github.com/x/a.zip","size":5,
               "digest":"sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"},
              {"name":"b.zip","browser_download_url":"u","digest":"md5:zz"},
              {"name":"c"}]}"#,
        )
        .unwrap();
        let a = parse_assets(&v);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].sha256.as_deref(), Some(&*"a".repeat(64)));
        assert_eq!(a[1].sha256, None);
        assert!(parse_assets(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn asset_names_match_release_workflow() {
        assert_eq!(
            asset_name("2026.12.1", "macos", "aarch64").unwrap(),
            "Metanoia-2026.12.1-macos-arm64.zip"
        );
        assert_eq!(
            asset_name("2026.12.1", "linux", "x86_64").unwrap(),
            "Metanoia-2026.12.1-linux-x64.tar.gz"
        );
        assert_eq!(asset_name("1", "macos", "x86_64"), None);
    }

    #[test]
    fn sums_parse_both_formats_and_fallback_order() {
        let h1 = "1".repeat(64);
        let h2 = "2".repeat(64);
        let m = parse_sums(&format!("{h1}  one.zip\n{h2} *two.zip\nbad line\n"));
        assert_eq!(m["one.zip"], h1);
        assert_eq!(m["two.zip"], h2);
        let mut asset = Asset {
            name: "one.zip".into(),
            url: String::new(),
            size: 0,
            sha256: None,
        };
        assert_eq!(expected_digest(&asset, Some(&m)), Some(h1));
        assert_eq!(expected_digest(&asset, None), None);
        asset.sha256 = Some(h2.clone());
        assert_eq!(expected_digest(&asset, Some(&m)), Some(h2));
    }

    #[test]
    fn only_github_https_is_trusted() {
        assert!(is_trusted_url(
            "https://github.com/a/b/releases/x.zip",
            false
        ));
        assert!(is_trusted_url(
            "https://objects.githubusercontent.com/x",
            false
        ));
        assert!(!is_trusted_url("http://github.com/x", false));
        assert!(!is_trusted_url("https://github.com.evil.com/x", false));
        assert!(!is_trusted_url("https://evil.com/@github.com/x", false));
        assert!(!is_trusted_url("http://127.0.0.1:1/x", false));
        assert!(is_trusted_url("http://127.0.0.1:1/x", true));
    }

    #[test]
    fn classifies_installs() {
        let p = |s: &str| classify_exe(Path::new(s), "macos");
        assert_eq!(
            p("/Applications/Metanoia.app/Contents/MacOS/metanoia"),
            bundle()
        );
        assert_eq!(
            p("/Users/me/repo/rust/target/debug/metanoia"),
            InstallKind::Dev
        );
        assert_eq!(
            p("/r/target/aarch64-apple-darwin/release/metanoia"),
            InstallKind::Dev
        );
        // a bundle built inside a repo's target dir is still a dev build
        assert_eq!(
            p("/r/target/release/Metanoia.app/Contents/MacOS/metanoia"),
            InstallKind::Dev
        );
        assert_eq!(p("/usr/local/bin/metanoia"), InstallKind::Unsupported);
        assert_eq!(
            classify_exe(Path::new("/opt/Metanoia.app/Contents/MacOS/m"), "linux"),
            InstallKind::Unsupported
        );
    }

    #[test]
    fn plan_decisions() {
        let mut st = UpdateState::default();
        let k = bundle();
        assert_eq!(
            plan("2026.11.30", "2026.11.30", &st, &k, true),
            Plan::Nothing
        );
        assert_eq!(
            plan("2026.11.30", "2026.11.29", &st, &k, true),
            Plan::Nothing
        );
        assert_eq!(
            plan("2026.11.30", "2026.12.1", &st, &k, true),
            Plan::Download
        );
        assert!(matches!(
            plan("2026.11.30", "2026.12.1", &st, &k, false),
            Plan::Skip(_)
        ));
        assert!(matches!(
            plan("2026.11.30", "2026.12.1", &st, &InstallKind::Dev, true),
            Plan::Skip(m) if m.contains("dev")
        ));
        st.staged = Some("2026.12.1".into());
        assert_eq!(
            plan("2026.11.30", "2026.12.1", &st, &k, true),
            Plan::AlreadyStaged
        );
        st.bad.push("2026.12.1".into());
        assert!(matches!(
            plan("2026.11.30", "2026.12.1", &st, &k, true),
            Plan::Skip(_)
        ));
    }

    #[test]
    fn startup_decisions() {
        let k = bundle();
        let mut st = UpdateState::default();
        assert_eq!(
            startup("2026.11.30", &st, &k, false),
            Startup::Normal {
                count_attempt: false
            }
        );
        st.staged = Some("2026.12.1".into());
        assert_eq!(
            startup("2026.11.30", &st, &k, false),
            Startup::ApplyStaged {
                tag: "2026.12.1".into()
            }
        );
        // staged is not newer (already running it) -> drop
        assert_eq!(startup("2026.12.1", &st, &k, true), Startup::DropStaged);
        // fresh version still proving itself
        st.pending = Some(Pending {
            tag: "2026.12.1".into(),
            attempts: 1,
        });
        assert_eq!(
            startup("2026.12.1", &st, &k, true),
            Startup::Normal {
                count_attempt: true
            }
        );
        st.pending.as_mut().unwrap().attempts = 2;
        assert_eq!(
            startup("2026.12.1", &st, &k, true),
            Startup::Rollback {
                bad_tag: "2026.12.1".into()
            }
        );
        // no previous to roll back to: keep trying
        assert!(matches!(
            startup("2026.12.1", &st, &k, false),
            Startup::Normal { .. }
        ));
        // dev builds are never touched
        assert_eq!(
            startup("2026.11.30", &st, &InstallKind::Dev, true),
            Startup::Normal {
                count_attempt: false
            }
        );
    }

    #[test]
    fn check_due_every_six_hours() {
        assert!(check_due(1, 0));
        assert!(!check_due(CHECK_INTERVAL_MS - 1 + 5, 5));
        assert!(check_due(CHECK_INTERVAL_MS + 5, 5));
    }

    #[test]
    fn state_round_trips_and_tolerates_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        assert_eq!(UpdateState::load(&path), UpdateState::default());
        let st = UpdateState {
            staged: Some("x".into()),
            bad: vec!["y".into()],
            ..Default::default()
        };
        st.save(&path).unwrap();
        assert_eq!(UpdateState::load(&path), st);
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(UpdateState::load(&path), UpdateState::default());
    }
}
