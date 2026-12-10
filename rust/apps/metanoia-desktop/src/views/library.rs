//! Library tab: bookmarks and highlights. Click an entry to open its verse.

use egui::{RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, Passage, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::space;

use super::set_label;

use crate::format::book_display_name;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Library");
    ui.add_space(space::SM);
    let version = state.passage.version.clone();
    match &state.library {
        Job::Idle => {
            // TODO(brand-empty-state): faded emblem above this hint once `brand` lands on base.
            ui.label("Bookmarks and highlights appear here.");
        }
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading library...");
            });
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load library: {err}")).color(p.danger));
        }
        Job::Ready(data) => {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    section_header(ui, "Bookmarks");
                    if data.bookmarks.is_empty() {
                        ui.label("No bookmarks.");
                    }
                    for b in &data.bookmarks {
                        let text =
                            format!("{} {}:{}", book_display_name(&b.book), b.chapter, b.verse);
                        let row = ui.selectable_label(
                            false,
                            format!("{text}\n{}", b.note.clone().unwrap_or_default()),
                        );
                        set_label(&row, egui::Role::ListItem, &format!("Bookmark {text}"));
                        super::context_menu::attach_library_item_menu(
                            &row,
                            &version,
                            &b.book,
                            b.chapter,
                            b.verse,
                            b.note.as_deref(),
                            actions,
                        );
                        if row.clicked() {
                            open(actions, &version, &b.book, b.chapter, b.verse);
                        }
                    }
                    ui.add_space(space::MD);
                    section_header(ui, "Highlights");
                    if data.highlights.is_empty() {
                        ui.label("No highlights.");
                    }
                    for h in &data.highlights {
                        let text =
                            format!("{} {}:{}", book_display_name(&h.book), h.chapter, h.verse);
                        let row =
                            ui.selectable_label(false, format!("{text} \u{00b7} {}", h.color));
                        set_label(&row, egui::Role::ListItem, &format!("Highlight {text}"));
                        super::context_menu::attach_library_item_menu(
                            &row, &version, &h.book, h.chapter, h.verse, None, actions,
                        );
                        if row.clicked() {
                            open(actions, &version, &h.book, h.chapter, h.verse);
                        }
                        ui.add_space(space::XS);
                    }
                });
        }
    }
}

fn open(actions: &mut Vec<Action>, version: &str, book: &str, chapter: u16, verse: u16) {
    actions.push(Action::OpenVerse {
        passage: Passage::new(version, book, chapter, Some(verse)),
        verse,
    });
}
