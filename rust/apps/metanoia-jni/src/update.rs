//! Android update service: the same GitHub release check and verified download the desktop
//! uses (`metanoia-update`). Kotlin only shows the notice and hands the APK to the installer.

use std::path::Path;

use metanoia_runtime::Integrations;
use metanoia_state::UpdateNotice;

/// Network integrations for the Android runtime: update checks only (no LLM client yet).
#[derive(Debug, Default, Clone, Copy)]
pub struct AndroidIntegrations;

impl Integrations for AndroidIntegrations {
    fn llm_chat(&self, _: &str, _: &str, _: &str, _: &str) -> Result<String, String> {
        Err("no LLM client is available on Android yet".to_string())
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

/// Downloads and verifies the latest release APK into `dir`; returns its path.
pub fn download_apk(dir: &Path) -> Result<String, String> {
    metanoia_update::download_android_apk(dir, &mut |_, _| {}).map(|p| p.display().to_string())
}

/// The latest release's Android packs as JSON: `{"tag":..,"packs":[{"name":..,"size":n}]}`.
pub fn latest_packs_json() -> Result<String, String> {
    let (tag, packs) = metanoia_update::latest_android_packs()?;
    Ok(serde_json::json!({
        "tag": tag,
        "packs": packs
            .iter()
            .map(|p| serde_json::json!({"name": p.name, "size": p.size}))
            .collect::<Vec<_>>(),
    })
    .to_string())
}

/// Downloads and verifies pack `name` of the latest release into `dir`; returns its path.
pub fn download_pack(name: &str, dir: &Path) -> Result<String, String> {
    metanoia_update::download_android_pack(name, dir, &mut |_, _| {})
        .map(|p| p.display().to_string())
}
