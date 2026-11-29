//! `mh build desktop|android|packs` and `mh screenshot`.
//!
//! Argument lists and per-OS screenshot commands are pure and unit-tested. Only
//! `run` spawns a process.

use std::path::Path;
use std::process::Command;

use crate::{HarnessError, Result};

/// Android ABI the JNI library is built for.
pub const ANDROID_ABI: &str = "arm64-v8a";
/// Where cargo-ndk drops the `.so`, relative to the rust workspace root.
pub const ANDROID_JNI_DIR: &str = "../mobile/app/src/main/jniLibs";

/// `cargo build` arguments for the desktop app.
pub fn desktop_args(release: bool) -> Vec<String> {
    let mut args = vec![
        "build".to_string(),
        "-p".to_string(),
        "metanoia-desktop".to_string(),
    ];
    if release {
        args.push("--release".to_string());
    }
    args
}

/// `cargo ndk` arguments that build the JNI library into the Android project.
pub fn android_args(release: bool) -> Vec<String> {
    let mut args = vec![
        "ndk".to_string(),
        "-t".to_string(),
        ANDROID_ABI.to_string(),
        "-o".to_string(),
        ANDROID_JNI_DIR.to_string(),
        "build".to_string(),
        "-p".to_string(),
        "metanoia-jni".to_string(),
    ];
    if release {
        args.push("--release".to_string());
    }
    args
}

/// The program and arguments that capture the whole screen to `out` on this OS.
/// `os` is `std::env::consts::OS`. Only macOS has a capture command here; other
/// systems get an error that names the in-app alternative.
pub fn screenshot_command(
    os: &str,
    out: &Path,
) -> std::result::Result<(String, Vec<String>), String> {
    match os {
        "macos" => Ok((
            "screencapture".to_string(),
            vec!["-x".to_string(), out.display().to_string()],
        )),
        other => Err(format!(
            "screen capture is not implemented on {other}; use `mh app screenshot NAME` for the app window"
        )),
    }
}

/// Runs `program args` in `dir` with inherited output. Fails on a non-zero exit.
pub fn run(dir: &Path, program: &str, args: &[String]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|e| HarnessError::Other(format!("could not start {program}: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(HarnessError::Other(format!(
            "{program} {} failed ({status})",
            args.join(" ")
        )))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use std::path::PathBuf;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn desktop_build_targets_the_desktop_package() {
        assert_eq!(
            desktop_args(false),
            words(&["build", "-p", "metanoia-desktop"])
        );
        assert_eq!(
            desktop_args(true),
            words(&["build", "-p", "metanoia-desktop", "--release"])
        );
    }

    #[test]
    fn android_build_uses_cargo_ndk_into_the_android_project() {
        assert_eq!(
            android_args(false),
            words(&[
                "ndk",
                "-t",
                "arm64-v8a",
                "-o",
                "../mobile/app/src/main/jniLibs",
                "build",
                "-p",
                "metanoia-jni",
            ])
        );
        assert_eq!(
            android_args(true).last().map(String::as_str),
            Some("--release")
        );
    }

    #[test]
    fn screenshot_on_macos_uses_screencapture_silently() {
        let out = PathBuf::from("/tmp/shot.png");
        let (program, args) = screenshot_command("macos", &out).unwrap();
        assert_eq!(program, "screencapture");
        assert_eq!(args, words(&["-x", "/tmp/shot.png"]));
    }

    #[test]
    fn screenshot_elsewhere_points_at_the_in_app_command() {
        for os in ["linux", "windows"] {
            let err = screenshot_command(os, Path::new("x.png")).unwrap_err();
            assert!(err.contains("mh app screenshot"), "{err}");
        }
    }
}
