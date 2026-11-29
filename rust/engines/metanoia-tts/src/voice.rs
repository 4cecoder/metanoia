//! The voice registry backed by `data/voices.json`.

use crate::{Error, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One voice entry after validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    /// Lowercase registry key.
    pub name: String,
    /// Absolute or base-relative path to the validated reference WAV.
    pub reference_audio: Option<PathBuf>,
    /// Transcript of the reference clip.
    pub reference_text: Option<String>,
    /// Engine mode, e.g. `speedy`, `gold`, `custom`.
    pub mode: String,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct RawVoice {
    audio: Option<String>,
    text: Option<String>,
    mode: String,
}

impl Default for RawVoice {
    fn default() -> Self {
        Self {
            audio: None,
            text: None,
            mode: "speedy".to_owned(),
        }
    }
}

/// Immutable table of voices keyed by lowercase name.
#[derive(Debug, Clone, Default)]
pub struct VoiceRegistry {
    voices: BTreeMap<String, Voice>,
}

impl VoiceRegistry {
    /// Loads and validates `voices_json_path`. Relative `audio` paths are
    /// resolved against `base_dir`. Every referenced clip must exist and be a
    /// readable WAV.
    pub fn load(voices_json_path: &Path, base_dir: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(voices_json_path)?;
        Self::parse(&text, base_dir)
    }

    /// Parses `voices.json` content. See [`VoiceRegistry::load`].
    pub fn parse(json: &str, base_dir: &Path) -> Result<Self> {
        let raw: BTreeMap<String, RawVoice> = serde_json::from_str(json)?;
        let mut voices = BTreeMap::new();
        for (key, entry) in raw {
            let name = key.to_ascii_lowercase();
            let reference_audio = match entry.audio {
                Some(rel) => {
                    let path = base_dir.join(&rel);
                    hound::WavReader::open(&path).map_err(|e| Error::Voice {
                        voice: name.clone(),
                        reason: format!("reference {} is not a readable WAV: {e}", path.display()),
                    })?;
                    Some(path)
                }
                None => None,
            };
            voices.insert(
                name.clone(),
                Voice {
                    name,
                    reference_audio,
                    reference_text: entry.text,
                    mode: entry.mode,
                },
            );
        }
        Ok(Self { voices })
    }

    /// Looks up a voice by name, ignoring ASCII case.
    pub fn get(&self, name: &str) -> Option<&Voice> {
        self.voices.get(&name.to_ascii_lowercase())
    }

    /// All voice names in sorted order.
    pub fn names(&self) -> Vec<&str> {
        self.voices.keys().map(String::as_str).collect()
    }
}
