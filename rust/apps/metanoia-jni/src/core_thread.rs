//! One OS thread owns each `Runtime`. JNI calls become commands on a channel.
//!
//! `Runtime` is not `Send` (its `Store` holds boxed subscribers), so it cannot
//! move between threads. Creating and dropping it on the owning thread keeps the
//! type system honest without an `unsafe impl Send`. Each command waits for its
//! reply, so the calling thread sees the same results as a direct call.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use metanoia_runtime::{Paths, Runtime};

use crate::error::{from_runtime, JniError};

/// Wake callback. Invoked from a runtime worker thread, never from the core thread.
pub type WakeFn = Box<dyn Fn() + Send + Sync>;

enum Cmd {
    Dispatch {
        json: String,
        reply: Sender<Result<(), JniError>>,
    },
    Snapshot {
        reply: Sender<String>,
    },
    Poll {
        reply: Sender<bool>,
    },
    SetWaker {
        wake: WakeFn,
        reply: Sender<()>,
    },
    Shutdown,
}

/// Handle to a running core thread. Dropping it stops the thread and drops the runtime.
pub struct CoreThread {
    tx: Sender<Cmd>,
    speech: std::sync::Arc<crate::speech::PlatformSpeech>,
    join: Option<JoinHandle<()>>,
}

impl CoreThread {
    /// Opens the DBs and starts the thread. Returns once the runtime is ready or has failed.
    pub fn start(paths: Paths) -> Result<Self, JniError> {
        let (tx, rx) = channel();
        let (ready_tx, ready_rx) = channel();
        let speech = std::sync::Arc::new(crate::speech::PlatformSpeech::default());
        let sink = speech.clone();
        let join = std::thread::Builder::new()
            .name("metanoia-core".into())
            .spawn(move || run(paths, sink, rx, ready_tx))
            .map_err(|e| JniError::Init(format!("cannot start core thread: {e}")))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx,
                speech,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(JniError::Init("core thread exited during startup".into()))
            }
        }
    }

    fn request<R>(&self, make: impl FnOnce(Sender<R>) -> Cmd) -> Result<R, JniError> {
        let (reply_tx, reply_rx) = channel();
        self.tx
            .send(make(reply_tx))
            .map_err(|_| JniError::Runtime("core thread is not running".into()))?;
        reply_rx
            .recv()
            .map_err(|_| JniError::Runtime("core thread stopped".into()))
    }

    pub fn dispatch(&self, json: String) -> Result<(), JniError> {
        self.request(|reply| Cmd::Dispatch { json, reply })?
    }

    pub fn snapshot(&self) -> Result<String, JniError> {
        self.request(|reply| Cmd::Snapshot { reply })
    }

    pub fn poll(&self) -> Result<bool, JniError> {
        self.request(|reply| Cmd::Poll { reply })
    }

    pub fn set_waker(&self, wake: WakeFn) -> Result<(), JniError> {
        self.request(|reply| Cmd::SetWaker { wake, reply })
    }

    /// Attaches (or with `None` detaches) the platform speech engine used for narration.
    pub fn set_speaker(&self, speaker: Option<std::sync::Arc<dyn crate::speech::Speaker>>) {
        self.speech.set_speaker(speaker);
    }

    /// Attaches (or detaches) the Kotlin `AudioTrack` PCM sink for in-process Qwen3 TTS.
    pub fn set_pcm_sink(&self, sink: Option<std::sync::Arc<dyn crate::qwen_tts::PcmSink>>) {
        self.speech.set_pcm_sink(sink);
    }

    /// Switches narration between Android system TTS and in-process Qwen3 TTS.
    pub fn configure_custom_tts(
        &self,
        enabled: bool,
        models_dir: std::path::PathBuf,
        voices_dir: std::path::PathBuf,
    ) {
        self.speech
            .configure_custom_tts(enabled, models_dir, voices_dir);
    }

    /// Last custom TTS error, if any.
    pub fn tts_last_error(&self) -> Option<String> {
        self.speech.last_error()
    }

    /// Live custom TTS generation telemetry as JSON.
    pub fn tts_progress_json(&self) -> String {
        self.speech.progress_json()
    }
}

impl Drop for CoreThread {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(
    paths: Paths,
    speech: std::sync::Arc<crate::speech::PlatformSpeech>,
    rx: Receiver<Cmd>,
    ready: Sender<Result<(), JniError>>,
) {
    let mut rt = match Runtime::with_audio(paths, speech) {
        Ok(mut rt) => {
            rt.set_integrations(std::sync::Arc::new(crate::update::AndroidIntegrations));
            let _ = ready.send(Ok(()));
            rt
        }
        Err(e) => {
            let _ = ready.send(Err(JniError::Init(e.to_string())));
            return;
        }
    };
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Dispatch { json, reply } => {
                let _ = reply.send(rt.dispatch_json(&json).map_err(from_runtime));
            }
            Cmd::Snapshot { reply } => {
                let _ = reply.send(rt.snapshot_json());
            }
            Cmd::Poll { reply } => {
                let _ = reply.send(rt.poll());
            }
            Cmd::SetWaker { wake, reply } => {
                rt.set_waker(wake);
                let _ = reply.send(());
            }
            Cmd::Shutdown => break,
        }
    }
}

impl std::fmt::Debug for CoreThread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreThread").finish_non_exhaustive()
    }
}
