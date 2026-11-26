//! Rendering only. Views read `State`, and push `Action`s into a buffer that `DesktopApp` dispatches.

use egui::{Response, Role, WidgetInfo};

pub mod reader;
pub mod search;
pub mod status;
pub mod top_bar;

/// Gives a widget a stable accessible label (AccessKit name) for tests and agents.
pub fn set_label(response: &Response, role: Role, label: &str) {
    let label = label.to_string();
    response.widget_info(move || WidgetInfo::labeled(role, true, label.clone()));
}
