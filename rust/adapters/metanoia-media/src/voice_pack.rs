//! Pure-Rust `.obb` (ZIP) Voice Pack installer.
//!
//! Extracts reference WAV clips (`voices/<id>.wav`) and chibi icons (`icons/<id>.png`)
//! into `<base_dir>/voices/` and merges voice entries into `<base_dir>/voices.json`
//! without clobbering any existing user voices.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};
use zip::ZipArchive;

/// Top-level `manifest.json` inside a Metanoia Voice Pack `.obb` archive.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VoicePackManifest {
    pub pack_id: String,
    pub version: String,
    pub voices: Vec<VoicePackEntry>,
}

/// One voice entry inside a Voice Pack `manifest.json`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VoicePackEntry {
    pub id: String,
    pub display_name: String,
    pub wav: String,
    pub icon: Option<String>,
    pub text: String,
}

fn sanitize_voice_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Err("voice pack manifest contains an empty voice id".to_owned());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("invalid voice id in manifest: {raw:?}"));
    }
    Ok(id)
}

fn extract_zip_entry_atomic(
    archive: &mut ZipArchive<File>,
    zip_path: &str,
    dest_path: &Path,
) -> Result<(), String> {
    let mut entry = archive
        .by_name(zip_path)
        .map_err(|e| format!("missing or unreadable archive entry '{zip_path}': {e}"))?;
    let tmp_path = dest_path.with_extension("tmp");
    {
        let mut out = File::create(&tmp_path)
            .map_err(|e| format!("failed to create '{}': {e}", tmp_path.display()))?;
        io::copy(&mut entry, &mut out)
            .map_err(|e| format!("failed to extract '{zip_path}': {e}"))?;
    }
    fs::rename(&tmp_path, dest_path)
        .map_err(|e| format!("failed to finalize '{}': {e}", dest_path.display()))?;
    Ok(())
}

/// Extracts a Metanoia Voice Pack `.obb` (ZIP) into `base_dir`:
/// - `voices/<id>.wav` -> `<base_dir>/voices/<id>.wav`
/// - `icons/<id>.png` -> `<base_dir>/voices/<id>.png`
/// - Merges each voice into `<base_dir>/voices.json` without deleting existing user voices.
///
/// Returns installed IDs, excluding collisions with an existing user voice.
/// Reinstalling an unchanged pack can restore missing media.
pub fn install_voice_pack_obb(obb_path: &Path, base_dir: &Path) -> Result<Vec<String>, String> {
    let file = File::open(obb_path)
        .map_err(|e| format!("failed to open OBB '{}': {e}", obb_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("invalid OBB zip '{}': {e}", obb_path.display()))?;

    let manifest_json = {
        let mut mf = archive
            .by_name("manifest.json")
            .map_err(|e| format!("OBB missing manifest.json: {e}"))?;
        let mut buf = String::new();
        mf.read_to_string(&mut buf)
            .map_err(|e| format!("failed to read manifest.json: {e}"))?;
        buf
    };

    let manifest: VoicePackManifest = serde_json::from_str(&manifest_json)
        .map_err(|e| format!("invalid manifest.json in OBB: {e}"))?;

    let voices_dir = base_dir.join("voices");
    fs::create_dir_all(&voices_dir)
        .map_err(|e| format!("failed to create '{}': {e}", voices_dir.display()))?;

    let voices_json_path = base_dir.join("voices.json");
    let mut catalog: BTreeMap<String, Value> = if voices_json_path.is_file() {
        let raw = fs::read_to_string(&voices_json_path)
            .map_err(|e| format!("failed to read '{}': {e}", voices_json_path.display()))?;
        if raw.trim().is_empty() {
            BTreeMap::new()
        } else {
            serde_json::from_str(&raw).map_err(|e| format!("invalid existing voices.json: {e}"))?
        }
    } else {
        BTreeMap::new()
    };

    let mut installed = Vec::with_capacity(manifest.voices.len());
    for voice in &manifest.voices {
        let id = sanitize_voice_id(&voice.id)?;

        let record = json!({
            "audio": format!("voices/{id}.wav"),
            "text": voice.text,
            "mode": "custom"
        });
        let wav_dest = voices_dir.join(format!("{id}.wav"));
        let icon_dest = voices_dir.join(format!("{id}.png"));
        // The desktop catalog folds IDs to lowercase. A user recording with
        // the same ID takes precedence, as do unregistered local assets.
        let existing = catalog
            .iter()
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(&id));
        match existing {
            Some((key, value)) if key != &id || value != &record => continue,
            None if wav_dest.exists() || icon_dest.exists() => continue,
            _ => {}
        }

        let wav_zip = if voice.wav.trim().is_empty() {
            format!("voices/{id}.wav")
        } else {
            voice.wav.trim().to_owned()
        };
        extract_zip_entry_atomic(&mut archive, &wav_zip, &wav_dest)?;

        let icon_zip = voice
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("icons/{id}.png"));
        // Icon is optional if an archive omits it, but extract whenever present.
        if archive.by_name(&icon_zip).is_ok() {
            extract_zip_entry_atomic(&mut archive, &icon_zip, &icon_dest)?;
        }

        catalog.insert(id.clone(), record);
        installed.push(id);
    }

    let serialized = serde_json::to_string_pretty(&catalog)
        .map_err(|e| format!("failed to serialize voices.json: {e}"))?;
    let tmp_json = base_dir.join("voices.json.tmp");
    fs::write(&tmp_json, serialized)
        .map_err(|e| format!("failed to write '{}': {e}", tmp_json.display()))?;
    fs::rename(&tmp_json, &voices_json_path)
        .map_err(|e| format!("failed to update '{}': {e}", voices_json_path.display()))?;

    Ok(installed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn installs_voice_pack_obb_and_merges_into_voices_json_without_clobbering_existing() {
        let tmp = tempfile::tempdir().unwrap();
        let base_dir = tmp.path();

        // Pre-populate voices.json with an existing user voice that must not be clobbered.
        let existing = json!({
            "my_grandpa": {
                "audio": "voices/my_grandpa.wav",
                "text": "In the beginning was the Word.",
                "mode": "custom"
            }
        });
        fs::write(
            base_dir.join("voices.json"),
            serde_json::to_string_pretty(&existing).unwrap(),
        )
        .unwrap();

        // Build a synthetic .obb ZIP containing manifest.json + 2 voices + 2 icons.
        let obb_path = base_dir.join("test-pack.obb");
        {
            let f = File::create(&obb_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();

            let manifest = json!({
                "pack_id": "metanoia-voices-test",
                "version": "2026.12.13",
                "voices": [
                    {
                        "id": "freeman",
                        "display_name": "Morgan Freeman",
                        "wav": "voices/freeman.wav",
                        "icon": "icons/freeman.png",
                        "text": "It is not Shakespeare."
                    },
                    {
                        "id": "arnold",
                        "display_name": "Arnold Schwarzenegger",
                        "wav": "voices/arnold.wav",
                        "icon": "icons/arnold.png",
                        "text": "I felt that I was born for something special."
                    }
                ]
            });

            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(manifest.to_string().as_bytes()).unwrap();

            zw.start_file("voices/freeman.wav", opts).unwrap();
            zw.write_all(b"RIFF_FREEMAN_WAV").unwrap();

            zw.start_file("icons/freeman.png", opts).unwrap();
            zw.write_all(b"\x89PNG_FREEMAN").unwrap();

            zw.start_file("voices/arnold.wav", opts).unwrap();
            zw.write_all(b"RIFF_ARNOLD_WAV").unwrap();

            zw.start_file("icons/arnold.png", opts).unwrap();
            zw.write_all(b"\x89PNG_ARNOLD").unwrap();

            zw.finish().unwrap();
        }

        let installed = install_voice_pack_obb(&obb_path, base_dir).unwrap();
        assert_eq!(installed, vec!["freeman".to_owned(), "arnold".to_owned()]);

        // Verify extracted WAVs and PNG icons.
        assert_eq!(
            fs::read(base_dir.join("voices/freeman.wav")).unwrap(),
            b"RIFF_FREEMAN_WAV"
        );
        assert_eq!(
            fs::read(base_dir.join("voices/freeman.png")).unwrap(),
            b"\x89PNG_FREEMAN"
        );
        assert_eq!(
            fs::read(base_dir.join("voices/arnold.wav")).unwrap(),
            b"RIFF_ARNOLD_WAV"
        );
        assert_eq!(
            fs::read(base_dir.join("voices/arnold.png")).unwrap(),
            b"\x89PNG_ARNOLD"
        );

        // Verify voices.json merged cleanly without clobbering existing user voice.
        let merged_raw = fs::read_to_string(base_dir.join("voices.json")).unwrap();
        let merged: BTreeMap<String, Value> = serde_json::from_str(&merged_raw).unwrap();
        assert_eq!(merged.len(), 3);
        assert_eq!(
            merged["my_grandpa"]["text"].as_str(),
            Some("In the beginning was the Word.")
        );
        assert_eq!(
            merged["freeman"]["audio"].as_str(),
            Some("voices/freeman.wav")
        );
        assert_eq!(
            merged["freeman"]["text"].as_str(),
            Some("It is not Shakespeare.")
        );
        assert_eq!(merged["freeman"]["mode"].as_str(), Some("custom"));
        assert_eq!(
            merged["arnold"]["audio"].as_str(),
            Some("voices/arnold.wav")
        );
        assert_eq!(merged["arnold"]["mode"].as_str(), Some("custom"));

        // A user may replace one narrator, then reinstall to repair another.
        let mut updated = merged;
        updated.get_mut("arnold").unwrap()["text"] = json!("My own recording");
        fs::write(
            base_dir.join("voices.json"),
            serde_json::to_vec(&updated).unwrap(),
        )
        .unwrap();
        fs::write(base_dir.join("voices/arnold.wav"), b"mine").unwrap();
        fs::remove_file(base_dir.join("voices/freeman.wav")).unwrap();
        let repaired = install_voice_pack_obb(&obb_path, base_dir).unwrap();
        assert_eq!(repaired, ["freeman"]);
        assert_eq!(
            fs::read(base_dir.join("voices/arnold.wav")).unwrap(),
            b"mine"
        );
        assert_eq!(
            fs::read(base_dir.join("voices/freeman.wav")).unwrap(),
            b"RIFF_FREEMAN_WAV"
        );
        let catalog: Value =
            serde_json::from_slice(&fs::read(base_dir.join("voices.json")).unwrap()).unwrap();
        assert_eq!(catalog["arnold"]["text"], "My own recording");
    }
}
