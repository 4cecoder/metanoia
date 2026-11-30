//! Glue between the background updater (`metanoia_update::updater`) and the UI: a per-frame
//! view snapshot that Settings can read, a request queue Settings/chip write, and the quiet
//! one-line strip ("Update ready - restart", "Updated to ...").

use std::sync::Arc;

use egui::{Context, Id, Panel, Role, Ui};
use metanoia_update::updater::{Handle, Status};

use crate::views::set_label;

/// What Settings needs to know.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub managed: bool,
    pub auto: bool,
    pub status: Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    CheckNow,
    SetAuto(bool),
    Restart,
    DismissNotice,
}

fn view_id() -> Id {
    Id::unique("metanoia.updater.view")
}

fn requests_id() -> Id {
    Id::unique("metanoia.updater.requests")
}

pub fn publish(ctx: &Context, view: View) {
    ctx.data_mut(|d| d.insert_temp(view_id(), view));
}

pub fn view(ctx: &Context) -> Option<View> {
    ctx.data(|d| d.get_temp::<View>(view_id()))
}

pub fn request(ctx: &Context, r: Request) {
    ctx.data_mut(|d| {
        let list = d.get_temp_mut_or_default::<Vec<Request>>(requests_id());
        list.push(r);
    });
}

pub fn take_requests(ctx: &Context) -> Vec<Request> {
    ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<Request>>(requests_id())))
}

/// One-line status for Settings.
pub fn status_line(v: &View) -> String {
    if !v.managed {
        return "Automatic updates are off for this install.".to_string();
    }
    match &v.status {
        Status::Idle => "Up to date.".to_string(),
        Status::Checking => "Checking...".to_string(),
        Status::Downloading { tag, done, total } if *total > 0 => {
            format!("Downloading {tag} ({}%)", done * 100 / total)
        }
        Status::Downloading { tag, .. } => format!("Downloading {tag}"),
        Status::Ready { tag } => format!("{tag} is ready. It installs when you quit or restart."),
        Status::Failed(e) => format!("Update check failed: {e}"),
    }
}

/// Applies queued requests to the worker. Returns true when the app should quit to restart.
pub fn handle_requests(
    ctx: &Context,
    handle: &Arc<Handle>,
    updated_to: &mut Option<String>,
) -> bool {
    let mut restart = false;
    for r in take_requests(ctx) {
        match r {
            Request::CheckNow => handle.check_now(),
            Request::SetAuto(on) => handle.set_auto(on),
            Request::DismissNotice => *updated_to = None,
            Request::Restart => match handle.apply() {
                Ok(app) => {
                    metanoia_update::updater::relaunch(&app);
                    restart = true;
                }
                Err(e) => eprintln!("metanoia-update: restart to update failed: {e}"),
            },
        }
    }
    restart
}

/// Slim strip above the top bar; draws nothing unless there is something to say.
pub fn strip(ui: &mut Ui, status: &Status, updated_to: Option<&str>) {
    let ready = match status {
        Status::Ready { tag } => Some(tag.as_str()),
        _ => None,
    };
    if ready.is_none() && updated_to.is_none() {
        return;
    }
    let ctx = ui.ctx().clone();
    Panel::top("updater_strip")
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(tag) = ready {
                    ui.label(format!("Update {tag} ready"));
                    let b = ui.button("Restart to update");
                    set_label(&b, Role::Button, "Restart to update");
                    if b.clicked() {
                        request(&ctx, Request::Restart);
                    }
                } else if let Some(tag) = updated_to {
                    ui.label(format!("Updated to {tag}"));
                    let b = ui.small_button("OK");
                    set_label(&b, Role::Button, "Dismiss update notice");
                    if b.clicked() {
                        request(&ctx, Request::DismissNotice);
                    }
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(status: Status) -> View {
        View {
            managed: true,
            auto: true,
            status,
        }
    }

    #[test]
    fn status_lines() {
        assert_eq!(status_line(&v(Status::Idle)), "Up to date.");
        assert_eq!(
            status_line(&v(Status::Downloading {
                tag: "2026.12.1".into(),
                done: 50,
                total: 200
            })),
            "Downloading 2026.12.1 (25%)"
        );
        assert!(status_line(&v(Status::Ready { tag: "x".into() })).contains("ready"));
        let mut unmanaged = v(Status::Idle);
        unmanaged.managed = false;
        assert!(status_line(&unmanaged).contains("off"));
    }

    #[test]
    fn requests_queue_round_trips() {
        let ctx = Context::default();
        request(&ctx, Request::CheckNow);
        request(&ctx, Request::SetAuto(false));
        assert_eq!(
            take_requests(&ctx),
            vec![Request::CheckNow, Request::SetAuto(false)]
        );
        assert!(take_requests(&ctx).is_empty());
    }
}
