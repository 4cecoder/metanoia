//! Search tab: results of the last submitted query. Clicking one opens its verse.

use egui::{RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::set_label;

use crate::format::passage_title;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Search");
    ui.add_space(space::SM);
    match &state.search {
        Job::Idle => {
            ui.label("Type in the search field at the top and press Enter.");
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
            ui.label("No matches.");
        }
        Job::Ready(hits) => {
            ui.label(RichText::new(format!("{} results", hits.len())).size(size::SM));
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (index, hit) in hits.iter().enumerate() {
                        let title = passage_title(&hit.passage);
                        let row = ui.selectable_label(false, format!("{title}\n{}", hit.text));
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
