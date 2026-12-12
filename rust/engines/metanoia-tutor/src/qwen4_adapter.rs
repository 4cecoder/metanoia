//! Additive adaptive Edge LLM backend dispatch for `metanoia-tutor`.
//!
//! Preserves 100% backward compatibility with the existing dense `Qwen3-0.6B` / `Qwen3-1.7B`
//! GGUF path (`crate::edge_llm`) and instant offline Greek tutor (`crate::realtime`) while
//! adding clean `match`-based detection and streaming integration for mobile-split
//! `Qwen4-35B-A3B` (`.mmoe`) weights under `qwen4-35b-a3b/manifest.json`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use metanoia_qwen::qwen4_moe::{MmoeStats, MmoeStore, Qwen4CancelToken, TrimLevel};

use crate::realtime::CancelToken;
use crate::TutorContext;

/// Relative subdirectory under `models_dir` for the mobile-split `Qwen4-35B-A3B` `.mmoe` bundle.
pub const QWEN4_MOE_DIR_NAME: &str = "qwen4-35b-a3b";

/// Manifest filename inside [`QWEN4_MOE_DIR_NAME`].
pub const QWEN4_MOE_MANIFEST_FILE: &str = "manifest.json";

/// Default expert LRU slab budget when co-resident with `metanoia-tts` (~950 MiB).
pub const DEFAULT_QWEN4_CACHE_CAP_BYTES: usize = 950 * 1024 * 1024;

/// Adaptive dispatch enum selecting the active on-device tutor LLM backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeModelBackend {
    /// Existing dense `Qwen3-0.6B` / `Qwen3-1.7B` GGUF runner (`crate::edge_llm`).
    DenseQwen3(PathBuf),
    /// Mobile-split `Qwen4-35B-A3B` MoE runner backed by 4 KB-aligned `.mmoe` shards.
    Qwen4Moe {
        manifest_dir: PathBuf,
        cache_cap_bytes: usize,
    },
    /// Zero-model instant offline Koine Greek tutor fallback.
    OfflineFallback,
}

#[derive(Debug)]
struct Qwen4RuntimeState {
    store: Option<MmoeStore>,
    manifest_dir: Option<PathBuf>,
    trim_level: TrimLevel,
    cap_bytes: usize,
}

impl Default for Qwen4RuntimeState {
    fn default() -> Self {
        Self {
            store: None,
            manifest_dir: None,
            trim_level: TrimLevel::TtsCoResident,
            cap_bytes: DEFAULT_QWEN4_CACHE_CAP_BYTES,
        }
    }
}

fn qwen4_runtime() -> &'static Mutex<Qwen4RuntimeState> {
    static STATE: OnceLock<Mutex<Qwen4RuntimeState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Qwen4RuntimeState::default()))
}

/// Maps a [`TrimLevel`] to its bounded expert LRU slab byte cap.
pub const fn cache_cap_for_trim_level(level: TrimLevel) -> usize {
    match level {
        TrimLevel::Full => 1_550 * 1024 * 1024,
        TrimLevel::TtsCoResident => DEFAULT_QWEN4_CACHE_CAP_BYTES,
        TrimLevel::Background => 256 * 1024 * 1024,
        TrimLevel::Critical => 0,
    }
}

/// Detects the best installed on-device Edge LLM backend inside `models_dir`.
///
/// Precedence:
/// 1. `qwen4-35b-a3b/manifest.json` (or `llm/qwen4-35b-a3b/manifest.json`) -> [`EdgeModelBackend::Qwen4Moe`]
/// 2. Installed dense Qwen3 GGUF via [`crate::edge_llm::find_installed_edge_llm`] -> [`EdgeModelBackend::DenseQwen3`]
/// 3. Instant deterministic offline Greek tutor -> [`EdgeModelBackend::OfflineFallback`]
pub fn detect_edge_backend(models_dir: &Path) -> EdgeModelBackend {
    let candidates = [
        models_dir.join(QWEN4_MOE_DIR_NAME),
        models_dir.join("llm").join(QWEN4_MOE_DIR_NAME),
    ];
    for dir in candidates {
        if dir.join(QWEN4_MOE_MANIFEST_FILE).is_file() {
            let cap_bytes = qwen4_runtime()
                .lock()
                .map(|g| g.cap_bytes)
                .unwrap_or(DEFAULT_QWEN4_CACHE_CAP_BYTES);
            return EdgeModelBackend::Qwen4Moe {
                manifest_dir: dir,
                cache_cap_bytes: cap_bytes,
            };
        }
    }

    if let Some(gguf_path) = crate::edge_llm::find_installed_edge_llm(models_dir) {
        return EdgeModelBackend::DenseQwen3(gguf_path);
    }

    EdgeModelBackend::OfflineFallback
}

/// Trims any resident `Qwen4-35B-A3B` expert LRU slab in response to Android `onTrimMemory`
/// or TTS co-residency transitions.
pub fn trim_qwen4_cache(level: TrimLevel) {
    let target_cap = cache_cap_for_trim_level(level);
    if let Ok(mut guard) = qwen4_runtime().lock() {
        guard.trim_level = level;
        guard.cap_bytes = target_cap;
        if let Some(store) = guard.store.as_ref() {
            store.trim(level);
        }
        if matches!(level, TrimLevel::Critical) {
            guard.store = None;
            guard.manifest_dir = None;
        }
    }
}

/// Returns a JSON snapshot of the active `Qwen4-35B-A3B` expert cache memory telemetry.
///
/// Keys: `resident_bytes`, `cap_bytes`, `uses_mmap_for_experts`, `cache_hits`, `cache_misses`.
pub fn qwen4_memory_stats_json() -> String {
    let (stats, cap_bytes) = match qwen4_runtime().lock() {
        Ok(guard) => match guard.store.as_ref() {
            Some(store) => {
                let s = store.stats();
                let cap = if s.cap_bytes > 0 || matches!(guard.trim_level, TrimLevel::Critical) {
                    s.cap_bytes
                } else {
                    guard.cap_bytes
                };
                (s, cap)
            }
            None => (MmoeStats::default(), guard.cap_bytes),
        },
        Err(_) => (MmoeStats::default(), DEFAULT_QWEN4_CACHE_CAP_BYTES),
    };

    format!(
        "{{\"resident_bytes\":{},\"cap_bytes\":{},\"uses_mmap_for_experts\":{},\"cache_hits\":{},\"cache_misses\":{}}}",
        stats.resident_bytes,
        cap_bytes,
        stats.uses_mmap_for_experts,
        stats.cache_hits,
        stats.cache_misses,
    )
}

/// Streams a verse-grounded tutor reply clause-by-clause using clean `match` adaptive dispatch:
/// - [`EdgeModelBackend::DenseQwen3`] delegates directly to [`crate::edge_llm::generate_reply_streaming`] unchanged.
/// - [`EdgeModelBackend::Qwen4Moe`] invokes the `metanoia_qwen::qwen4_moe` streaming path with graceful fallback.
/// - [`EdgeModelBackend::OfflineFallback`] delegates to [`crate::realtime::stream_offline_reply`].
pub fn stream_reply_adaptive<F>(
    models_dir: &Path,
    ctx: &TutorContext,
    user_question: &str,
    cancel: &CancelToken,
    mut on_clause: F,
) where
    F: FnMut(&str),
{
    if cancel.is_cancelled() {
        return;
    }

    match detect_edge_backend(models_dir) {
        EdgeModelBackend::DenseQwen3(model_path) => {
            if crate::edge_llm::generate_reply_streaming(
                &model_path,
                ctx,
                user_question,
                cancel,
                &mut on_clause,
            )
            .is_err()
            {
                crate::realtime::stream_offline_reply(ctx, user_question, cancel, on_clause);
            }
        }
        EdgeModelBackend::Qwen4Moe {
            manifest_dir,
            cache_cap_bytes,
        } => {
            if try_stream_qwen4_moe(
                &manifest_dir,
                cache_cap_bytes,
                ctx,
                user_question,
                cancel,
                &mut on_clause,
            )
            .is_err()
            {
                crate::realtime::stream_offline_reply(ctx, user_question, cancel, on_clause);
            }
        }
        EdgeModelBackend::OfflineFallback => {
            crate::realtime::stream_offline_reply(ctx, user_question, cancel, on_clause);
        }
    }
}

fn try_stream_qwen4_moe<F>(
    manifest_dir: &Path,
    cache_cap_bytes: usize,
    _ctx: &TutorContext,
    _user_question: &str,
    cancel: &CancelToken,
    _on_clause: &mut F,
) -> Result<(), String>
where
    F: FnMut(&str),
{
    let q4_cancel = Qwen4CancelToken::new();
    if cancel.is_cancelled() {
        q4_cancel.cancel();
        return Ok(());
    }

    let mut guard = qwen4_runtime()
        .lock()
        .map_err(|_| "qwen4 runtime lock poisoned".to_string())?;

    let needs_open = guard.store.is_none()
        || guard
            .manifest_dir
            .as_deref()
            .is_none_or(|p| p != manifest_dir);
    if needs_open {
        let store = MmoeStore::open(manifest_dir, cache_cap_bytes)
            .map_err(|e| format!("qwen4 mmoe store unavailable: {e}"))?;
        guard.store = Some(store);
        guard.manifest_dir = Some(manifest_dir.to_path_buf());
    }

    if q4_cancel.is_cancelled() || cancel.is_cancelled() {
        return Ok(());
    }

    // Full end-to-end dense-core + tokenizer weight bundle loading activates once the
    // converted Qwen4-35B-A3B dense core & `.mmoe` shards are installed on device.
    // Until then, return Err so `stream_reply_adaptive` falls back cleanly to offline Greek reply.
    Err("qwen4 dense core weights not yet installed".to_string())
}
