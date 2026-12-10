//! Notes tab: every note the user has written. Click to open its verse, or delete it.

use egui::{Button, RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::set_label;

use crate::format::book_display_name;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Notes");
    ui.add_space(space::SM);
    match &state.notes_list {
        Job::Idle => {
            ui.label("Notes appear here.");
        }
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading notes...");
            });
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load notes: {err}")).color(p.danger));
        }
        Job::Ready(notes) if notes.is_empty() => {
            ui.label("No notes yet. Use Note on a verse in the Reader.");
        }
        Job::Ready(notes) => {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for note in notes {
                        ui.horizontal(|ui| {
                            let title = format!(
                                "{} {}:{}",
                                book_display_name(&note.book),
                                note.chapter,
                                note.verse
                            );
                            let open = ui.selectable_label(
                                false,
                                RichText::new(&title)
                                    .color(metanoia_ui::current_palette(ui.ctx()).fg_primary),
                            );
                            set_label(&open, egui::Role::ListItem, &title);
                            super::context_menu::attach_note_item_menu(
                                &open,
                                note.id,
                                &note.book,
                                note.chapter,
                                note.verse,
                                &note.content,
                                actions,
                            );
                            if open.clicked() {
                                actions.push(Action::OpenNote { id: note.id });
                            }
                            ui.label(RichText::new(&note.created_at).size(size::XS));
                        });
                        ui.label(&note.content);
                        let delete = ui.add(Button::new("Delete").small());
                        set_label(
                            &delete,
                            egui::Role::Button,
                            &format!("Delete note {}", note.id),
                        );
                        if delete.clicked() {
                            actions.push(Action::DeleteNote { id: note.id });
                        }
                        ui.add_space(space::SM);
                    }
                });
        }
    }
}
