//! Status pill: passage, verse count, background spinner, and the latest error. The caller places
//! it on the reading column's centre line, below the card.

use egui::{Rect, RichText, Ui};
use metanoia_state::{Job, State};
use metanoia_ui::tokens::{radius, size};
use metanoia_ui::{glass_panel_at, toast, Depth};

use super::busy;
use crate::format::passage_title;
use crate::glass::GlassPanels;

pub fn show(
    ui: &mut Ui,
    rect: Rect,
    state: &State,
    last_error: Option<&str>,
    sink: &mut GlassPanels<'_>,
) {
    glass_panel_at(ui, sink, rect, radius::PILL, Depth::Z2, |ui| {
        ui.horizontal_centered(|ui| {
            if busy(state) {
                ui.spinner();
            }
            let text = match &state.chapter {
                Job::Loading => format!("Loading {}", passage_title(&state.passage)),
                Job::Failed(err) => format!("Could not load chapter: {err}"),
                Job::Ready(verses) if verses.is_empty() => format!(
                    "{} \u{00b7} Not in {}",
                    passage_title(&state.passage),
                    crate::format::witness_short(&state.passage.version)
                ),
                Job::Ready(verses) => format!(
                    "{} \u{00b7} {} verses",
                    passage_title(&state.passage),
                    verses.len()
                ),
                Job::Idle => passage_title(&state.passage),
            };
            let p = metanoia_ui::current_palette(ui.ctx());
            // Truncate rather than wrap: the pill is one line tall (QA 2026-11-29, 520 px).
            ui.add(
                egui::Label::new(RichText::new(text).size(size::SM).color(p.fg_muted)).truncate(),
            );
            let error = state.user_error.as_deref().or(last_error);
            if let Some(err) = error {
                toast(ui, err, true);
            }
        });
    });
}
