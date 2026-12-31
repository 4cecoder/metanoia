//! `extern "system"` JNI entry points for `com.bytecats.metanoia.core.NativeCore`.
//!
//! Each shim converts arguments, calls the logic in `handles` or `packs`, and
//! turns an error into a Java exception. Panics are caught so they never unwind
//! into the JVM. The Kotlin side declares these as `@JvmStatic external fun`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use jni::objects::{GlobalRef, JClass, JObject, JString};
use jni::sys::{jboolean, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use metanoia_runtime::Paths;

use crate::error::JniError;
use crate::handles::{self, CORES};
use crate::packs::{self, PackRequest};

/// Core version reported to packs. Packs declare the minimum they need (`min_core`).
const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Runs `f`, converting an error or panic into a pending Java exception and returning `default`.
fn guarded<T>(
    env: &mut JNIEnv,
    default: T,
    f: impl FnOnce(&mut JNIEnv) -> Result<T, JniError>,
) -> T {
    match catch_unwind(AssertUnwindSafe(|| f(env))) {
        Ok(Ok(value)) => value,
        Ok(Err(err)) => {
            throw(env, &err);
            default
        }
        Err(_) => {
            throw(env, &JniError::Panic);
            default
        }
    }
}

fn throw(env: &mut JNIEnv, err: &JniError) {
    // If throwing fails, the JVM already has an exception pending or the class is missing. Nothing more to do.
    let _ = env.throw_new(err.java_class(), err.to_string());
}

fn read_string(env: &mut JNIEnv, s: &JString) -> Result<String, JniError> {
    Ok(env.get_string(s)?.into())
}

fn new_jstring(env: &mut JNIEnv, s: &str) -> Result<jstring, JniError> {
    Ok(env.new_string(s)?.into_raw())
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    content_dir: JString,
    user_db: JString,
    settings_json: JString,
) -> jlong {
    guarded(&mut env, 0, |env| {
        let paths = Paths {
            content_dir: PathBuf::from(read_string(env, &content_dir)?),
            content_db: None,
            user_db: PathBuf::from(read_string(env, &user_db)?),
            settings_json: PathBuf::from(read_string(env, &settings_json)?),
        };
        handles::open(&CORES, paths)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDispatch(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    action_json: JString,
) {
    guarded(&mut env, (), |env| {
        let json = read_string(env, &action_json)?;
        handles::dispatch(&CORES, handle, &json)
    });
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeSnapshot(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let json = handles::snapshot(&CORES, handle)?;
        new_jstring(env, &json)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativePoll(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jboolean {
    guarded(&mut env, JNI_FALSE, |_| {
        let changed = handles::poll(&CORES, handle)?;
        Ok(if changed { JNI_TRUE } else { JNI_FALSE })
    })
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeSetWaker(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    callback: JObject,
) {
    guarded(&mut env, (), |env| {
        // The JavaVM and a global ref outlive this call. The worker thread attaches
        // itself to the JVM before calling back. Exceptions raised by onWake are cleared.
        let vm = env.get_java_vm()?;
        let target: GlobalRef = env.new_global_ref(&callback)?;
        handles::set_waker(
            &CORES,
            handle,
            Box::new(move || {
                if let Ok(mut env) = vm.attach_current_thread() {
                    let _ = env.call_method(target.as_obj(), "onWake", "()V", &[]);
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_clear();
                    }
                }
            }),
        )
    });
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeRelease(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    guarded(&mut env, (), |_| handles::close(&CORES, handle));
}

#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeResolvePacks(
    mut env: JNIEnv,
    _class: JClass,
    obb_dir: JString,
    files_dir: JString,
    package_name: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let request = PackRequest {
            obb_dir: PathBuf::from(read_string(env, &obb_dir)?),
            files_dir: PathBuf::from(read_string(env, &files_dir)?),
            package: read_string(env, &package_name)?,
            core_version: CORE_VERSION.to_string(),
        };
        let json = packs::resolve(&request).to_json().to_string();
        new_jstring(env, &json)
    })
}

/// Book list of `canon` (`"orthodox"`, ...) as JSON, read from the shards in `content_dir`.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeBooks(
    mut env: JNIEnv,
    _class: JClass,
    content_dir: JString,
    canon: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &content_dir)?);
        let canon = read_string(env, &canon)?;
        let json = crate::books::list(&dir, &canon)?.to_string();
        new_jstring(env, &json)
    })
}

/// Downloads the latest release APK into `dir` and verifies its SHA-256. Returns the APK
/// path; throws on any failure (no checksum, bad digest, network). Blocking.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDownloadUpdate(
    mut env: JNIEnv,
    _class: JClass,
    dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &dir)?);
        let path = crate::update::download_apk(&dir).map_err(JniError::Runtime)?;
        new_jstring(env, &path)
    })
}

/// As above, pinned to the notice's release tag. Progress is delivered on this
/// blocking call's thread. Limit bridge traffic while preserving start and end.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDownloadUpdateWithProgress(
    mut env: JNIEnv,
    _class: JClass,
    dir: JString,
    tag: JString,
    listener: JObject,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &dir)?);
        let tag = read_string(env, &tag)?;
        let mut last: Option<std::time::Instant> = None;
        let mut previous = 0;
        let path = metanoia_update::download_android_apk_for_tag(&dir, &tag, &mut |done, total| {
            if done > previous
                && done < total
                && last.is_some_and(|t| t.elapsed().as_millis() < 120)
            {
                return;
            }
            previous = done;
            last = Some(std::time::Instant::now());
            if env
                .call_method(
                    &listener,
                    "onProgress",
                    "(JJ)V",
                    &[
                        jni::objects::JValue::Long(done as jlong),
                        jni::objects::JValue::Long(total as jlong),
                    ],
                )
                .is_err()
            {
                // A detached UI must not invalidate an otherwise verified transfer.
                let _ = env.exception_clear();
            }
        })
        .map_err(JniError::Runtime)?;
        new_jstring(env, &path.to_string_lossy())
    })
}

/// Java `Speaker` object behind the [`crate::speech::Speaker`] trait. Calls attach the
/// current thread to the JVM; exceptions are cleared so they never unwind into Rust.
struct JavaSpeaker {
    vm: jni::JavaVM,
    target: GlobalRef,
}

impl JavaSpeaker {
    fn call(&self, name: &str, json: Option<&str>) {
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = match json {
                Some(json) => match env.new_string(json) {
                    Ok(s) => env.call_method(
                        self.target.as_obj(),
                        name,
                        "(Ljava/lang/String;)V",
                        &[jni::objects::JValue::Object(&s)],
                    ),
                    Err(e) => Err(e),
                },
                None => env.call_method(self.target.as_obj(), name, "()V", &[]),
            };
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
        }
    }
}

impl crate::speech::Speaker for JavaSpeaker {
    fn speak(&self, json: &str) {
        self.call("speak", Some(json));
    }
    fn stop(&self) {
        self.call("stop", None);
    }
    fn pause(&self) {
        self.call("pause", None);
    }
    fn resume(&self) {
        self.call("resume", None);
    }
}

/// Attaches the Kotlin `Speaker` (`speak(String)`, `stop()`, `pause()`, `resume()`) that
/// plays narration with the platform speech engine. A null object detaches it.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeSetSpeaker(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    speaker: JObject,
) {
    guarded(&mut env, (), |env| {
        let speaker: Option<std::sync::Arc<dyn crate::speech::Speaker>> = if speaker.is_null() {
            None
        } else {
            Some(std::sync::Arc::new(JavaSpeaker {
                vm: env.get_java_vm()?,
                target: env.new_global_ref(&speaker)?,
            }))
        };
        handles::set_speaker(&CORES, handle, speaker)
    });
}

/// The latest release's Android packs (`main.*.obb`, `patch.*.obb`) as JSON. Throws on a
/// network failure. Blocking.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeLatestPacks(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let json = crate::update::latest_packs_json().map_err(JniError::Runtime)?;
        new_jstring(env, &json)
    })
}

/// Downloads and verifies the latest release's pack `name` into `dir` (the app's OBB
/// directory). Returns the pack path; throws on any failure. Blocking.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDownloadPack(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
    dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let name = read_string(env, &name)?;
        let dir = PathBuf::from(read_string(env, &dir)?);
        let path = crate::update::download_pack(&name, &dir).map_err(JniError::Runtime)?;
        new_jstring(env, &path)
    })
}

/// Java `PcmSink` object behind [`crate::qwen_tts::PcmSink`]. Streams 24 kHz mono i16 PCM
/// from the in-process Rust Qwen3 engine to Android's `AudioTrack`.
struct JavaPcmSink {
    vm: jni::JavaVM,
    target: GlobalRef,
}

impl JavaPcmSink {
    fn call_void(&self, name: &str) {
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                let _ = env.call_method(self.target.as_obj(), name, "()V", &[]);
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                Ok(())
            });
        }
    }
}

impl crate::qwen_tts::PcmSink for JavaPcmSink {
    fn open(&self, sample_rate: u32) {
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                let _ = env.call_method(
                    self.target.as_obj(),
                    "open",
                    "(I)V",
                    &[jni::objects::JValue::Int(sample_rate as i32)],
                );
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                Ok(())
            });
        }
    }

    fn write(&self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        if let Ok(mut env) = self.vm.attach_current_thread() {
            // CRITICAL: `with_local_frame` pops the `ShortArray` local ref after every chunk,
            // preventing ART's JNI local reference table overflow mid-verse after a few verses!
            let _ = env.with_local_frame(8, |env| -> jni::errors::Result<()> {
                if let Ok(arr) = env.new_short_array(samples.len() as i32) {
                    if env.set_short_array_region(&arr, 0, samples).is_ok() {
                        let obj = JObject::from(arr);
                        let _ = env.call_method(
                            self.target.as_obj(),
                            "write",
                            "([S)V",
                            &[jni::objects::JValue::Object(&obj)],
                        );
                    }
                }
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                Ok(())
            });
        }
    }

    fn drain(&self) {
        self.call_void("drain");
    }

    fn pause(&self) {
        self.call_void("pause");
    }

    fn resume(&self) {
        self.call_void("resume");
    }

    fn stop(&self) {
        self.call_void("stop");
    }
}

/// Hardware & Tensor G4 profile (SoC, P-core mask, NEON dotprod/i8mm, TPU note) as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeHardwareInfo(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        new_jstring(env, &crate::qwen_tts::hardware_info_json())
    })
}

/// Model availability and installed custom Qwen3 voices as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeTtsStatus(
    mut env: JNIEnv,
    _class: JClass,
    models_dir: JString,
    voices_dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let models = PathBuf::from(read_string(env, &models_dir)?);
        let voices = PathBuf::from(read_string(env, &voices_dir)?);
        new_jstring(env, &crate::qwen_tts::status_json(&models, &voices))
    })
}

/// Switches narration between Android system TTS and in-process Qwen3 TTS.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeConfigureCustomTts(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    enabled: jboolean,
    models_dir: JString,
    voices_dir: JString,
) {
    guarded(&mut env, (), |env| {
        let models = PathBuf::from(read_string(env, &models_dir)?);
        let voices = PathBuf::from(read_string(env, &voices_dir)?);
        handles::configure_custom_tts(&CORES, handle, enabled == JNI_TRUE, models, voices)
    });
}

/// Attaches the Kotlin `PcmSink` (`open(Int)`, `write(ShortArray)`, `pause()`, `resume()`,
/// `stop()`) for in-process Qwen3 TTS playback. A null object detaches it.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeSetPcmSink(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    sink: JObject,
) {
    guarded(&mut env, (), |env| {
        let sink: Option<std::sync::Arc<dyn crate::qwen_tts::PcmSink>> = if sink.is_null() {
            None
        } else {
            Some(std::sync::Arc::new(JavaPcmSink {
                vm: env.get_java_vm()?,
                target: env.new_global_ref(&sink)?,
            }))
        };
        handles::set_pcm_sink(&CORES, handle, sink)
    });
}

/// Last custom TTS error message for `handle` (empty string if none).
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeTtsLastError(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let err = handles::tts_last_error(&CORES, handle)?;
        new_jstring(env, &err)
    })
}

/// Live custom TTS generation progress telemetry as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeTtsProgress(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let json = handles::tts_progress_json(&CORES, handle)?;
        new_jstring(env, &json)
    })
}

/// Validates and registers a custom voice clone WAV into `voices_dir/voices.json`.
/// Returns the normalized voice name; throws on invalid WAV or I/O error.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeRegisterVoice(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
    name: JString,
    wav_path: JString,
    transcript: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let voices = PathBuf::from(read_string(env, &voices_dir)?);
        let name = read_string(env, &name)?;
        let wav = PathBuf::from(read_string(env, &wav_path)?);
        let text = read_string(env, &transcript)?;
        let opt = (!text.trim().is_empty()).then_some(text.as_str());
        let saved = crate::qwen_tts::register_voice(&voices, &name, &wav, opt)
            .map_err(JniError::Runtime)?;
        new_jstring(env, &saved)
    })
}

/// Deletes a custom voice clone from `voices_dir/voices.json` and removes its WAV/prep files.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDeleteVoice(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
    name: JString,
) {
    guarded(&mut env, (), |env| {
        let voices = PathBuf::from(read_string(env, &voices_dir)?);
        let name = read_string(env, &name)?;
        crate::qwen_tts::delete_voice(&voices, &name).map_err(JniError::Runtime)
    });
}

/// Catalog of known GGUF models and their installed/partial byte status in `models_dir`.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDownloadCatalog(
    mut env: JNIEnv,
    _class: JClass,
    models_dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &models_dir)?);
        new_jstring(env, &crate::downloads::catalog_json(&dir))
    })
}

/// Snapshot of all active and completed download jobs (GGUF + mediagrab) as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeDownloadsSnapshot(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        new_jstring(env, &crate::downloads::DOWNLOADS.snapshot_json())
    })
}

/// Starts a resumable GGUF download job into `dest_dir/file_name` with optional SHA-256.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeStartGgufDownload(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
    dest_dir: JString,
    file_name: JString,
    expected_sha256: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let url = read_string(env, &url)?;
        let dir = PathBuf::from(read_string(env, &dest_dir)?);
        let name = read_string(env, &file_name)?;
        let sha = read_string(env, &expected_sha256)?;
        let sha_opt = (!sha.trim().is_empty()).then_some(sha);
        let id = crate::downloads::DOWNLOADS
            .start_gguf(url, dir, name, sha_opt)
            .map_err(JniError::Runtime)?;
        new_jstring(env, &id)
    })
}

/// Starts a pure-Rust `mediagrab` (yt-dlp port) audio extraction job.
/// Pass negative `start_sec` / `end_sec` to omit bounds.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeStartMediaGrab(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
    cache_dir: JString,
    start_sec: f64,
    end_sec: f64,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let url = read_string(env, &url)?;
        let cache = PathBuf::from(read_string(env, &cache_dir)?);
        let start = (start_sec >= 0.0 && start_sec.is_finite()).then_some(start_sec);
        let end = (end_sec > 0.0 && end_sec.is_finite()).then_some(end_sec);
        let id = crate::downloads::DOWNLOADS
            .start_media_grab(url, cache, start, end)
            .map_err(JniError::Runtime)?;
        new_jstring(env, &id)
    })
}

/// Analyzes a local or grabbed WAV clip: returns duration, suggested cleanest clip, and 64 peaks.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeAnalyzeWav(
    mut env: JNIEnv,
    _class: JClass,
    wav_path: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let path = PathBuf::from(read_string(env, &wav_path)?);
        let json = crate::downloads::analyze_wav_json(&path).map_err(JniError::Runtime)?;
        new_jstring(env, &json)
    })
}

/// Trims `source_wav` to `[start_sec, end_sec]` at 24 kHz mono and registers it as a voice clone.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeTrimAndRegisterVoice(
    mut env: JNIEnv,
    _class: JClass,
    source_wav: JString,
    voices_dir: JString,
    name: JString,
    start_sec: f64,
    end_sec: f64,
    transcript: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let src = PathBuf::from(read_string(env, &source_wav)?);
        let voices = PathBuf::from(read_string(env, &voices_dir)?);
        let name = read_string(env, &name)?;
        let text = read_string(env, &transcript)?;
        let opt = (!text.trim().is_empty()).then_some(text.as_str());
        let saved = crate::downloads::trim_and_register_voice(
            &src,
            &voices,
            &name,
            start_sec as f32,
            end_sec as f32,
            opt,
        )
        .map_err(JniError::Runtime)?;
        new_jstring(env, &saved)
    })
}

/// Magic Transcribe: runs pure-Rust Whisper Tiny on `[start_sec, end_sec]` of `wav_path`.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeTranscribeClip(
    mut env: JNIEnv,
    _class: JClass,
    models_dir: JString,
    wav_path: JString,
    start_sec: f64,
    end_sec: f64,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let models = PathBuf::from(read_string(env, &models_dir)?);
        let wav = PathBuf::from(read_string(env, &wav_path)?);
        let text =
            crate::downloads::transcribe_clip(&models, &wav, start_sec as f32, end_sec as f32)
                .map_err(JniError::Runtime)?;
        new_jstring(env, &text)
    })
}

/// Cancels an active download job by `job_id`.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeCancelDownload(
    mut env: JNIEnv,
    _class: JClass,
    job_id: JString,
) -> jboolean {
    guarded(&mut env, JNI_FALSE, |env| {
        let id = read_string(env, &job_id)?;
        Ok(if crate::downloads::DOWNLOADS.cancel(&id) {
            JNI_TRUE
        } else {
            JNI_FALSE
        })
    })
}

/// Offline verse-grounded Koine Greek tutor reply (shared pure-Rust `metanoia-tutor` engine).
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeGreekTutorReply(
    mut env: JNIEnv,
    _class: JClass,
    context_json: JString,
    question: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let ctx_raw = read_string(env, &context_json)?;
        let q = read_string(env, &question)?;
        let ctx: metanoia_tutor::TutorContext = serde_json::from_str(&ctx_raw).unwrap_or_default();
        let reply = metanoia_tutor::offline_greek_reply(&ctx, &q);
        new_jstring(env, &reply)
    })
}

// ── Bidirectional LAN + QR Voice Sharing ──────────────────────────────────────────────────────

static VOICE_SHARE_SESSION: std::sync::OnceLock<
    std::sync::Mutex<Option<metanoia_media::voice_share::VoiceShareSession>>,
> = std::sync::OnceLock::new();

fn voice_share_slot(
) -> &'static std::sync::Mutex<Option<metanoia_media::voice_share::VoiceShareSession>> {
    VOICE_SHARE_SESSION.get_or_init(|| std::sync::Mutex::new(None))
}

#[derive(serde::Deserialize)]
struct StoredVoiceJson {
    audio: Option<String>,
    text: Option<String>,
}

fn resolve_android_voice_files(
    voices_dir: &std::path::Path,
    voice_name: &str,
) -> Result<(String, PathBuf, String, Option<PathBuf>), String> {
    let key = voice_name.trim().to_ascii_lowercase();
    let slug = metanoia_media::voice_share::slugify_voice_name(&key);
    let mut wav_path = voices_dir.join(format!("{key}.wav"));
    let mut transcript = String::new();

    if let Ok(raw) = std::fs::read_to_string(voices_dir.join("voices.json")) {
        if let Ok(map) =
            serde_json::from_str::<std::collections::BTreeMap<String, StoredVoiceJson>>(&raw)
        {
            if let Some(entry) = map
                .get(&key)
                .or_else(|| map.get(&slug))
                .or_else(|| map.get(voice_name.trim()))
            {
                if let Some(audio) = &entry.audio {
                    let p = PathBuf::from(audio);
                    wav_path = if p.is_absolute() {
                        p
                    } else {
                        voices_dir.join(p)
                    };
                }
                if let Some(tx) = &entry.text {
                    transcript = tx.trim().to_string();
                }
            }
        }
    }
    if !wav_path.is_file() {
        let alt = voices_dir.join(format!("{slug}.wav"));
        if alt.is_file() {
            wav_path = alt;
        }
    }
    if !wav_path.is_file() {
        return Err(format!("voice WAV not found for '{voice_name}'"));
    }
    let avatar_candidates = [
        voices_dir.join(format!("{key}.png")),
        voices_dir.join(format!("{slug}.png")),
    ];
    let avatar = avatar_candidates.into_iter().find(|p| p.is_file());
    Ok((voice_name.trim().to_string(), wav_path, transcript, avatar))
}

fn session_info_json(sess: &metanoia_media::voice_share::VoiceShareSession) -> String {
    let grid = sess.qr_grid();
    serde_json::json!({
        "mode": sess.mode(),
        "url": sess.url(),
        "qrPayload": sess.qr_payload(),
        "lanIp": sess.lan_ip(),
        "port": sess.port(),
        "qrWidth": grid.width,
        "qrBits": grid.bits_string(),
        "voiceName": sess.voice_name(),
    })
    .to_string()
}

/// Starts a LAN **Send** session for `voice_name` and returns JSON with QR matrix & payload.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeVoiceShareStartSend(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
    voice_name: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &voices_dir)?);
        let name = read_string(env, &voice_name)?;
        let (display, wav, tx, avatar) =
            resolve_android_voice_files(&dir, &name).map_err(JniError::Runtime)?;
        let sess =
            metanoia_media::voice_share::start_send_session(&display, &tx, &wav, avatar.as_deref())
                .map_err(JniError::Runtime)?;
        let json = session_info_json(&sess);
        if let Ok(mut guard) = voice_share_slot().lock() {
            if let Some(old) = guard.take() {
                old.stop();
            }
            *guard = Some(sess);
        }
        new_jstring(env, &json)
    })
}

/// Starts a LAN **Receive** inbox session and returns JSON with QR matrix & payload.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeVoiceShareStartReceive(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &voices_dir)?);
        let sess =
            metanoia_media::voice_share::start_receive_session(dir).map_err(JniError::Runtime)?;
        let json = session_info_json(&sess);
        if let Ok(mut guard) = voice_share_slot().lock() {
            if let Some(old) = guard.take() {
                old.stop();
            }
            *guard = Some(sess);
        }
        new_jstring(env, &json)
    })
}

/// Polls the active LAN Voice Share session status, auto-registering any received voice.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeVoiceShareStatus(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &voices_dir)?);
        let status = voice_share_slot()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.status()));
        if let Some(metanoia_media::voice_share::SessionStatus::Completed {
            received: Some(ref rec),
            ..
        }) = status
        {
            let opt_tx = (!rec.transcript.is_empty()).then_some(rec.transcript.as_str());
            let _ = crate::qwen_tts::register_voice(&dir, &rec.name, &rec.wav_path, opt_tx);
        }
        let json = serde_json::json!({
            "active": status.is_some(),
            "status": status,
        })
        .to_string();
        new_jstring(env, &json)
    })
}

/// Stops any active LAN Voice Share session.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeVoiceShareStop(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Ok(mut guard) = voice_share_slot().lock() {
        if let Some(old) = guard.take() {
            old.stop();
        }
    }
}

/// Executes a scanned/pasted `metanoia://voice-pull` or `metanoia://voice-push` link.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeVoiceShareExecuteLink(
    mut env: JNIEnv,
    _class: JClass,
    voices_dir: JString,
    link: JString,
    send_voice_name: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &voices_dir)?);
        let raw_link = read_string(env, &link)?;
        let send_name = read_string(env, &send_voice_name)?;

        let action = metanoia_media::voice_share::parse_share_payload(&raw_link)
            .map_err(JniError::Runtime)?;
        let json = match action {
            metanoia_media::voice_share::ShareAction::Pull { url, .. } => {
                let rec = metanoia_media::voice_share::pull_voice_from_url(&url, &dir)
                    .map_err(JniError::Runtime)?;
                let opt_tx = (!rec.transcript.is_empty()).then_some(rec.transcript.as_str());
                let reg_name =
                    crate::qwen_tts::register_voice(&dir, &rec.name, &rec.wav_path, opt_tx)
                        .map_err(JniError::Runtime)?;
                serde_json::json!({
                    "action": "pull",
                    "ok": true,
                    "voiceName": reg_name,
                    "slug": rec.slug,
                })
                .to_string()
            }
            metanoia_media::voice_share::ShareAction::Push { url } => {
                let (display, wav, tx, avatar) =
                    resolve_android_voice_files(&dir, &send_name).map_err(JniError::Runtime)?;
                let bundle = metanoia_media::voice_share::pack_voice_bundle(
                    &display,
                    &tx,
                    &wav,
                    avatar.as_deref(),
                )
                .map_err(JniError::Runtime)?;
                let accepted = metanoia_media::voice_share::push_voice_to_url(&url, &bundle)
                    .map_err(JniError::Runtime)?;
                serde_json::json!({
                    "action": "push",
                    "ok": true,
                    "voiceName": accepted,
                })
                .to_string()
            }
        };
        new_jstring(env, &json)
    })
}

/// Cross-testament Strong's Greek concordance (OT LXX + NT RP2018) as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeConcordanceJson(
    mut env: JNIEnv,
    _class: JClass,
    content_dir: JString,
    strongs: JString,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &content_dir)?);
        let key = read_string(env, &strongs)?;
        let corpus = metanoia_db::corpus::Corpus::open(&dir)
            .map_err(|e| JniError::Runtime(e.to_string()))?;
        let report = corpus
            .concordance_by_strongs(&key, 60)
            .map_err(|e| JniError::Runtime(e.to_string()))?;
        let json = serde_json::to_string(&report).map_err(|e| JniError::Runtime(e.to_string()))?;
        new_jstring(env, &json)
    })
}

/// Side-by-side witness comparison for one canonical verse as JSON.
#[no_mangle]
pub extern "system" fn Java_com_bytecats_metanoia_core_NativeCore_nativeCompareVerseJson(
    mut env: JNIEnv,
    _class: JClass,
    content_dir: JString,
    work: JString,
    chapter: jni::sys::jint,
    verse: jni::sys::jint,
) -> jstring {
    guarded(&mut env, std::ptr::null_mut(), |env| {
        let dir = PathBuf::from(read_string(env, &content_dir)?);
        let book = read_string(env, &work)?;
        let corpus = metanoia_db::corpus::Corpus::open(&dir)
            .map_err(|e| JniError::Runtime(e.to_string()))?;
        let rows = corpus
            .compare_verse(
                &book,
                u32::try_from(chapter).unwrap_or(1),
                u32::try_from(verse).unwrap_or(1),
            )
            .map_err(|e| JniError::Runtime(e.to_string()))?;
        let json = serde_json::to_string(&rows).map_err(|e| JniError::Runtime(e.to_string()))?;
        new_jstring(env, &json)
    })
}
