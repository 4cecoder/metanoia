#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use metanoia_harness::doctor::{
    check_android, check_data, check_disk, check_models, check_rust, check_tools, fmt_bytes,
    newest_ndk, render_checks, Env, Verdict,
};

#[derive(Default)]
struct FakeEnv {
    vars: HashMap<String, String>,
    /// key: "program arg1 arg2" -> stdout
    commands: HashMap<String, String>,
    bins: HashMap<String, PathBuf>,
    files: HashMap<PathBuf, u64>,
    dirs: HashMap<PathBuf, Vec<String>>,
    free_kib: Option<u64>,
}

impl FakeEnv {
    fn healthy(home: &str) -> Self {
        let mut env = FakeEnv::default();
        env.vars.insert("HOME".into(), home.into());
        env.commands
            .insert("rustc --version".into(), "rustc 1.100.0".into());
        env.commands
            .insert("cargo --version".into(), "cargo 1.100.0".into());
        env.commands.insert(
            "rustup target list --installed".into(),
            "aarch64-linux-android\nx86_64-apple-darwin".into(),
        );
        env.commands.insert(
            "sqlite3 /repo/data/bible.db PRAGMA quick_check;".into(),
            "ok".into(),
        );
        for bin in [
            "rustup",
            "cargo",
            "cargo-ndk",
            "adb",
            "lefthook",
            "cargo-deny",
        ] {
            env.bins.insert(
                bin.into(),
                PathBuf::from(format!("{home}/.cargo/bin/{bin}")),
            );
        }
        let ndk = PathBuf::from(format!("{home}/Library/Android/sdk/ndk"));
        env.dirs.insert(
            ndk,
            vec![
                "25.1.8937393".into(),
                "29.0.13113456".into(),
                "28.0.13004108".into(),
            ],
        );
        let models = PathBuf::from(format!(
            "{home}/Library/Application Support/Metanoia/models/qwen3"
        ));
        env.files
            .insert(models.join("qwen-talker-0.6b-base-Q8_0.gguf"), 900_000_000);
        env.files
            .insert(models.join("qwen-tokenizer-12hz-Q8_0.gguf"), 300_000_000);
        env.files
            .insert(PathBuf::from("/repo/data/bible.db"), 50_000_000);
        env.free_kib = Some(50 * 1024 * 1024);
        env
    }
}

impl Env for FakeEnv {
    fn var(&self, key: &str) -> Option<String> {
        self.vars.get(key).cloned()
    }
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let key = std::iter::once(program)
            .chain(args.iter().copied())
            .collect::<Vec<_>>()
            .join(" ");
        self.commands.get(&key).cloned()
    }
    fn which(&self, name: &str) -> Option<PathBuf> {
        self.bins.get(name).cloned()
    }
    fn file_size(&self, path: &Path) -> Option<u64> {
        self.files.get(path).copied()
    }
    fn list_dir(&self, path: &Path) -> Vec<String> {
        self.dirs.get(path).cloned().unwrap_or_default()
    }
    fn free_kib(&self, _path: &Path) -> Option<u64> {
        self.free_kib
    }
}

fn failing(checks: &[metanoia_harness::doctor::Check]) -> Vec<&str> {
    checks
        .iter()
        .filter(|c| c.verdict == Verdict::Fail)
        .map(|c| c.name.as_str())
        .collect()
}

#[test]
fn healthy_environment_has_no_failures() {
    let env = FakeEnv::healthy("/Users/t");
    let repo = Path::new("/repo");
    let mut checks = Vec::new();
    checks.extend(check_rust(&env, Path::new("/Users/t")));
    checks.extend(check_android(&env, Path::new("/Users/t")));
    checks.extend(check_models(&env, Path::new("/Users/t")));
    checks.extend(check_data(&env, repo));
    checks.extend(check_tools(&env));
    checks.extend(check_disk(&env, Path::new("/repo/rust")));
    assert!(failing(&checks).is_empty(), "{}", render_checks(&checks).0);
}

#[test]
fn missing_rustup_fails_with_fix() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins.remove("rustup");
    let checks = check_rust(&env, Path::new("/Users/t"));
    let rustup = checks.iter().find(|c| c.name.contains("rustup")).unwrap();
    assert_eq!(rustup.verdict, Verdict::Fail);
    assert!(rustup.fix.as_deref().unwrap().contains("rustup"));
}

#[test]
fn cargo_outside_rustup_warns() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins
        .insert("cargo".into(), PathBuf::from("/opt/homebrew/bin/cargo"));
    let checks = check_rust(&env, Path::new("/Users/t"));
    let source = checks.iter().find(|c| c.name == "cargo source").unwrap();
    assert_eq!(source.verdict, Verdict::Warn);
}

#[test]
fn missing_android_target_warns() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.commands.insert(
        "rustup target list --installed".into(),
        "x86_64-apple-darwin".into(),
    );
    let checks = check_rust(&env, Path::new("/Users/t"));
    let target = checks
        .iter()
        .find(|c| c.name.contains("android target"))
        .unwrap();
    assert_eq!(target.verdict, Verdict::Warn);
    assert!(target
        .fix
        .as_deref()
        .unwrap()
        .contains("aarch64-linux-android"));
}

#[test]
fn cargo_ndk_missing_fails_with_install_hint() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins.remove("cargo-ndk");
    let checks = check_android(&env, Path::new("/Users/t"));
    let ndk = checks.iter().find(|c| c.name == "cargo-ndk").unwrap();
    assert_eq!(ndk.verdict, Verdict::Fail);
    assert!(ndk
        .fix
        .as_deref()
        .unwrap()
        .contains("cargo install cargo-ndk"));
}

#[test]
fn newest_ndk_is_numeric_not_lexical() {
    let names = vec![
        "9.0.1".to_string(),
        "29.0.13113456".to_string(),
        "100.0.1".to_string(),
    ];
    assert_eq!(newest_ndk(&names).as_deref(), Some("100.0.1"));
    assert_eq!(newest_ndk(&[]), None);
}

#[test]
fn ndk_check_reports_newest_version() {
    let env = FakeEnv::healthy("/Users/t");
    let checks = check_android(&env, Path::new("/Users/t"));
    let ndk = checks.iter().find(|c| c.name == "Android NDK").unwrap();
    assert_eq!(ndk.verdict, Verdict::Ok);
    assert!(ndk.detail.contains("29.0.13113456"));
}

#[test]
fn missing_ndk_fails() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.dirs.clear();
    let checks = check_android(&env, Path::new("/Users/t"));
    assert!(failing(&checks).contains(&"Android NDK"));
}

#[test]
fn adb_missing_fails() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins.remove("adb");
    let checks = check_android(&env, Path::new("/Users/t"));
    assert!(failing(&checks).contains(&"adb"));
}

#[test]
fn models_missing_one_gguf_fails() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.files
        .retain(|p, _| !p.to_string_lossy().contains("tokenizer"));
    let checks = check_models(&env, Path::new("/Users/t"));
    assert!(failing(&checks).iter().any(|n| n.contains("tokenizer")));
}

#[test]
fn models_dir_env_overrides_default() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.vars
        .insert("METANOIA_MODEL_DIR".into(), "/custom/models".into());
    let checks = check_models(&env, Path::new("/Users/t"));
    // Default dir files are present but the override is not, so models fail.
    assert!(!failing(&checks).is_empty());
    assert!(checks.iter().any(|c| c.detail.contains("/custom/models")));
}

#[test]
fn bible_db_quick_check_must_be_ok() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.commands.insert(
        "sqlite3 /repo/data/bible.db PRAGMA quick_check;".into(),
        "*** in database main ***".into(),
    );
    let checks = check_data(&env, Path::new("/repo"));
    assert!(failing(&checks).iter().any(|n| n.contains("bible.db")));
}

#[test]
fn bible_db_missing_fails() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.files.remove(Path::new("/repo/data/bible.db"));
    let checks = check_data(&env, Path::new("/repo"));
    assert!(!failing(&checks).is_empty());
}

#[test]
fn lefthook_and_cargo_deny_are_checked() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins.remove("lefthook");
    env.bins.remove("cargo-deny");
    let checks = check_tools(&env);
    let failed = failing(&checks);
    assert!(failed.contains(&"lefthook"));
    assert!(failed.contains(&"cargo-deny"));
}

#[test]
fn low_disk_fails_and_tight_disk_warns() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.free_kib = Some(512 * 1024);
    let checks = check_disk(&env, Path::new("/repo/rust"));
    assert_eq!(checks[0].verdict, Verdict::Fail);
    env.free_kib = Some(5 * 1024 * 1024);
    let checks = check_disk(&env, Path::new("/repo/rust"));
    assert_eq!(checks[0].verdict, Verdict::Warn);
    env.free_kib = None;
    let checks = check_disk(&env, Path::new("/repo/rust"));
    assert_eq!(checks[0].verdict, Verdict::Warn);
}

#[test]
fn render_marks_failures_and_prints_fix() {
    let mut env = FakeEnv::healthy("/Users/t");
    env.bins.remove("adb");
    let checks = check_android(&env, Path::new("/Users/t"));
    let (text, ok) = render_checks(&checks);
    assert!(!ok);
    assert!(text.contains('✗'));
    assert!(text.contains("fix:"));
    let (_, ok) = render_checks(&check_android(
        &FakeEnv::healthy("/Users/t"),
        Path::new("/Users/t"),
    ));
    assert!(ok);
}

#[test]
fn formats_bytes() {
    assert_eq!(fmt_bytes(1_500_000_000), "1.5 GB");
    assert_eq!(fmt_bytes(12_000_000), "12.0 MB");
}
