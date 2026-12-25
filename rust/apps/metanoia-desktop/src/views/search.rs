//! Search tab: results of the last submitted query. Clicking one opens its verse.

use egui::{RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::set_label;

use crate::format::passage_title;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Search scripture");
    ui.horizontal_wrapped(|ui| {
        // Share the top bar field and its keyboard focus ID, including on narrow windows.
        let width = (ui.available_width() - 138.0).max(100.0);
        super::top_bar::search_box(ui, state, actions, width);
        let find = ui.add_enabled(
            !state.search_query.trim().is_empty(),
            egui::Button::new("Find"),
        );
        set_label(&find, egui::Role::Button, "Find verses");
        if find.clicked() {
            actions.push(Action::SubmitSearch);
        }
        if !state.search_query.is_empty() {
            let clear = ui.button("Clear");
            set_label(&clear, egui::Role::Button, "Clear search");
            if clear.clicked() {
                actions.push(Action::ClearSearch);
                ui.ctx()
                    .memory_mut(|m| m.request_focus(super::top_bar::search_id()));
            }
        }
    });
    ui.add_space(space::SM);
    match &state.search {
        Job::Idle => {
            ui.label("Enter a word or phrase and press Enter to find verses.");
        }
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Searching...");
            });
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Search failed: {err}")).color(p.danger));
        }
        Job::Ready(hits) if hits.is_empty() => {
            ui.label("No matching verses. Try a shorter phrase or check the spelling.");
        }
        Job::Ready(hits) => {
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    hits.len(),
                    if hits.len() == 1 { "result" } else { "results" }
                ))
                .size(size::SM),
            );
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (index, hit) in hits.iter().enumerate() {
                        let title = passage_title(&hit.passage);
                        let row = ui.add_sized(
                            [ui.available_width(), 0.0],
                            egui::Button::selectable(false, format!("{title}\n{}", hit.text))
                                .wrap(),
                        );
                        set_label(&row, egui::Role::ListItem, &title);
                        super::context_menu::attach_search_hit_menu(
                            &row,
                            index,
                            &hit.passage,
                            &hit.text,
                            actions,
                        );
                        if row.clicked() {
                            actions.push(Action::OpenSearchHit { index });
                        }
                        ui.add_space(space::XS);
                    }
                });
        }
    }
}
