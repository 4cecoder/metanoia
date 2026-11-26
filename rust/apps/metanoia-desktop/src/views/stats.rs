//! Stats tab: reading totals and streaks as tiles.

use egui::Ui;
use metanoia_state::{Action, Job, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::stat_tile;

use crate::format::book_display_name;

pub fn content(ui: &mut Ui, state: &State, _actions: &mut Vec<Action>) {
    section_header(ui, "Stats");
    ui.add_space(space::SM);
    match &state.stats {
        Job::Idle | Job::Loading => {
            ui.label("Loading stats...");
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(egui::RichText::new(format!("Could not load stats: {err}")).color(p.danger));
        }
        Job::Ready(s) => {
            ui.horizontal_wrapped(|ui| {
                stat_tile(ui, "Chapter reads", &s.total_reads.to_string(), "all time");
                stat_tile(
                    ui,
                    "Chapters read",
                    &s.chapters_read.to_string(),
                    "distinct",
                );
                stat_tile(ui, "Books read", &s.books_read.to_string(), "distinct");
                stat_tile(
                    ui,
                    "Current streak",
                    &format!("{} d", s.current_streak_days),
                    "days in a row",
                );
                stat_tile(
                    ui,
                    "Longest streak",
                    &format!("{} d", s.longest_streak_days),
                    "days in a row",
                );
                stat_tile(ui, "Last 7 days", &s.reads_last_7_days.to_string(), "reads");
                stat_tile(
                    ui,
                    "Last 30 days",
                    &s.reads_last_30_days.to_string(),
                    "reads",
                );
            });
            ui.add_space(space::LG);
            section_header(ui, "Most read");
            if s.most_read_books.is_empty() {
                ui.label("Read a chapter to start your history.");
            }
            for b in s.most_read_books.iter().take(8) {
                ui.label(
                    egui::RichText::new(format!("{}  {}", book_display_name(&b.book), b.count))
                        .size(size::MD),
                );
            }
        }
    }
}
