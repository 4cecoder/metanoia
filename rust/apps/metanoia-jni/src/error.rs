//! Errors crossing the JNI boundary. Each variant maps to one Java exception class.

use std::fmt;

use metanoia_runtime::RuntimeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JniError {
    /// The `jlong` does not name a live runtime (already released, or never issued).
    InvalidHandle(i64),
    /// `Runtime::new` failed: a DB could not be opened or the settings file was unusable.
    Init(String),
    /// An action string was not valid `Action` JSON.
    BadJson(String),
    /// Any other runtime failure.
    Runtime(String),
    /// A JNI call itself failed (missing class, bad string, and so on).
    Jni(String),
    /// Rust code panicked inside a shim. The panic is caught so it never unwinds into the JVM.
    Panic,
}

impl JniError {
    /// The `java.lang` exception class thrown for this error.
    pub fn java_class(&self) -> &'static str {
        match self {
            Self::BadJson(_) => "java/lang/IllegalArgumentException",
            Self::InvalidHandle(_)
            | Self::Init(_)
            | Self::Runtime(_)
            | Self::Jni(_)
            | Self::Panic => "java/lang/IllegalStateException",
        }
    }
}

impl fmt::Display for JniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHandle(id) => write!(f, "invalid or released core handle: {id}"),
            Self::Init(msg) => write!(f, "core init failed: {msg}"),
            Self::BadJson(msg) => write!(f, "{msg}"),
            Self::Runtime(msg) => write!(f, "core error: {msg}"),
            Self::Jni(msg) => write!(f, "jni error: {msg}"),
            Self::Panic => write!(f, "native core panicked"),
        }
    }
}

impl std::error::Error for JniError {}

impl From<jni::errors::Error> for JniError {
    fn from(e: jni::errors::Error) -> Self {
        Self::Jni(e.to_string())
    }
}

/// Maps a runtime error from `dispatch_json` to the matching JNI error.
pub fn from_runtime(e: RuntimeError) -> JniError {
    match e {
        RuntimeError::Json(e) => JniError::BadJson(format!("invalid action JSON: {e}")),
        other => JniError::Runtime(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_json_is_illegal_argument() {
        let err = JniError::BadJson("x".into());
        assert_eq!(err.java_class(), "java/lang/IllegalArgumentException");
    }

    #[test]
    fn state_errors_are_illegal_state() {
        for err in [
            JniError::InvalidHandle(7),
            JniError::Init("db".into()),
            JniError::Runtime("r".into()),
            JniError::Jni("j".into()),
            JniError::Panic,
        ] {
            assert_eq!(err.java_class(), "java/lang/IllegalStateException", "{err}");
        }
    }

    #[test]
    fn invalid_handle_message_names_the_id() {
        assert_eq!(
            JniError::InvalidHandle(42).to_string(),
            "invalid or released core handle: 42"
        );
    }

    #[test]
    fn serde_error_maps_to_bad_json() -> Result<(), Box<dyn std::error::Error>> {
        let serde_err = serde_json::from_str::<serde_json::Value>("{").err();
        let serde_err = serde_err.ok_or("expected a parse error")?;
        let mapped = from_runtime(RuntimeError::Json(serde_err));
        assert!(matches!(mapped, JniError::BadJson(ref m) if m.starts_with("invalid action JSON")));
        Ok(())
    }
}
