//! Bottom status pill: passage, verse count, background spinner, and the latest error.

use egui::{Frame, Layout, Panel, RichText, Ui};
use metanoia_state::{Job, State};
use metanoia_ui::tokens::{radius, space};
use metanoia_ui::{glass_panel, toast};

use super::busy;
use crate::format::passage_title;
use crate::glass::GlassPanels;

pub fn show(ui: &mut Ui, state: &State, last_error: Option<&str>, sink: &mut GlassPanels<'_>) {
    Panel::bottom("status_bar")
        .exact_size(64.0)
        .frame(Frame::NONE)
        .show(ui, |ui| {
            let area = ui.max_rect();
            let width = (area.width() - 2.0 * space::XL).min(760.0);
            let rect = egui::Rect::from_center_size(area.center(), egui::vec2(width, 52.0));
            glass_panel(ui, sink, rect, radius::PILL, |ui| {
                ui.with_layout(Layout::left_to_right(egui::Align::Center), |ui| {
                    if busy(state) {
                        ui.spinner();
                    }
                    let text = match &state.chapter {
                        Job::Loading => format!("Loading {}", passage_title(&state.passage)),
                        Job::Failed(err) => format!("Could not load chapter: {err}"),
                        Job::Ready(verses) => format!(
                            "{} \u{00b7} {} verses",
                            passage_title(&state.passage),
                            verses.len()
                        ),
                        Job::Idle => passage_title(&state.passage),
                    };
                    ui.label(RichText::new(text).size(metanoia_ui::tokens::size::SM));
                    let error = state.user_error.as_deref().or(last_error);
                    if let Some(err) = error {
                        toast(ui, err, true);
                    }
                });
            });
        });
}
