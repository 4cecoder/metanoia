//! Right glass inspector: study context for the selected verse, its notes, and the note editor.

use egui::{Frame, Id, Panel, RichText, Role, ScrollArea, TextEdit, Ui};
use metanoia_state::{Action, Job, Passage, State};
use metanoia_ui::tokens::{radius, size, space};
use metanoia_ui::{glass_panel_at, section_header, Depth};

use super::set_label;

use super::note_editor_id;
use crate::format::book_display_name;
use crate::glass::GlassPanels;

fn draft_id() -> Id {
    Id::unique("metanoia.note_draft")
}

pub fn show(ui: &mut Ui, state: &State, sink: &mut GlassPanels<'_>, actions: &mut Vec<Action>) {
    Panel::right("inspector")
        .exact_size(340.0)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect().shrink(space::SM);
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z4, |ui| {
                content(ui, state, actions);
            });
        });
}

fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Inspector");
    ui.add_space(space::SM);
    let Some(verse) = state.selection.iter().next().copied() else {
        ui.label("Select a verse to see its study context.");
        return;
    };
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "{} {}:{}",
                    book_display_name(&state.passage.book),
                    state.passage.chapter,
                    verse
                ))
                .size(size::LG)
                .color(metanoia_ui::current_palette(ui.ctx()).fg_primary),
            );
            ui.add_space(space::SM);

            if let Job::Ready(data) = &state.study {
                if data.verse == verse {
                    section_header(ui, "Interlinear");
                    for (i, word) in data.words.iter().enumerate() {
                        let text = format!(
                            "{}  {}  {}",
                            word.original_text, word.strongs, word.translation
                        );
                        let row = ui.selectable_label(data.selected_word == Some(i), text);
                        set_label(&row, Role::ListItem, &format!("Word {}", i + 1));
                        if row.clicked() {
                            actions.push(Action::SelectWord { index: i });
                        }
                    }
                    if let Some(lex) = &data.lexicon {
                        ui.add_space(space::SM);
                        section_header(ui, "Lexicon");
                        ui.label(
                            RichText::new(&lex.lemma)
                                .color(metanoia_ui::current_palette(ui.ctx()).fg_primary),
                        );
                        ui.label(&lex.definition);
                    }
                    if !data.cross_refs.is_empty() {
                        ui.add_space(space::SM);
                        section_header(ui, "Cross references");
                        for cr in &data.cross_refs {
                            let label = format!(
                                "{} {}:{}",
                                book_display_name(&cr.to_book),
                                cr.to_chapter,
                                cr.to_verse
                            );
                            if ui.button(&label).clicked() {
                                actions.push(Action::OpenVerse {
                                    passage: Passage::new(
                                        &state.passage.version,
                                        &cr.to_book,
                                        cr.to_chapter,
                                        Some(cr.to_verse),
                                    ),
                                    verse: cr.to_verse,
                                });
                            }
                        }
                    }
                }
            }

            ui.add_space(space::MD);
            section_header(ui, "Notes");
            match state.annotations.notes.get(&verse) {
                Some(notes) if !notes.is_empty() => {
                    for note in notes {
                        ui.label(&note.content);
                        let delete = ui.small_button("Delete");
                        set_label(&delete, Role::Button, &format!("Delete note {}", note.id));
                        if delete.clicked() {
                            actions.push(Action::DeleteNote { id: note.id });
                        }
                    }
                }
                _ => {
                    ui.label(RichText::new("No notes on this verse.").size(size::SM));
                }
            }
            ui.add_space(space::SM);

            let mut draft: String = ui
                .data(|d| d.get_temp::<String>(draft_id()))
                .unwrap_or_default();
            let editor = ui.add(
                TextEdit::multiline(&mut draft)
                    .id(note_editor_id())
                    .hint_text("Write a note for this verse")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            set_label(&editor, Role::MultilineTextInput, "Note text");
            let save = ui.button("Save note");
            if save.clicked() && !draft.trim().is_empty() {
                actions.push(Action::SaveNote {
                    text: draft.clone(),
                });
                draft.clear();
            }
            ui.data_mut(|d| d.insert_temp(draft_id(), draft));
        });
}
