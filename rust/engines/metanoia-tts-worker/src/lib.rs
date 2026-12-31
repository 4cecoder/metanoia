//! `metanoia_tts::Engine` backed by the pure-Rust Qwen3-TTS pipeline, plus the voice
//! registry glue the `metanoia-tts` worker binary uses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use metanoia_qwen::pipeline::{
    read_ref_codes_bin, AudioChunk as QChunk, QwenTts, Stop, SynthParams, Voice as QVoice,
};
use metanoia_tts::chunk::{split_units, DEFAULT_MAX_CHARS};
use metanoia_tts::voice::VoiceRegistry;
use metanoia_tts::{AudioChunk, Engine, Error, Result, SynthRequest, SynthStats};

fn eng(e: impl std::fmt::Display) -> Error {
    Error::Engine(e.to_string())
}

/// Maps an ISO-ish tag to the model's language name; unknown tags pass through.
pub fn language_name(tag: &str) -> String {
    match tag.to_ascii_lowercase().as_str() {
        "en" => "English",
        "zh" => "Chinese",
        "ja" => "Japanese",
        "ko" => "Korean",
        "de" => "German",
        "fr" => "French",
        "ru" => "Russian",
        "pt" => "Portuguese",
        "es" => "Spanish",
        "it" => "Italian",
        _ => return tag.to_owned(),
    }
    .to_owned()
}

#[derive(Debug, Clone)]
struct CloneSpec {
    wav: PathBuf,
    text: Option<String>,
}

/// Qwen3-TTS engine with named voices.
#[derive(Debug)]
pub struct QwenEngine {
    tts: QwenTts,
    voices: BTreeMap<String, Option<CloneSpec>>,
    /// Sampling defaults; the request seed and language override.
    pub params: SynthParams,
}

impl QwenEngine {
    /// `registry` voices with a reference clip become clone voices, the rest plain.
    pub fn new(tts: QwenTts, registry: Option<&VoiceRegistry>) -> Self {
        let voices = Self::voice_specs(registry);
        // Prime the streaming codec decoder with one full sliding window (72 frames = 6 s)
        // instead of 2x (144 frames): preserves 100% full speaker acoustic timbre while
        // cutting cold-start priming in half (and cached in memory on all subsequent verses).
        // Slightly tighter sampling (0.72 / top_p 0.90) locks speaker accent & timbre cleanly
        // on distinctive voices (e.g. British accents like Dawkins) without sounding robotic.
        let params = SynthParams {
            temperature: 0.72,
            top_p: 0.90,
            sub_temperature: 0.75,
            sub_top_p: 0.90,
            left_context: Some(72),
            ..SynthParams::default()
        };
        Self {
            tts,
            voices,
            params,
        }
    }

    fn voice_specs(registry: Option<&VoiceRegistry>) -> BTreeMap<String, Option<CloneSpec>> {
        let mut voices = BTreeMap::new();
        voices.insert("default".to_owned(), None);
        if let Some(reg) = registry {
            for name in reg.names() {
                if let Some(v) = reg.get(name) {
                    let spec = v.reference_audio.clone().map(|wav| CloneSpec {
                        wav,
                        text: v.reference_text.clone(),
                    });
                    voices.insert(v.name.clone(), spec);
                }
            }
        }
        voices
    }

    /// Voice metadata can change without replacing the resident GGUF weights.
    pub fn replace_registry(&mut self, registry: &VoiceRegistry) {
        self.voices = Self::voice_specs(Some(registry));
        self.tts.clear_reference_cache();
    }

    /// The underlying pipeline.
    pub fn pipeline(&mut self) -> &mut QwenTts {
        &mut self.tts
    }

    fn resolve(&self, name: &str) -> Result<QVoice> {
        let key = if name.is_empty() {
            "default".to_owned()
        } else {
            name.to_ascii_lowercase()
        };
        match self.voices.get(&key) {
            None => Err(Error::Voice {
                voice: name.to_owned(),
                reason: "unknown voice".into(),
            }),
            Some(None) => Ok(QVoice::Default),
            Some(Some(spec)) => {
                // Optional override: a sidecar `<clip>.codes.bin` supplies precomputed ICL reference
                // codes. Without it the pipeline encodes the clip itself (cached per voice).
                let mut side = spec.wav.clone().into_os_string();
                side.push(".codes.bin");
                let ref_codes = read_ref_codes_bin(Path::new(&side)).ok();
                Ok(QVoice::Clone {
                    ref_wav: spec.wav.clone(),
                    ref_text: spec.text.clone(),
                    ref_codes,
                    ref_speaker: None,
                })
            }
        }
    }
}

impl QwenEngine {
    /// A clone voice with its saved preparation (`<clip>.prep`) filled in. When the file is
    /// missing or stale, the voice is prepared now and the file written for next time.
    /// Any failure falls back to `voice` unchanged (the pipeline prepares it in memory).
    fn prepared(&mut self, voice: QVoice) -> QVoice {
        let QVoice::Clone {
            ref_wav,
            ref_text,
            ref_codes,
            ref_speaker: None,
        } = &voice
        else {
            return voice;
        };
        let Ok(bytes) = std::fs::read(ref_wav) else {
            return voice;
        };
        let key = metanoia_qwen::prep::voice_key(&bytes, ref_text.as_deref());
        let file = metanoia_qwen::prep::path_for(ref_wav);
        let saved = std::fs::read(&file)
            .ok()
            .and_then(|b| metanoia_qwen::prep::decode(&b, key));
        let prep = match saved {
            Some(p) => p,
            None => match self.tts.prepared_voice(&voice) {
                Ok(Some(p)) => {
                    if let Err(e) = std::fs::write(&file, metanoia_qwen::prep::encode(key, &p)) {
                        eprintln!("metanoia-tts: could not save {}: {e}", file.display());
                    }
                    p
                }
                _ => return voice,
            },
        };
        let has_text = ref_text.as_deref().is_some_and(|t| !t.trim().is_empty());
        QVoice::Clone {
            ref_wav: ref_wav.clone(),
            ref_text: ref_text.clone(),
            ref_codes: ref_codes
                .clone()
                .or_else(|| (has_text && !prep.frames.is_empty()).then_some(prep.frames)),
            ref_speaker: Some(prep.speaker),
        }
    }
}

impl Engine for QwenEngine {
    fn voice_names(&self) -> Vec<String> {
        self.voices.keys().cloned().collect()
    }

    fn register_voice(
        &mut self,
        name: &str,
        reference_audio: &Path,
        reference_text: Option<&str>,
    ) -> Result<()> {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Err(eng("empty voice name"));
        }
        let spec = CloneSpec {
            wav: reference_audio.to_path_buf(),
            text: reference_text.map(str::to_owned),
        };
        self.voices.insert(key.clone(), Some(spec));
        // A desktop worker registers a voice again after every restart. Check
        // the content-keyed .prep sidecar before running either neural encoder.
        self.tts.forget_recording(reference_audio);
        let voice = self.prepared(self.resolve(&key)?);
        if let Err(e) = self.tts.prepare_voice(&voice) {
            self.voices.remove(&key);
            return Err(eng(e));
        }
        Ok(())
    }

    fn synthesize(
        &mut self,
        req: &SynthRequest,
        sink: &mut dyn FnMut(AudioChunk) -> bool,
    ) -> Result<SynthStats> {
        let voice = self.prepared(self.resolve(&req.voice.name)?);
        let mut params = self.params.clone();
        params.seed = match req.seed {
            Some(s) => s as i64,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(42, |d| (d.as_nanos() & 0x7fff_ffff) as i64),
        };
        params.language = language_name(&req.language);
        let mut stats = SynthStats::default();
        for unit in split_units(&req.text, DEFAULT_MAX_CHARS) {
            // Dynamic runaway guard: bound max_new proportionally to unit length (~12 Hz frames,
            // ~15 chars/sec speech -> ~0.80 frames/char, bounded to 1.5x + 48f margin) so a missed
            // EOS on any voice can never burn minutes or exceed ~11s on a single-sentence verse.
            let mut unit_params = params.clone();
            let est_frames = (unit.chars().count() * 3 / 2 + 48).clamp(72, 420);
            unit_params.max_new = unit_params.max_new.min(est_frames);
            let mut stopped = false;
            let s = self
                .tts
                .synthesize(&unit, &voice, &unit_params, |c: QChunk| {
                    let n = c.samples.len();
                    let ok = sink(AudioChunk {
                        samples: c.samples,
                        sample_rate: c.sample_rate,
                    });
                    stats.chunks += 1;
                    stats.samples += n;
                    if !ok {
                        stopped = true;
                    }
                    ok
                })
                .map_err(eng)?;
            for (name, ms) in [
                ("ref", s.ref_ms),
                ("prefill", s.prefill_ms),
                ("talker", s.talker_ms),
                ("predictor", s.predictor_ms),
                ("codec", s.codec_ms),
                ("first_audio", s.first_audio_ms),
                ("total", s.total_ms),
            ] {
                match stats.timings_ms.iter_mut().find(|(n, _)| n == name) {
                    Some((_, acc)) if name != "first_audio" => *acc += ms,
                    Some(_) => {}
                    None => stats.timings_ms.push((name.to_string(), ms)),
                }
            }
            stats.stops.push(
                match s.stop {
                    Stop::Eos => "eos",
                    Stop::MaxNew => "max_new",
                    Stop::Cancelled => "cancelled",
                }
                .to_string(),
            );
            if stopped || s.stop == Stop::Cancelled {
                stats.cancelled = true;
                break;
            }
        }
        Ok(stats)
    }
}
