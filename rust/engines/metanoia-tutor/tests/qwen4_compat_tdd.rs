#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Explicit backward-compatibility and adaptive dispatch TDD suite for `qwen4_adapter`.
//!
//! Proves:
//! 1. `detect_edge_backend` selects `DenseQwen3` when `Qwen3-0.6B-Q4_K_M.gguf` is present,
//!    `Qwen4Moe` when `qwen4-35b-a3b/manifest.json` is present, and `OfflineFallback` on an empty dir.
//! 2. Existing dense/offline APIs (`edge_llm::find_installed_edge_llm`, `offline_greek_reply`,
//!    `realtime::stream_offline_reply`) remain 100% callable and passing.
//! 3. `trim_qwen4_cache` handles all 4 `TrimLevel` variants cleanly without panicking and
//!    `qwen4_memory_stats_json` emits valid JSON with expected fields.
//! 4. `stream_reply_adaptive` streams grounded spoken clauses across backends and honors cancellation.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use metanoia_qwen::qwen4_moe::TrimLevel;
use metanoia_tutor::edge_llm::find_installed_edge_llm;
use metanoia_tutor::qwen4_adapter::{
    detect_edge_backend, qwen4_memory_stats_json, stream_reply_adaptive, trim_qwen4_cache,
    EdgeModelBackend, QWEN4_MOE_DIR_NAME, QWEN4_MOE_MANIFEST_FILE,
};
use metanoia_tutor::realtime::{stream_offline_reply, CancelToken};
use metanoia_tutor::{offline_greek_reply, TutorContext, TutorWord};

struct TempTestDir {
    path: PathBuf,
}

impl TempTestDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "metanoia_tutor_qwen4_compat_{label}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn john_3_16_ctx() -> TutorContext {
    TutorContext {
        reference: "John 3:16".into(),
        verse_text: "For God so loved the world, that he gave his only begotten Son.".into(),
        words: vec![
            TutorWord {
                original: "ἠγάπησεν".into(),
                transliteration: "egapesen".into(),
                lemma: "ἀγαπάω".into(),
                strongs: "G25".into(),
                morph: "V-AAI-3S".into(),
                gloss: "loved".into(),
                definition: "to love with steadfast, self-giving devotion".into(),
            },
            TutorWord {
                original: "κόσμον".into(),
                transliteration: "kosmon".into(),
                lemma: "κόσμος".into(),
                strongs: "G2889".into(),
                morph: "N-ASM".into(),
                gloss: "world".into(),
                definition: "the ordered universe or humanity".into(),
            },
        ],
    }
}

#[test]
fn detect_edge_backend_selects_offline_dense_qwen3_and_qwen4_moe() {
    // 1. Empty directory -> OfflineFallback
    let empty_dir = TempTestDir::new("empty");
    assert_eq!(
        detect_edge_backend(empty_dir.path()),
        EdgeModelBackend::OfflineFallback
    );

    // 2. Dense Qwen3-0.6B-Q4_K_M.gguf present -> DenseQwen3
    let dense_dir = TempTestDir::new("dense_qwen3");
    let gguf_path = dense_dir.path().join("Qwen3-0.6B-Q4_K_M.gguf");
    fs::write(&gguf_path, b"GGUF").expect("write dummy gguf");
    assert_eq!(
        detect_edge_backend(dense_dir.path()),
        EdgeModelBackend::DenseQwen3(gguf_path.clone())
    );

    // 3. qwen4-35b-a3b/manifest.json present -> Qwen4Moe (even if dense GGUF is also present)
    let moe_subdir = dense_dir.path().join(QWEN4_MOE_DIR_NAME);
    fs::create_dir_all(&moe_subdir).expect("create qwen4 subdir");
    fs::write(moe_subdir.join(QWEN4_MOE_MANIFEST_FILE), b"{}").expect("write manifest");
    match detect_edge_backend(dense_dir.path()) {
        EdgeModelBackend::Qwen4Moe {
            manifest_dir,
            cache_cap_bytes,
        } => {
            assert_eq!(manifest_dir, moe_subdir);
            assert!(cache_cap_bytes <= 1_550 * 1024 * 1024);
        }
        other => panic!("expected Qwen4Moe backend, got {other:?}"),
    }
}

#[test]
fn existing_dense_and_offline_tutor_apis_remain_100_percent_compatible() {
    let dir = TempTestDir::new("compat_old_apis");
    assert_eq!(find_installed_edge_llm(dir.path()), None);

    let gguf_path = dir.path().join("Qwen3-0.6B-Q4_K_M.gguf");
    fs::write(&gguf_path, b"GGUF").expect("write dummy gguf");
    assert_eq!(find_installed_edge_llm(dir.path()), Some(gguf_path));

    let ctx = john_3_16_ctx();
    let offline = offline_greek_reply(&ctx, "Break down the grammar");
    assert!(offline.contains("aorist active indicative"), "{offline}");
    assert!(offline.contains("egapesen"), "{offline}");

    let cancel = CancelToken::new();
    let mut streamed = Vec::new();
    stream_offline_reply(&ctx, "Pronounce the Greek", &cancel, |clause| {
        streamed.push(clause.to_owned());
    });
    assert!(!streamed.is_empty(), "expected streamed offline clauses");
    let joined = streamed.join(" ");
    assert!(joined.contains("egapesen"), "{joined}");
    assert!(joined.contains("kosmon"), "{joined}");
}

#[test]
fn trim_qwen4_cache_handles_all_four_trim_levels_without_panicking() {
    for level in [
        TrimLevel::Full,
        TrimLevel::TtsCoResident,
        TrimLevel::Background,
        TrimLevel::Critical,
    ] {
        trim_qwen4_cache(level);
        let stats_json = qwen4_memory_stats_json();
        assert!(
            stats_json.contains("\"resident_bytes\":"),
            "missing resident_bytes: {stats_json}"
        );
        assert!(
            stats_json.contains("\"cap_bytes\":"),
            "missing cap_bytes: {stats_json}"
        );
        assert!(
            stats_json.contains("\"uses_mmap_for_experts\":false"),
            "experts must never use mmap: {stats_json}"
        );
        assert!(
            stats_json.contains("\"cache_hits\":"),
            "missing cache_hits: {stats_json}"
        );
        assert!(
            stats_json.contains("\"cache_misses\":"),
            "missing cache_misses: {stats_json}"
        );
    }

    // Restore sensible co-resident default after Critical test.
    trim_qwen4_cache(TrimLevel::TtsCoResident);
}

#[test]
fn stream_reply_adaptive_falls_back_gracefully_and_respects_cancel() {
    let ctx = john_3_16_ctx();

    // 1. OfflineFallback on empty directory
    let empty_dir = TempTestDir::new("adaptive_empty");
    let cancel = CancelToken::new();
    let mut clauses = Vec::new();
    stream_reply_adaptive(
        empty_dir.path(),
        &ctx,
        "What does kosmon mean?",
        &cancel,
        |c| clauses.push(c.to_owned()),
    );
    assert!(!clauses.is_empty());
    assert!(clauses.join(" ").contains("kosmon"));

    // 2. Qwen4Moe manifest without full weights falls back cleanly to offline reply
    let moe_dir = TempTestDir::new("adaptive_moe_stub");
    let moe_subdir = moe_dir.path().join(QWEN4_MOE_DIR_NAME);
    fs::create_dir_all(&moe_subdir).expect("create qwen4 subdir");
    fs::write(moe_subdir.join(QWEN4_MOE_MANIFEST_FILE), b"{}").expect("write manifest");
    let mut moe_clauses = Vec::new();
    stream_reply_adaptive(
        moe_dir.path(),
        &ctx,
        "Break down the grammar",
        &cancel,
        |c| moe_clauses.push(c.to_owned()),
    );
    assert!(!moe_clauses.is_empty());
    assert!(moe_clauses.join(" ").contains("aorist active indicative"));

    // 3. Pre-cancelled token emits zero clauses
    let pre_cancelled = CancelToken::new();
    pre_cancelled.cancel();
    let mut cancelled_clauses = Vec::new();
    stream_reply_adaptive(
        empty_dir.path(),
        &ctx,
        "Break down the grammar",
        &pre_cancelled,
        |c| cancelled_clauses.push(c.to_owned()),
    );
    assert!(cancelled_clauses.is_empty());
}
