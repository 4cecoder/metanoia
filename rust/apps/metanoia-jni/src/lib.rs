//! JNI bridge between the Android client (Compose/M3 UI) and the Rust core.
//!
//! The Kotlin side only renders `State` and sends `Action`s as JSON. Everything
//! else (DB access, effects, pack verification) happens in the Rust crates this
//! one depends on. The layout is:
//!
//! - `error`: `JniError` and the Java exception class each variant maps to.
//! - `core_thread`: owns each `Runtime` on its own thread and serves commands over a channel.
//! - `handles`: the registry that turns a core into an opaque `jlong`.
//! - `packs`: OBB pack discovery, verification and content DB extraction.
//! - `jni_api`: the `extern "system"` shims. They only marshal arguments.
//!
//! The logic modules are plain Rust and are tested on the host.

// FFI is the only reason this crate uses unsafe. The workspace denies `unsafe_code`
// because most crates have no business with raw pointers; JNI entry points are
// `extern "system"` functions, so this crate opts out of that lint.
#![allow(unsafe_code)]

pub mod books;
pub mod core_thread;
pub mod downloads;
pub mod error;
pub mod handles;
mod jni_api;
pub mod lan_diag;
pub mod packs;
pub mod qwen4_jni;
pub mod qwen_tts;
pub mod speech;
pub mod update;
