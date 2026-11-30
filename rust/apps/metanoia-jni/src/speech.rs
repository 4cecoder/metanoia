//! Narration on Android: the runtime's `AudioSink` hands verses to the platform speech
//! engine through a Kotlin `Speaker`. Rust still owns what is read, in which order, and
//! the play/pause/stop state; Kotlin reports progress back as `tts_verse_started` /
//! `tts_finished` actions.

use std::sync::{Arc, Mutex};

use metanoia_runtime::{AudioSink, Emitter};
use metanoia_state::{Action, Verse};

/// Platform calls: `speak(json)` with `{"voice":..,"verses":[{"number":n,"text":..}]}`,
/// then `stop`, `pause`, `resume`.
pub trait Speaker: Send + Sync {
    fn speak(&self, json: &str);
    fn stop(&self);
    fn pause(&self);
    fn resume(&self);
}

/// The sink installed in the Android runtime. Without a speaker (not yet attached) a
/// request finishes at once, so the state never sticks in "synthesizing".
#[derive(Default)]
pub struct PlatformSpeech {
    speaker: Mutex<Option<Arc<dyn Speaker>>>,
}

impl std::fmt::Debug for PlatformSpeech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let attached = self.speaker.lock().map(|s| s.is_some()).unwrap_or(false);
        f.debug_struct("PlatformSpeech")
            .field("attached", &attached)
            .finish()
    }
}

impl PlatformSpeech {
    pub fn set_speaker(&self, speaker: Option<Arc<dyn Speaker>>) {
        if let Ok(mut slot) = self.speaker.lock() {
            *slot = speaker;
        }
    }

    fn current(&self) -> Option<Arc<dyn Speaker>> {
        self.speaker.lock().ok().and_then(|s| s.clone())
    }
}

/// The JSON handed to `Speaker::speak`.
pub fn speak_json(verses: &[Verse], voice: &str) -> String {
    serde_json::json!({
        "voice": voice,
        "verses": verses
            .iter()
            .map(|v| serde_json::json!({"number": v.number, "text": v.text}))
            .collect::<Vec<_>>(),
    })
    .to_string()
}

impl AudioSink for PlatformSpeech {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter) {
        match self.current() {
            Some(speaker) if !verses.is_empty() => speaker.speak(&speak_json(&verses, &voice)),
            _ => emit(Action::TtsFinished),
        }
    }

    fn stop(&self) {
        if let Some(s) = self.current() {
            s.stop();
        }
    }

    fn pause(&self) {
        if let Some(s) = self.current() {
            s.pause();
        }
    }

    fn resume(&self) {
        if let Some(s) = self.current() {
            s.resume();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[derive(Default)]
    struct Fake(Mutex<Vec<String>>);
    impl Speaker for Fake {
        fn speak(&self, json: &str) {
            self.0.lock().unwrap().push(json.to_string());
        }
        fn stop(&self) {
            self.0.lock().unwrap().push("stop".into());
        }
        fn pause(&self) {
            self.0.lock().unwrap().push("pause".into());
        }
        fn resume(&self) {
            self.0.lock().unwrap().push("resume".into());
        }
    }

    fn verse(n: u16, t: &str) -> Verse {
        Verse {
            number: n,
            text: t.into(),
        }
    }

    #[test]
    fn without_a_speaker_narration_finishes_at_once() {
        let sink = PlatformSpeech::default();
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        sink.synthesize(
            vec![verse(1, "a")],
            "v".into(),
            Arc::new(move |a| g.lock().unwrap().push(a)),
        );
        assert_eq!(*got.lock().unwrap(), vec![Action::TtsFinished]);
    }

    #[test]
    fn verses_and_controls_reach_the_speaker() {
        let sink = PlatformSpeech::default();
        let fake = Arc::new(Fake::default());
        sink.set_speaker(Some(fake.clone()));
        sink.synthesize(
            vec![verse(3, "Ἐν ἀρχῇ"), verse(4, "b")],
            "system".into(),
            Arc::new(|_| {}),
        );
        sink.pause();
        sink.resume();
        sink.stop();
        let calls = fake.0.lock().unwrap().clone();
        assert_eq!(calls.len(), 4);
        let v: serde_json::Value = serde_json::from_str(&calls[0]).unwrap();
        assert_eq!(v["verses"][0]["number"], 3);
        assert_eq!(v["verses"][0]["text"], "Ἐν ἀρχῇ");
        assert_eq!(v["voice"], "system");
        assert_eq!(&calls[1..], ["pause", "resume", "stop"]);
    }
}
