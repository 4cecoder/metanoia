//! Bundle swap and rollback. Operates only on the paths it is given; never touches user data.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SwapError {
    /// The install location is not writable (e.g. root-owned /Applications).
    #[error("install location is not writable: {0}")]
    NotWritable(String),
    #[error("io: {0}")]
    Io(#[from] io::Error),
}

/// Sibling where the previous bundle is kept: `.<name>.previous`, hidden from Finder.
pub fn previous_slot(app: &Path) -> PathBuf {
    let name = app.file_name().map_or_else(
        || "Metanoia.app".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    app.with_file_name(format!(".{name}.previous"))
}

fn temp_sibling(app: &Path, tag: &str) -> PathBuf {
    let name = app
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    app.with_file_name(format!(".{name}.{tag}"))
}

/// Moves `src` to `dst`; renames when on the same volume, otherwise copies then removes.
pub fn move_dir(src: &Path, dst: &Path) -> io::Result<()> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_dir(src, dst)?;
    fs::remove_dir_all(src)
}

pub fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let (from, to) = (entry.path(), dst.join(entry.file_name()));
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir(&from, &to)?;
        } else if ty.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&from)?, &to)?;
        } else {
            fs::copy(&from, &to)?; // keeps permissions
        }
    }
    Ok(())
}

fn writable(dir: &Path) -> Result<(), SwapError> {
    let probe = dir.join(format!(".metanoia-write-probe-{}", std::process::id()));
    fs::write(&probe, b"")
        .and_then(|()| fs::remove_file(&probe))
        .map_err(|e| SwapError::NotWritable(e.to_string()))
}

/// Replaces `app` with `staged` (consumed). The old bundle becomes the previous slot.
/// Sequence: move the new bundle next to the target, rename the old one aside, rename the new
/// one in; if the last rename fails the old bundle is put back.
pub fn install(staged: &Path, app: &Path) -> Result<(), SwapError> {
    let parent = app
        .parent()
        .ok_or_else(|| SwapError::NotWritable("no parent directory".into()))?;
    writable(parent)?;
    let next = temp_sibling(app, "new");
    let _ = fs::remove_dir_all(&next);
    move_dir(staged, &next)?;
    let prev = previous_slot(app);
    let _ = fs::remove_dir_all(&prev);
    fs::rename(app, &prev)?;
    if let Err(e) = fs::rename(&next, app) {
        let _ = fs::rename(&prev, app);
        return Err(e.into());
    }
    Ok(())
}

/// Puts the previous bundle back; the failed one is deleted.
pub fn rollback(app: &Path) -> Result<(), SwapError> {
    let prev = previous_slot(app);
    if !prev.is_dir() {
        return Err(SwapError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            "no previous version kept",
        )));
    }
    let failed = temp_sibling(app, "failed");
    let _ = fs::remove_dir_all(&failed);
    fs::rename(app, &failed)?;
    if let Err(e) = fs::rename(&prev, app) {
        let _ = fs::rename(&failed, app);
        return Err(e.into());
    }
    let _ = fs::remove_dir_all(&failed);
    Ok(())
}
