//! Metanoia desktop UI (egui on wgpu). Thin: all behaviour lives in `metanoia-state` and `metanoia-runtime`.

pub mod app;
pub mod asr_verify;
pub mod catalog;
pub mod clip_player;
#[cfg(unix)]
pub mod control;
pub mod format;
pub mod glass;
pub mod integrations;
pub mod navigation;
pub mod paths;
pub mod telemetry_log;
pub mod theme;
pub mod tts;
pub mod ui_registry;
pub mod updater_ui;
pub mod views;
pub mod voice_capture;
pub mod voice_wizard;

pub use app::DesktopApp;

/// Release builds can have a fourth numeric component for same-day patches.
/// Use that exact tag for update checks and post-install rollback tracking.
pub const RELEASE_VERSION: &str = match option_env!("METANOIA_RELEASE_TAG") {
    Some(tag) => tag,
    None => env!("CARGO_PKG_VERSION"),
};
