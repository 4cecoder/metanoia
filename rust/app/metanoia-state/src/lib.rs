//! Shared app state: one `State`, pure `reduce`, and a `Store` that wraps both.
//!
//! UIs send `Action`s and render `State`. `reduce` returns `Effect`s (load,
//! search, synthesize, persist) which the runtime executes; their results come
//! back as `Action`s. This crate has no IO and no other metanoia dependencies.

mod action;
mod model;
mod reducer;
mod settings;
mod store;

pub use action::{Action, Effect};
pub use model::{Job, Panel, Panels, Passage, SearchHit, State, Tts, TtsStatus, Verse};
pub use reducer::{reduce, Canon};
pub use settings::{Settings, SettingsPatch};
pub use store::Store;
