use std::sync::Arc;

use metanoia_state::{Action, Verse};

/// Sends actions back into the runtime. Safe to call from any thread, including
/// from a sink's own playback thread after `synthesize` has returned.
pub type Emitter = Arc<dyn Fn(Action) + Send + Sync>;

/// TTS backend. The runtime forwards audio effects here.
///
/// `synthesize` reports progress through `emit` (`TtsVerseStarted` per verse, then
/// `TtsFinished`). `stop`, `pause` and `resume` run synchronously on the thread that
/// dispatched the action, so they are ordered with respect to each other.
pub trait AudioSink: Send + Sync {
    fn synthesize(&self, verses: Vec<Verse>, voice: String, emit: Emitter);
    fn stop(&self) {}
    fn pause(&self) {}
    fn resume(&self) {}
}

/// Default sink for tests and headless runs: no audio, instant verse events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopAudio;

impl AudioSink for NoopAudio {
    fn synthesize(&self, verses: Vec<Verse>, _voice: String, emit: Emitter) {
        for verse in &verses {
            emit(Action::TtsVerseStarted {
                number: verse.number,
            });
        }
        emit(Action::TtsFinished);
    }
}
