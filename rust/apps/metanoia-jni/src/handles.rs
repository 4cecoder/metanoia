//! Opaque handles for core threads. Kotlin holds an `i64`; Rust holds the `CoreThread`.
//!
//! A table, not raw pointers: a stale or double-released handle becomes an
//! `InvalidHandle` error instead of a use-after-free.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use metanoia_runtime::Paths;

use crate::core_thread::{CoreThread, WakeFn};
use crate::error::JniError;

/// Maps ids to values. Each value has its own mutex, so one busy runtime
/// does not block the others, and the map lock is held only briefly.
pub struct HandleTable<T> {
    next: AtomicI64,
    slots: Mutex<BTreeMap<i64, Arc<T>>>,
}

impl<T> HandleTable<T> {
    pub const fn new() -> Self {
        Self {
            next: AtomicI64::new(1),
            slots: Mutex::new(BTreeMap::new()),
        }
    }

    /// Stores `value` and returns its id. Ids start at 1 and are never reused.
    pub fn insert(&self, value: T) -> i64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.slots).insert(id, Arc::new(value));
        id
    }

    /// Runs `f` with shared access to the value behind `id`.
    pub fn with<R>(&self, id: i64, f: impl FnOnce(&T) -> R) -> Result<R, JniError> {
        let slot = self.get(id)?;
        Ok(f(&slot))
    }

    fn get(&self, id: i64) -> Result<Arc<T>, JniError> {
        lock(&self.slots)
            .get(&id)
            .cloned()
            .ok_or(JniError::InvalidHandle(id))
    }

    /// Removes the value. The caller's last reference drops it.
    pub fn remove(&self, id: i64) -> Option<Arc<T>> {
        lock(&self.slots).remove(&id)
    }

    pub fn len(&self) -> usize {
        lock(&self.slots).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> fmt::Debug for HandleTable<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandleTable")
            .field("live", &self.len())
            .finish_non_exhaustive()
    }
}

/// Poisoned locks are recovered. Panics are caught at the shim and reported there.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The process-wide table of cores. One Android process normally holds one.
pub static CORES: HandleTable<CoreThread> = HandleTable::new();

/// Starts a core thread for `paths` and returns its handle.
pub fn open(table: &HandleTable<CoreThread>, paths: Paths) -> Result<i64, JniError> {
    Ok(table.insert(CoreThread::start(paths)?))
}

pub fn dispatch(
    table: &HandleTable<CoreThread>,
    id: i64,
    action_json: &str,
) -> Result<(), JniError> {
    table.with(id, |core| core.dispatch(action_json.to_string()))?
}

pub fn snapshot(table: &HandleTable<CoreThread>, id: i64) -> Result<String, JniError> {
    table.with(id, |core| core.snapshot())?
}

/// Applies finished worker results. True when the state changed.
pub fn poll(table: &HandleTable<CoreThread>, id: i64) -> Result<bool, JniError> {
    table.with(id, |core| core.poll())?
}

/// Installs `wake` as the wake callback. It runs on a worker thread whenever a result is ready.
pub fn set_waker(table: &HandleTable<CoreThread>, id: i64, wake: WakeFn) -> Result<(), JniError> {
    table.with(id, |core| core.set_waker(wake))?
}

/// Attaches the platform speech engine (`None` detaches it).
pub fn set_speaker(
    table: &HandleTable<CoreThread>,
    id: i64,
    speaker: Option<Arc<dyn crate::speech::Speaker>>,
) -> Result<(), JniError> {
    table.with(id, |core| core.set_speaker(speaker))
}

/// Attaches the PCM sink for in-process Qwen3 TTS (`None` detaches it).
pub fn set_pcm_sink(
    table: &HandleTable<CoreThread>,
    id: i64,
    sink: Option<Arc<dyn crate::qwen_tts::PcmSink>>,
) -> Result<(), JniError> {
    table.with(id, |core| core.set_pcm_sink(sink))
}

/// Configures in-process Qwen3 TTS for the given core handle.
pub fn configure_custom_tts(
    table: &HandleTable<CoreThread>,
    id: i64,
    enabled: bool,
    models_dir: std::path::PathBuf,
    voices_dir: std::path::PathBuf,
) -> Result<(), JniError> {
    table.with(id, |core| {
        core.configure_custom_tts(enabled, models_dir, voices_dir)
    })
}

/// Returns the last custom TTS error message (or empty string if none).
pub fn tts_last_error(table: &HandleTable<CoreThread>, id: i64) -> Result<String, JniError> {
    table.with(id, |core| core.tts_last_error().unwrap_or_default())
}

/// Returns live custom TTS generation telemetry as JSON.
pub fn tts_progress_json(table: &HandleTable<CoreThread>, id: i64) -> Result<String, JniError> {
    table.with(id, |core| core.tts_progress_json())
}

/// Stops the core thread and drops its runtime. The wake callback is replaced first,
/// so its Java reference is released and no further callbacks reach the Kotlin side.
pub fn close(table: &HandleTable<CoreThread>, id: i64) -> Result<(), JniError> {
    let core = table.remove(id).ok_or(JniError::InvalidHandle(id))?;
    let _ = core.set_waker(Box::new(|| {}));
    core.set_speaker(None);
    drop(core);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_start_at_one_and_are_not_reused() {
        let table = HandleTable::new();
        let a = table.insert("a");
        let b = table.insert("b");
        assert_eq!((a, b), (1, 2));
        assert!(table.remove(a).is_some());
        assert_eq!(table.insert("c"), 3);
    }

    #[test]
    fn stale_handle_is_invalid_not_ub() {
        let table = HandleTable::new();
        let id = table.insert(10u32);
        assert!(table.remove(id).is_some());
        assert_eq!(
            table.with(id, |v| *v).err(),
            Some(JniError::InvalidHandle(id))
        );
        assert!(table.remove(id).is_none());
        assert!(table.is_empty());
    }

    #[test]
    fn unknown_handle_zero_is_invalid() {
        let table: HandleTable<u8> = HandleTable::new();
        assert_eq!(
            table.with(0, |_| ()).err(),
            Some(JniError::InvalidHandle(0))
        );
    }
}
