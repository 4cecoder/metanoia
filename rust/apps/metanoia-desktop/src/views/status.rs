//! Bottom status bar: passage, loading and failure states, and runtime errors.

use egui::{Panel, RichText, Ui};
use metanoia_state::{Job, State};

use crate::format::passage_title;
use crate::theme;

pub fn show(ui: &mut Ui, state: &State, last_error: Option<&str>) {
    Panel::bottom("status_bar").show(ui, |ui| {
        ui.horizontal(|ui| {
            match &state.chapter {
                Job::Loading => {
                    ui.spinner();
                    ui.label(format!("Loading {}", passage_title(&state.passage)));
                }
                Job::Failed(err) => {
                    ui.label(
                        RichText::new(format!("Could not load chapter: {err}")).color(theme::RED),
                    );
                }
                Job::Ready(verses) => {
                    ui.label(format!(
                        "{} · {} verses",
                        passage_title(&state.passage),
                        verses.len()
                    ));
                }
                Job::Idle => {
                    ui.label(passage_title(&state.passage));
                }
            }
            if let Some(err) = last_error {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(err).color(theme::RED));
                });
            }
        });
    });
}
