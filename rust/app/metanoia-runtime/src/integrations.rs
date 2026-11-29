//! Network and platform services the runtime calls on behalf of the reducer.
//!
//! The runtime is an app-tier crate and cannot depend on the adapters (`metanoia-llm`,
//! `metanoia-update`). Instead the UI injects an `Integrations` implementation backed by
//! them. The default `Offline` answers every request with an error, so nothing touches the
//! network unless the app wires a real implementation in.

use std::process::{Command, Stdio};

use metanoia_state::UpdateNotice;

/// Outbound calls the reducer's effects need.
pub trait Integrations: Send + Sync {
    /// One chat completion against `endpoint` (OpenAI-compatible). Returns the reply text.
    fn llm_chat(
        &self,
        endpoint: &str,
        model: &str,
        system: &str,
        user: &str,
    ) -> Result<String, String>;

    /// The newer release than `current`, if any. `nightly` also considers pre-releases.
    fn check_update(&self, current: &str, nightly: bool) -> Result<Option<UpdateNotice>, String>;
}

/// Default integrations: every call fails. Keeps the runtime offline when nothing is injected.
#[derive(Debug, Default, Clone, Copy)]
pub struct Offline;

impl Integrations for Offline {
    fn llm_chat(&self, _: &str, _: &str, _: &str, _: &str) -> Result<String, String> {
        Err("no LLM client is available in this build".to_string())
    }

    fn check_update(&self, _: &str, _: bool) -> Result<Option<UpdateNotice>, String> {
        Err("update checks are not available in this build".to_string())
    }
}

/// The OS command that shows a desktop notification, or `None` where there is none.
pub fn notify_command(title: &str, body: &str) -> Option<(&'static str, Vec<String>)> {
    if cfg!(target_os = "macos") {
        Some((
            "osascript",
            vec![
                "-e".to_string(),
                format!(
                    "display notification \"{}\" with title \"{}\"",
                    escape_applescript(body),
                    escape_applescript(title)
                ),
            ],
        ))
    } else if cfg!(target_os = "linux") {
        Some(("notify-send", vec![title.to_string(), body.to_string()]))
    } else {
        None
    }
}

fn escape_applescript(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Shows a notification without blocking the caller. Failures are ignored: a reminder that
/// cannot be shown must not disturb reading.
pub fn notify(title: &str, body: &str) {
    let Some((program, args)) = notify_command(title, body) else {
        return;
    };
    std::thread::spawn(move || {
        let _ = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_text_is_escaped_for_applescript() {
        let escaped = escape_applescript(r#"say "hi" \ now"#);
        assert_eq!(escaped, r#"say \"hi\" \\ now"#);
    }

    #[test]
    fn offline_integrations_fail_closed() {
        assert!(Offline.llm_chat("http://x", "m", "s", "u").is_err());
        assert!(Offline.check_update("0.1.0", false).is_err());
    }
}
