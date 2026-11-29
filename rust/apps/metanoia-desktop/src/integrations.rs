//! Injects the network adapters (`metanoia-llm`, `metanoia-update`) into the runtime.
//! Only `main` installs this; tests run on the runtime's `Offline` default so they never
//! touch the network.

use metanoia_runtime::Integrations;
use metanoia_state::UpdateNotice;

/// Opens `url` in the default browser without blocking the UI. Failures are ignored: the URL
/// is also shown on screen where the user can copy it.
pub fn open_url(url: &str) {
    let (program, args): (&str, Vec<String>) = if cfg!(target_os = "macos") {
        ("open", vec![url.to_string()])
    } else if cfg!(target_os = "windows") {
        (
            "cmd",
            vec!["/C".into(), "start".into(), String::new(), url.to_string()],
        )
    } else {
        ("xdg-open", vec![url.to_string()])
    };
    let program = program.to_string();
    std::thread::spawn(move || {
        let _ = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    });
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AdapterIntegrations;

impl Integrations for AdapterIntegrations {
    fn llm_chat(
        &self,
        endpoint: &str,
        model: &str,
        system: &str,
        user: &str,
    ) -> Result<String, String> {
        let client = metanoia_llm::LlmClient::new(endpoint, model)
            .ok_or_else(|| "Set an LLM endpoint in Settings first.".to_string())?;
        client.chat(system, user).map_err(|e| e.to_string())
    }

    fn check_update(&self, current: &str, nightly: bool) -> Result<Option<UpdateNotice>, String> {
        metanoia_update::check(current, nightly)
            .map(|found| {
                found.map(|release| UpdateNotice {
                    tag: release.tag,
                    url: release.url,
                })
            })
            .map_err(|e| e.to_string())
    }
}
