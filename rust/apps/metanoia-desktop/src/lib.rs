//! Metanoia desktop UI (egui on wgpu). Thin: all behaviour lives in `metanoia-state` and `metanoia-runtime`.

pub mod app;
pub mod catalog;
pub mod format;
pub mod glass;
pub mod paths;
pub mod theme;
pub mod views;

pub use app::DesktopApp;
