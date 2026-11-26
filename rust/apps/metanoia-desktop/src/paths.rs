//! Command-line parsing and default file locations. Pure apart from reading env vars.

use std::path::{Path, PathBuf};

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub content_db: Option<PathBuf>,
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
            content_db: None,
            data_dir: None,
            window: (1280, 800),
            control: None,
            screens: None,
        }
    }
}

/// Parses `--content-db PATH`, `--data-dir PATH`, `--window WxH`, `--control PATH`, `--screens DIR`.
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
            "--content-db" => cli.content_db = Some(PathBuf::from(value("--content-db")?)),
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

/// Walks up from each start directory looking for `data/bible.db`.
pub fn find_content_db(starts: &[&Path]) -> Option<PathBuf> {
    starts.iter().find_map(|start| {
        start.ancestors().find_map(|dir| {
            let candidate = dir.join("data").join("bible.db");
            candidate.is_file().then_some(candidate)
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
            "--content-db",
            "/x/bible.db",
            "--data-dir=/y",
            "--window",
            "900x600",
        ])
        .unwrap();
        assert_eq!(cli.content_db, Some(PathBuf::from("/x/bible.db")));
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
        assert!(parse_args(["--content-db"]).is_err());
        assert!(parse_args(["--nope"]).is_err());
    }

    #[test]
    fn finds_repo_db_from_nested_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("bible.db"), b"").unwrap();
        let nested = tmp.path().join("rust/target/debug");
        std::fs::create_dir_all(&nested).unwrap();
        assert_eq!(
            find_content_db(&[nested.as_path()]),
            Some(data.join("bible.db"))
        );
    }

    #[test]
    fn no_db_means_none() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("a/b");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(find_content_db(&[empty.as_path()]).is_none());
    }
}
