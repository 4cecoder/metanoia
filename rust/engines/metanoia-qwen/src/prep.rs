//! Saved voice preparation (`<clip>.prep`): the speaker x-vector and the reference codec
//! frames of a clone voice, so a voice is prepared once instead of on every launch.
//! The file carries a hash of the clip bytes and its transcript; a re-cut clip or an
//! edited transcript no longer matches and is prepared again.

use std::path::Path;

use crate::generate::FRAME_CODES;
use crate::pipeline::Frame;

const MAGIC: &[u8; 8] = b"MTPREP01";

/// A prepared clone voice.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub speaker: Vec<f32>,
    pub frames: Vec<Frame>,
}

/// FNV-1a 64 over the clip bytes, a separator, and the trimmed transcript.
pub fn voice_key(wav: &[u8], text: Option<&str>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(wav);
    eat(&[0xff]);
    eat(text.map(str::trim).unwrap_or_default().as_bytes());
    h
}

/// Serializes `prep` for `key`.
pub fn encode(key: u64, prep: &Prepared) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(32 + prep.speaker.len() * 4 + prep.frames.len() * FRAME_CODES * 4);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&key.to_le_bytes());
    out.extend_from_slice(&(prep.speaker.len() as u32).to_le_bytes());
    for v in &prep.speaker {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(prep.frames.len() as u32).to_le_bytes());
    for f in &prep.frames {
        for c in f {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    out
}

/// Parses a prep file; `None` when it is malformed or was made for another clip/transcript.
pub fn decode(bytes: &[u8], key: u64) -> Option<Prepared> {
    let mut at = 0usize;
    let mut take = |n: usize| {
        let s = bytes.get(at..at + n)?;
        at += n;
        Some(s)
    };
    if take(8)? != MAGIC {
        return None;
    }
    let u64_le = |s: &[u8]| u64::from_le_bytes(s.try_into().unwrap_or([0; 8]));
    let u32_le = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap_or([0; 4]));
    if u64_le(take(8)?) != key {
        return None;
    }
    let n = u32_le(take(4)?) as usize;
    let mut speaker = Vec::with_capacity(n);
    for _ in 0..n {
        speaker.push(f32::from_le_bytes(take(4)?.try_into().ok()?));
    }
    let t = u32_le(take(4)?) as usize;
    let mut frames = Vec::with_capacity(t);
    for _ in 0..t {
        let mut f = [0u32; FRAME_CODES];
        for c in &mut f {
            *c = u32_le(take(4)?);
        }
        frames.push(f);
    }
    (at == bytes.len()).then_some(Prepared { speaker, frames })
}

/// The prep file beside `wav`.
pub fn path_for(wav: &Path) -> std::path::PathBuf {
    let mut p = wav.as_os_str().to_owned();
    p.push(".prep");
    p.into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn sample() -> Prepared {
        let mut f = [0u32; FRAME_CODES];
        f[0] = 7;
        f[FRAME_CODES - 1] = 2047;
        Prepared {
            speaker: vec![0.5, -1.25, 3.0],
            frames: vec![f, [1; FRAME_CODES]],
        }
    }

    #[test]
    fn round_trips_for_the_same_clip_and_transcript() {
        let key = voice_key(b"RIFFwav", Some("Look around"));
        assert_eq!(decode(&encode(key, &sample()), key), Some(sample()));
    }

    #[test]
    fn a_recut_clip_or_new_transcript_invalidates_it() {
        let key = voice_key(b"RIFFwav", Some("Look around"));
        let bytes = encode(key, &sample());
        assert_eq!(
            decode(&bytes, voice_key(b"RIFFwav2", Some("Look around"))),
            None
        );
        assert_eq!(
            decode(&bytes, voice_key(b"RIFFwav", Some("Look around!"))),
            None
        );
        assert_eq!(voice_key(b"w", Some(" t ")), voice_key(b"w", Some("t")));
    }

    #[test]
    fn truncated_or_foreign_files_are_rejected() {
        let key = voice_key(b"w", None);
        let bytes = encode(key, &sample());
        assert_eq!(decode(&bytes[..bytes.len() - 1], key), None);
        assert_eq!(decode(b"not a prep file", key), None);
        let mut extra = bytes.clone();
        extra.push(0);
        assert_eq!(decode(&extra, key), None);
    }
}
