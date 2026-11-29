//! Command-line parsing and default file locations. Pure apart from reading env vars.

use std::path::{Path, PathBuf};

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    /// Directory of content shards (`--content-dir`).
    pub content_dir: Option<PathBuf>,
    /// Legacy single `bible.db` whose notes, highlights and bookmarks are imported once
    /// (`--legacy-db`). Never read for scripture.
    pub legacy_db: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub window: (u32, u32),
    /// Unix socket for the app-control protocol (`--control PATH`).
    pub control: Option<PathBuf>,
    /// Directory for control screenshots (`--screens DIR`).
    pub screens: Option<PathBuf>,
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            content_dir: None,
            legacy_db: None,
            data_dir: None,
            window: (1280, 800),
            control: None,
            screens: None,
        }
    }
}

/// Parses `--content-dir DIR`, `--legacy-db PATH`, `--data-dir PATH`, `--window WxH`, `--control PATH`, `--screens DIR`.
/// Returns a message on bad input.
pub fn parse_args<I, S>(args: I) -> Result<Cli, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cli = Cli::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let arg = arg.as_ref();
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg, None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            match &inline {
                Some(v) => Ok(v.clone()),
                None => it
                    .next()
                    .map(|v| v.as_ref().to_string())
                    .ok_or_else(|| format!("{name} needs a value")),
            }
        };
        match flag {
            "--content-dir" => cli.content_dir = Some(PathBuf::from(value("--content-dir")?)),
            "--legacy-db" => cli.legacy_db = Some(PathBuf::from(value("--legacy-db")?)),
            "--data-dir" => cli.data_dir = Some(PathBuf::from(value("--data-dir")?)),
            "--window" => cli.window = parse_window(&value("--window")?)?,
            "--control" => cli.control = Some(PathBuf::from(value("--control")?)),
            "--screens" => cli.screens = Some(PathBuf::from(value("--screens")?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(cli)
}

/// Parses `WxH` (for example `1280x800`). Both sides must be positive integers.
pub fn parse_window(text: &str) -> Result<(u32, u32), String> {
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("--window expects WxH, got {text:?}"))?;
    let w: u32 = w
        .parse()
        .map_err(|_| format!("bad window width in {text:?}"))?;
    let h: u32 = h
        .parse()
        .map_err(|_| format!("bad window height in {text:?}"))?;
    if w == 0 || h == 0 {
        return Err(format!("window size must be positive, got {text:?}"));
    }
    Ok((w, h))
}

/// True when `dir` holds a shard set (`core.db`).
fn has_core(dir: &Path) -> bool {
    dir.join("core.db").is_file()
}

/// Finds the content shards: `env_dir` (`METANOIA_CONTENT_DIR`), else
/// `<data_dir>/content` (app-support `Metanoia/content`), else a release bundle (`content/`
/// beside the binary or `../Resources/content` in a macOS .app), else `rust/target/content`
/// (or `target/content`) in the repo, searched upwards from each start directory.
pub fn find_content_dir(
    env_dir: Option<&Path>,
    data_dir: &Path,
    starts: &[&Path],
) -> Option<PathBuf> {
    if let Some(dir) = env_dir.filter(|d| has_core(d)) {
        return Some(dir.to_path_buf());
    }
    let app = data_dir.join("content");
    if has_core(&app) {
        return Some(app);
    }
    // Release bundles: `content/` beside the binary, or the macOS bundle's Resources.
    let bundled = starts.iter().find_map(|start| {
        [start.join("content"), start.join("../Resources/content")]
            .into_iter()
            .find(|c| has_core(c))
    });
    if bundled.is_some() {
        return bundled;
    }
    starts.iter().find_map(|start| {
        start.ancestors().find_map(|dir| {
            ["rust/target/content", "target/content"]
                .iter()
                .map(|rel| dir.join(rel))
                .find(|c| has_core(c))
        })
    })
}

/// Platform app-support directory for `Metanoia/` (user.db, settings.json).
pub fn default_data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home
            .unwrap_or_default()
            .join("Library/Application Support/Metanoia");
    }
    if cfg!(target_os = "windows") {
        let base = std::env::var_os("APPDATA").map(PathBuf::from);
        return base.unwrap_or_default().join("Metanoia");
    }
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    xdg.or_else(|| home.map(|h| h.join(".local/share")))
        .unwrap_or_default()
        .join("Metanoia")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn parses_all_flags_and_equals_form() {
        let cli = parse_args([
            "--content-dir",
            "/x/content",
            "--legacy-db=/x/bible.db",
            "--data-dir=/y",
            "--window",
            "900x600",
        ])
        .unwrap();
        assert_eq!(cli.content_dir, Some(PathBuf::from("/x/content")));
        assert_eq!(cli.legacy_db, Some(PathBuf::from("/x/bible.db")));
        assert_eq!(cli.data_dir, Some(PathBuf::from("/y")));
        assert_eq!(cli.window, (900, 600));
    }

    #[test]
    fn defaults_when_no_args() {
        let cli = parse_args(Vec::<String>::new()).unwrap();
        assert_eq!(cli, Cli::default());
        assert_eq!(cli.window, (1280, 800));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_args(["--window", "abc"]).is_err());
        assert!(parse_args(["--window", "0x600"]).is_err());
        assert!(parse_args(["--content-dir"]).is_err());
        assert!(parse_args(["--nope"]).is_err());
    }

    fn shards(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("core.db"), b"").unwrap();
    }

    #[test]
    fn content_dir_discovery_order_is_env_then_app_support_then_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let env = tmp.path().join("env");
        let data = tmp.path().join("data");
        let repo = tmp.path().join("repo/rust/target/content");
        let nested = tmp.path().join("repo/rust/target/debug");
        std::fs::create_dir_all(&nested).unwrap();
        shards(&repo);
        let starts = [nested.as_path()];
        // Only the repo copy exists.
        assert_eq!(find_content_dir(Some(&env), &data, &starts), Some(repo));
        // App support wins over the repo.
        shards(&data.join("content"));
        assert_eq!(
            find_content_dir(Some(&env), &data, &starts),
            Some(data.join("content"))
        );
        // An env dir with shards wins over both.
        shards(&env);
        assert_eq!(find_content_dir(Some(&env), &data, &starts), Some(env));
    }

    #[test]
    fn release_bundles_are_found_next_to_the_executable() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        // Linux/Windows archive: metanoia(.exe) + content/ side by side.
        let flat = tmp.path().join("Metanoia-linux");
        shards(&flat.join("content"));
        assert_eq!(
            find_content_dir(None, &data, &[flat.as_path()]),
            Some(flat.join("content"))
        );
        // macOS bundle: Contents/MacOS/metanoia + Contents/Resources/content.
        let macos = tmp.path().join("Metanoia.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let res = tmp.path().join("Metanoia.app/Contents/Resources/content");
        shards(&res);
        assert_eq!(
            find_content_dir(None, &data, &[macos.as_path()]),
            Some(macos.join("../Resources/content"))
        );
        // App support (user-updated content) still wins over the bundle.
        shards(&data.join("content"));
        assert_eq!(
            find_content_dir(None, &data, &[flat.as_path()]),
            Some(data.join("content"))
        );
    }

    #[test]
    fn no_shards_means_none() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("a/b");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(find_content_dir(None, &tmp.path().join("data"), &[empty.as_path()]).is_none());
    }
}
