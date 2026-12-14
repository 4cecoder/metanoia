//! Additive JNI bridge for `Qwen4-35B-A3B` mobile MoE cache trimming, memory telemetry,
//! and adaptive Edge LLM spoken replies (`com.bytecats.metanoia.bridge.NativeCore`).
//!
//! Never modifies or replaces existing `nativeGreekTutorReply` or dense `Qwen3` paths.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jstring};
use jni::JNIEnv;
use metanoia_qwen::qwen4_moe::TrimLevel;
use metanoia_tutor::qwen4_adapter::{
    qwen4_memory_stats_json, stream_reply_adaptive, trim_qwen4_cache,
};
use metanoia_tutor::realtime::CancelToken;
use metanoia_tutor::TutorContext;

use crate::error::JniError;

fn guarded<T>(
    env: &mut JNIEnv,
    default: T,
    f: impl FnOnce(&mut JNIEnv) -> Result<T, JniError>,
) -> T {
    match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(value)) => value,
        Ok(Err(err)) => {
            let _ = env.throw_new(err.java_class(), err.to_string());
            default
        }
        Err(_) => {
            let _ = env.throw_new(JniError::Panic.java_class(), JniError::Panic.to_string());
            default
        }
    }
}

fn read_string(env: &mut JNIEnv, s: &JString) -> Result<String, JniError> {
    Ok(env.get_string(s)?.into())
}

fn new_jstring(env: &mut JNIEnv, s: &str) -> Result<jstring, JniError> {
    Ok(env.new_string(s)?.into_raw())
}

/// Maps an Android `ComponentCallbacks2` trim level integer into a [`TrimLevel`] via clean `match`.
pub const fn map_android_trim_level(android_trim_level: i32) -> TrimLevel {
    match android_trim_level {
        80.. => TrimLevel::Critical,
        40..=79 => TrimLevel::Background,
        15..=39 => TrimLevel::TtsCoResident,
        _ => TrimLevel::Full,
    }
}

/// Pure-Rust adaptive Edge LLM reply helper backed by [`stream_reply_adaptive`].
pub fn edge_llm_reply_for_context(models_dir: &Path, ctx: &TutorContext, question: &str) -> String {
    let cancel = CancelToken::new();
    let mut clauses = Vec::new();
    stream_reply_adaptive(models_dir, ctx, question, &cancel, |clause| {
        if !clause.trim().is_empty() {
            clauses.push(clause.trim().to_owned());
        }
    });
    clauses.join(" ")
}

/// Trims the resident `Qwen4-35B-A3B` `.mmoe` expert LRU slab in response to Android `onTrimMemory`.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_bridge_NativeCore_nativeTrimLlmExpertCache(
    mut env: JNIEnv,
    _class: JClass,
    trim_level: jint,
) {
    guarded(&mut env, (), |_env| {
        let level = map_android_trim_level(trim_level);
        trim_qwen4_cache(level);
        Ok(())
    });
}

/// Returns JSON telemetry for the `Qwen4-35B-A3B` expert cache:
/// `resident_bytes`, `cap_bytes`, `uses_mmap_for_experts`, `cache_hits`, `cache_misses`.
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_bridge_NativeCore_nativeQwen4MemoryStatsJson(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let json = qwen4_memory_stats_json();
        new_jstring(env, &json)
    })
}

/// Adaptive on-device Edge LLM spoken reply (`Qwen4-35B-A3B` -> dense `Qwen3` -> offline Greek tutor).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_bridge_NativeCore_nativeEdgeLlmReply(
    mut env: JNIEnv,
    _class: JClass,
    models_dir: JString,
    context_json: JString,
    question: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &models_dir)?);
        let ctx_raw = read_string(env, &context_json)?;
        let q = read_string(env, &question)?;
        let ctx: TutorContext = serde_json::from_str(&ctx_raw).unwrap_or_default();
        let reply = edge_llm_reply_for_context(&dir, &ctx, &q);
        new_jstring(env, &reply)
    })
}

/// Configures or disables the optional remote Home GPU / Tailnet TTS server (`POST /v1/tts`).
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeSetRemoteServer(
    mut env: JNIEnv,
    _class: JClass,
    enabled: jboolean,
    url: JString,
) {
    guarded(&mut env, (), |env| {
        let url_str = read_string(env, &url)?;
        let target = if enabled != 0 && !url_str.trim().is_empty() {
            Some(url_str)
        } else {
            None
        };
        crate::qwen_tts::set_global_remote_server(target);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_android_trim_levels_cleanly() {
        assert_eq!(map_android_trim_level(0), TrimLevel::Full);
        assert_eq!(map_android_trim_level(10), TrimLevel::Full);
        assert_eq!(map_android_trim_level(15), TrimLevel::TtsCoResident);
        assert_eq!(map_android_trim_level(20), TrimLevel::TtsCoResident);
        assert_eq!(map_android_trim_level(40), TrimLevel::Background);
        assert_eq!(map_android_trim_level(60), TrimLevel::Background);
        assert_eq!(map_android_trim_level(80), TrimLevel::Critical);
        assert_eq!(map_android_trim_level(100), TrimLevel::Critical);
    }

    #[test]
    fn memory_stats_json_parses_with_expected_keys() {
        trim_qwen4_cache(TrimLevel::TtsCoResident);
        let raw = qwen4_memory_stats_json();
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        assert!(val.get("resident_bytes").is_some());
        assert!(val.get("cap_bytes").is_some());
        assert_eq!(
            val.get("uses_mmap_for_experts").and_then(|v| v.as_bool()),
            Some(false)
        );
        assert!(val.get("cache_hits").is_some());
        assert!(val.get("cache_misses").is_some());
    }
}
