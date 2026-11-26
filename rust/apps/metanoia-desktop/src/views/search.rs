//! Left panel with search results. Hidden until a search has been submitted.

use egui::{Panel, RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};

use crate::format::passage_title;
use crate::theme;

pub fn show(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    if matches!(state.search, Job::Idle) {
        return;
    }
    Panel::left("search_results")
        .resizable(true)
        .default_size(320.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Results");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        actions.push(Action::SetSearchQuery {
                            query: String::new(),
                        });
                        actions.push(Action::SubmitSearch);
                    }
                });
            });
            ui.separator();
            match &state.search {
                Job::Idle => {}
                Job::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Searching...");
                    });
                }
                Job::Failed(err) => {
                    ui.label(RichText::new(format!("Search failed: {err}")).color(theme::RED));
                }
                Job::Ready(hits) if hits.is_empty() => {
                    ui.label(RichText::new("No matches").color(theme::FG_DIM));
                }
                Job::Ready(hits) => {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for hit in hits {
                                let title = passage_title(&hit.passage);
                                let row =
                                    ui.selectable_label(false, format!("{title}\n{}", hit.text));
                                if row.clicked() {
                                    actions.push(Action::Navigate {
                                        passage: hit.passage.clone(),
                                    });
                                }
                            }
                        });
                }
            }
        });
}
