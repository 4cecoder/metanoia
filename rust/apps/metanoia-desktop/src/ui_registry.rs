//! Per-frame registry of labelled widgets, for the app-control tree and click targets.
//!
//! Views record each widget that has a stable accessible label as they draw it. The
//! app moves the records into its own last-frame list at the end of `show`, so control
//! commands always see the rects of the frame the user last saw.

use std::cell::RefCell;

use egui::{Rect, Response, Role};

/// One labelled widget from the last drawn frame.
#[derive(Debug, Clone, PartialEq)]
pub struct UiNode {
    pub role: String,
    pub label: String,
    pub value: Option<String>,
    pub rect: Rect,
    pub enabled: bool,
    pub focused: bool,
}

thread_local! {
    static FRAME: RefCell<Vec<UiNode>> = const { RefCell::new(Vec::new()) };
}

/// Clears records left over from a frame that did not finish.
pub fn begin_frame() {
    FRAME.with(|f| f.borrow_mut().clear());
}

/// Records one labelled widget for this frame.
pub fn record(response: &Response, role: Role, label: &str, value: Option<&str>) {
    let node = UiNode {
        role: format!("{role:?}"),
        label: label.to_string(),
        value: value.map(str::to_string),
        rect: response.rect,
        enabled: response.enabled(),
        focused: response.has_focus(),
    };
    FRAME.with(|f| f.borrow_mut().push(node));
}

/// Takes every record made since `begin_frame`.
pub fn end_frame() -> Vec<UiNode> {
    FRAME.with(|f| std::mem::take(&mut *f.borrow_mut()))
}
