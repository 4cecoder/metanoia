#![allow(clippy::print_stdout)] // CLI output is the point
//! metanoia-pack: build and verify asset packs.
//!
//!   metanoia-pack build --tier content|models --version N --pkg PKG --out DIR [--min-core V] [--obb] SRC_DIR
//!   metanoia-pack verify FILE [--core V]

use metanoia_assets::{desktop_file_name, obb_file_name, Pack, PackBuilder, Tier};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage:
  metanoia-pack build --tier content|models --version N --pkg PKG --out DIR [--min-core V] [--obb] SRC_DIR
  metanoia-pack verify FILE [--core V]";

fn parse_tier(s: &str) -> Result<Tier, String> {
    match s {
        "content" => Ok(Tier::Content),
        "models" => Ok(Tier::Models),
        other => Err(format!(
            "unknown tier {other:?} (expected content or models)"
        )),
    }
}

fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn build(args: &[String]) -> Result<(), String> {
    let mut tier = None;
    let mut version = None;
    let mut pkg = None;
    let mut out = None;
    let mut min_core = env!("CARGO_PKG_VERSION").to_string();
    let mut obb = false;
    let mut src = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tier" => tier = Some(parse_tier(&take_value(args, &mut i, "--tier")?)?),
            "--version" => {
                let v = take_value(args, &mut i, "--version")?;
                version = Some(v.parse::<u32>().map_err(|e| format!("--version: {e}"))?);
            }
            "--pkg" => pkg = Some(take_value(args, &mut i, "--pkg")?),
            "--out" => out = Some(PathBuf::from(take_value(args, &mut i, "--out")?)),
            "--min-core" => min_core = take_value(args, &mut i, "--min-core")?,
            "--obb" => obb = true,
            other if other.starts_with("--") => return Err(format!("unknown flag {other}")),
            other => src = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let tier = tier.ok_or("--tier is required")?;
    let version = version.ok_or("--version is required")?;
    let pkg = pkg.ok_or("--pkg is required")?;
    let out_dir = out.ok_or("--out is required")?;
    let src = src.ok_or("SRC_DIR is required")?;

    let file_name = if obb {
        obb_file_name(tier, version, &pkg)
    } else {
        desktop_file_name(tier, version)
    };
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let out_file = out_dir.join(file_name);
    let pack_id = format!("{pkg}.{}", tier.as_str());
    let manifest = PackBuilder::new(&pack_id, tier, version)
        .min_core(&min_core)
        .build(&src, &out_file)
        .map_err(|e| e.to_string())?;
    println!(
        "built {} ({} files, pack_id {}, version {}, min_core {})",
        out_file.display(),
        manifest.files.len(),
        manifest.pack_id,
        manifest.version,
        manifest.min_core
    );
    Ok(())
}

fn verify(args: &[String]) -> Result<(), String> {
    let mut file = None;
    let mut core = env!("CARGO_PKG_VERSION").to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--core" => core = take_value(args, &mut i, "--core")?,
            other if other.starts_with("--") => return Err(format!("unknown flag {other}")),
            other => file = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let file = file.ok_or("FILE is required")?;
    let pack = Pack::open(&file).map_err(|e| e.to_string())?;
    pack.verify(&core).map_err(|e| e.to_string())?;
    let m = pack.manifest();
    println!(
        "ok {} version {} ({} files)",
        m.pack_id,
        m.version,
        m.files.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("build") => build(&args[1..]),
        Some("verify") => verify(&args[1..]),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(2)
        }
    }
}
