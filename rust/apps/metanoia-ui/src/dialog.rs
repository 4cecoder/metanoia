//! Confirm-or-cancel dialog for destructive actions.
//!
//! The caller opens a dialog by id with [`open`] and calls [`confirm`] every frame. The
//! return value is `Some(true)` on the frame the user confirms, `Some(false)` when they cancel
//! or close it, and `None` while it is shut or still waiting. Button labels go through a
//! `record` callback so the app can register them in its control registry.

use egui::{Align2, Context, Id, Response};

/// Text shown in the dialog.
#[derive(Debug, Clone, Copy)]
pub struct ConfirmText<'a> {
    pub title: &'a str,
    pub message: &'a str,
    pub confirm: &'a str,
    pub cancel: &'a str,
}

fn open_key(id: Id) -> Id {
    id.with("open")
}

/// Shows the dialog next frame.
pub fn open(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(open_key(id), true));
}

/// Whether the dialog is currently showing.
pub fn is_open(ctx: &Context, id: Id) -> bool {
    ctx.data(|d| d.get_temp::<bool>(open_key(id)))
        .unwrap_or(false)
}

/// Draws the dialog when it is open and reports the user's choice.
pub fn confirm(
    ctx: &Context,
    id: Id,
    text: &ConfirmText<'_>,
    record: &mut dyn FnMut(&Response, &str),
) -> Option<bool> {
    if !is_open(ctx, id) {
        return None;
    }
    let mut outcome: Option<bool> = None;
    let mut still_open = true;
    egui::Window::new(text.title)
        .id(id.with("window"))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut still_open)
        .show(ctx, |ui| {
            ui.label(text.message);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let cancel = ui.button(text.cancel);
                record(&cancel, text.cancel);
                if cancel.clicked() {
                    outcome = Some(false);
                }
                let confirm = ui.button(text.confirm);
                record(&confirm, text.confirm);
                if confirm.clicked() {
                    outcome = Some(true);
                }
            });
        });
    if !still_open && outcome.is_none() {
        outcome = Some(false);
    }
    if outcome.is_some() {
        ctx.data_mut(|d| d.insert_temp(open_key(id), false));
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_dialog_reports_nothing() {
        let ctx = Context::default();
        let id = Id::unique("test.confirm");
        assert!(!is_open(&ctx, id));
        open(&ctx, id);
        assert!(is_open(&ctx, id));
    }
}
