//! Extracts a downloaded release zip into a staging directory (zip-slip safe, no shelling out).

use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum StageError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("zip: {0}")]
    Zip(String),
    #[error("archive is not a valid Metanoia bundle: {0}")]
    Invalid(&'static str),
}

/// Extracts `zip_path` into `dest` (created). Entries escaping `dest`, and symlinks, are rejected.
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), StageError> {
    let mut archive = zip::ZipArchive::new(fs::File::open(zip_path)?)
        .map_err(|e| StageError::Zip(e.to_string()))?;
    fs::create_dir_all(dest)?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| StageError::Zip(e.to_string()))?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(StageError::Invalid("entry escapes the archive"));
        };
        if entry.is_symlink() {
            return Err(StageError::Invalid("symlink entries are not supported"));
        }
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = fs::File::create(&out)?;
        io::copy(&mut entry, &mut f)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

/// Minimal sanity check of an extracted macOS bundle before it may replace the installed one.
pub fn validate_mac_bundle(app: &Path) -> Result<(), StageError> {
    let exe = app.join("Contents/MacOS/metanoia");
    if !exe.is_file() {
        return Err(StageError::Invalid("missing Contents/MacOS/metanoia"));
    }
    if !app.join("Contents/Info.plist").is_file() {
        return Err(StageError::Invalid("missing Info.plist"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::metadata(&exe)?.permissions().mode() & 0o111 == 0 {
            return Err(StageError::Invalid("binary is not executable"));
        }
    }
    Ok(())
}
