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
