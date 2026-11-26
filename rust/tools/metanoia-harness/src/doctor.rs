//! `mh doctor`: toolchain, Android, model, data and disk checks. Every check is
//! a pure function over an [`Env`], so tests inject a fake environment.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const TALKER_GGUF: &str = "qwen-talker-0.6b-base-Q8_0.gguf";
pub const TOKENIZER_GGUF: &str = "qwen-tokenizer-12hz-Q8_0.gguf";
pub const ANDROID_TARGET: &str = "aarch64-linux-android";

/// Below this, `target/` is at risk of failing a build.
const DISK_FAIL_KIB: u64 = 2 * 1024 * 1024;
/// Below this, warn that a few builds will fill the disk.
const DISK_WARN_KIB: u64 = 10 * 1024 * 1024;

/// Everything the checks can observe about the machine.
pub trait Env {
    fn var(&self, key: &str) -> Option<String>;
    /// Trimmed stdout of a successful command, `None` if it failed or is missing.
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
    fn which(&self, name: &str) -> Option<PathBuf>;
    /// Size in bytes of a regular file (symlinks followed).
    fn file_size(&self, path: &Path) -> Option<u64>;
    /// Entry names of a directory, empty if missing.
    fn list_dir(&self, path: &Path) -> Vec<String>;
    fn free_kib(&self, path: &Path) -> Option<u64>;
}

/// The real machine.
#[derive(Debug, Default)]
pub struct RealEnv;

impl Env for RealEnv {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }

    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program).args(args).output().ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if stdout.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return (!stderr.is_empty()).then_some(stderr);
        }
        Some(stdout)
    }

    fn which(&self, name: &str) -> Option<PathBuf> {
        let path = self.var("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        let meta = std::fs::metadata(path).ok()?;
        meta.is_file().then_some(meta.len())
    }

    fn list_dir(&self, path: &Path) -> Vec<String> {
        std::fs::read_dir(path)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn free_kib(&self, path: &Path) -> Option<u64> {
        let text = self.run("df", &["-Pk", &path.to_string_lossy()])?;
        // Header line, then: filesystem blocks used available capacity mount.
        text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub verdict: Verdict,
    pub detail: String,
    pub fix: Option<String>,
}

impl Check {
    fn ok(name: &str, detail: impl Into<String>) -> Self {
        Check {
            name: name.into(),
            verdict: Verdict::Ok,
            detail: detail.into(),
            fix: None,
        }
    }

    fn warn(name: &str, detail: impl Into<String>, fix: &str) -> Self {
        Check {
            name: name.into(),
            verdict: Verdict::Warn,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }

    fn fail(name: &str, detail: impl Into<String>, fix: &str) -> Self {
        Check {
            name: name.into(),
            verdict: Verdict::Fail,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("").trim()
}

/// rustc, cargo (must come from rustup to cross-compile), Android target.
pub fn check_rust(env: &dyn Env, home: &Path) -> Vec<Check> {
    let mut checks = Vec::new();
    match env.run("rustc", &["--version"]) {
        Some(v) => checks.push(Check::ok("rustc", first_line(&v))),
        None => checks.push(Check::fail(
            "rustc",
            "not found",
            "install rustup: https://rustup.rs",
        )),
    }
    match env.run("cargo", &["--version"]) {
        Some(v) => checks.push(Check::ok("cargo", first_line(&v))),
        None => checks.push(Check::fail(
            "cargo",
            "not found",
            "install rustup: https://rustup.rs",
        )),
    }
    let rustup_cargo = home.join(".cargo/bin");
    match env.which("rustup") {
        Some(path) => checks.push(Check::ok("rustup", path.display().to_string())),
        None => checks.push(Check::fail(
            "rustup",
            "not found; Homebrew cargo cannot cross-compile to Android",
            "install rustup (https://rustup.rs) and put ~/.cargo/bin first in PATH",
        )),
    }
    if let Some(cargo) = env.which("cargo") {
        if !cargo.starts_with(&rustup_cargo) {
            checks.push(Check::warn(
                "cargo source",
                format!("{} is not under ~/.cargo/bin", cargo.display()),
                "put ~/.cargo/bin before /opt/homebrew/bin in PATH",
            ));
        }
    }
    match env.run("rustup", &["target", "list", "--installed"]) {
        Some(list) if list.lines().any(|l| l.trim() == ANDROID_TARGET) => {
            checks.push(Check::ok("android target", ANDROID_TARGET));
        }
        Some(_) => checks.push(Check::warn(
            "android target",
            format!("{ANDROID_TARGET} not installed"),
            &format!("rustup target add {ANDROID_TARGET}"),
        )),
        None => {}
    }
    checks
}

/// Parses dotted numeric versions and picks the largest (`29.0.13113456` over `9.0.1`).
pub fn newest_ndk(names: &[String]) -> Option<String> {
    names
        .iter()
        .filter_map(|name| {
            let parts: Option<Vec<u64>> = name.split('.').map(|p| p.parse().ok()).collect();
            parts.map(|v| (v, name.clone()))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, name)| name)
}

/// cargo-ndk, the newest Android NDK under the SDK, adb.
pub fn check_android(env: &dyn Env, home: &Path) -> Vec<Check> {
    let mut checks = Vec::new();
    match env.which("cargo-ndk") {
        Some(_) => checks.push(Check::ok("cargo-ndk", "installed")),
        None => checks.push(Check::fail(
            "cargo-ndk",
            "not found",
            "cargo install cargo-ndk",
        )),
    }
    let ndk_root = home.join("Library/Android/sdk/ndk");
    match newest_ndk(&env.list_dir(&ndk_root)) {
        Some(version) => checks.push(Check::ok(
            "Android NDK",
            format!("{version} ({})", ndk_root.join(&version).display()),
        )),
        None => checks.push(Check::fail(
            "Android NDK",
            format!("no NDK under {}", ndk_root.display()),
            "install an NDK from Android Studio (SDK Manager > NDK)",
        )),
    }
    match env.which("adb") {
        Some(path) => checks.push(Check::ok("adb", path.display().to_string())),
        None => checks.push(Check::fail(
            "adb",
            "not found",
            "brew install android-platform-tools",
        )),
    }
    checks
}

/// Both GGUF weights in `METANOIA_MODEL_DIR` or the default app-support dir.
pub fn check_models(env: &dyn Env, home: &Path) -> Vec<Check> {
    let dir = env.var("METANOIA_MODEL_DIR").map_or_else(
        || home.join("Library/Application Support/Metanoia/models/qwen3"),
        PathBuf::from,
    );
    let mut checks = Vec::new();
    for name in [TALKER_GGUF, TOKENIZER_GGUF] {
        let path = dir.join(name);
        match env.file_size(&path) {
            Some(size) => checks.push(Check::ok(name, fmt_bytes(size))),
            None => checks.push(Check::fail(
                name,
                format!("missing in {}", dir.display()),
                "copy the model weights into METANOIA_MODEL_DIR (never commit them)",
            )),
        }
    }
    checks
}

/// `data/bible.db` exists and passes `PRAGMA quick_check`.
pub fn check_data(env: &dyn Env, repo_root: &Path) -> Vec<Check> {
    let db = repo_root.join("data/bible.db");
    let name = "bible.db";
    if env.file_size(&db).is_none() {
        return vec![Check::fail(
            name,
            format!("missing at {}", db.display()),
            "restore data/bible.db from git (it is deliberately tracked)",
        )];
    }
    let db_text = db.to_string_lossy();
    match env.run("sqlite3", &[&db_text, "PRAGMA quick_check;"]) {
        Some(out) if out.trim() == "ok" => Vec::from([Check::ok(name, "quick_check ok")]),
        Some(out) => vec![Check::fail(
            name,
            format!("quick_check: {}", first_line(&out)),
            "restore data/bible.db from git",
        )],
        None => vec![Check::warn(
            name,
            "present; sqlite3 unavailable so integrity not checked",
            "install sqlite3 (or run it via brew install sqlite)",
        )],
    }
}

/// lefthook and cargo-deny.
pub fn check_tools(env: &dyn Env) -> Vec<Check> {
    let mut checks = Vec::new();
    match env.which("lefthook") {
        Some(_) => checks.push(Check::ok("lefthook", "installed")),
        None => checks.push(Check::fail(
            "lefthook",
            "not found (pre-commit gate will not run)",
            "brew install lefthook && lefthook install",
        )),
    }
    match env.which("cargo-deny") {
        Some(_) => checks.push(Check::ok("cargo-deny", "installed")),
        None => checks.push(Check::fail(
            "cargo-deny",
            "not found",
            "cargo install cargo-deny",
        )),
    }
    checks
}

/// Free space on the filesystem holding `rust_root/target`.
pub fn check_disk(env: &dyn Env, rust_root: &Path) -> Vec<Check> {
    let target = rust_root.join("target");
    let name = "disk (target/)";
    match env.free_kib(&target) {
        None => vec![Check::warn(
            name,
            "could not read free space",
            "check df manually",
        )],
        Some(kib) if kib < DISK_FAIL_KIB => vec![Check::fail(
            name,
            format!("{} free", fmt_bytes(kib * 1024)),
            "run cargo clean or the clean-bytecats skill",
        )],
        Some(kib) if kib < DISK_WARN_KIB => vec![Check::warn(
            name,
            format!("{} free", fmt_bytes(kib * 1024)),
            "consider cargo clean -p for old crates",
        )],
        Some(kib) => vec![Check::ok(name, format!("{} free", fmt_bytes(kib * 1024)))],
    }
}

/// Every check, in display order.
pub fn run_all(env: &dyn Env, repo_root: &Path, rust_root: &Path) -> Vec<Check> {
    let home = env
        .var("HOME")
        .map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let mut checks = Vec::new();
    checks.extend(check_rust(env, &home));
    checks.extend(check_android(env, &home));
    checks.extend(check_models(env, &home));
    checks.extend(check_data(env, repo_root));
    checks.extend(check_tools(env));
    checks.extend(check_disk(env, rust_root));
    checks
}

/// Renders checks as ✓/✗/! lines with fix hints. Returns `(text, all_ok)`,
/// where `all_ok` is false only when some check failed (warnings pass).
pub fn render_checks(checks: &[Check]) -> (String, bool) {
    let mut out = String::new();
    let mut all_ok = true;
    let width = checks
        .iter()
        .map(|c| c.name.chars().count())
        .max()
        .unwrap_or(0);
    for check in checks {
        let glyph = match check.verdict {
            Verdict::Ok => "✓",
            Verdict::Warn => "!",
            Verdict::Fail => {
                all_ok = false;
                "✗"
            }
        };
        let pad = " ".repeat(width.saturating_sub(check.name.chars().count()));
        out.push_str(&format!("{glyph} {}{pad}  {}\n", check.name, check.detail));
        if let Some(fix) = &check.fix {
            if check.verdict != Verdict::Ok {
                out.push_str(&format!("    fix: {fix}\n"));
            }
        }
    }
    (out, all_ok)
}

/// `1.5 GB`, `12.0 MB`, `512 KB`.
pub fn fmt_bytes(bytes: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{} KB", bytes / 1000)
    }
}
