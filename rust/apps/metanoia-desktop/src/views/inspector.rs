//! Right glass inspector: study context for the selected verse, its notes, and the note editor.

use egui::{Frame, Id, Panel, Rect, RichText, Role, ScrollArea, Sense, TextEdit, Ui};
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

/// Width of the drag strip on the inspector's left edge.
const DIVIDER_GRIP: f32 = 6.0;

fn live_width_id() -> Id {
    Id::unique("metanoia.inspector.live_width")
}

/// Draws the inspector at the divider position stored in settings, with a grip on its left edge.
/// While the grip is dragged the width follows the pointer (kept in egui memory); when the drag
/// ends, the new position is returned as a fraction of the window so the caller can persist it.
pub fn show(
    ui: &mut Ui,
    state: &State,
    sink: &mut GlassPanels<'_>,
    actions: &mut Vec<Action>,
) -> Option<f32> {
    let window = ui.ctx().content_rect().width();
    let (min, max) = (240.0, window * 0.6);
    let stored = (state.settings.divider_fraction * window).clamp(min, max);
    let width = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(live_width_id()))
        .unwrap_or(stored)
        .clamp(min, max);
    let inner = Panel::right("inspector")
        .exact_size(width)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect().shrink(space::SM);
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z4, |ui| {
                content(ui, state, actions);
            });
            let panel = ui.max_rect();
            let grip = Rect::from_min_size(panel.min, egui::vec2(DIVIDER_GRIP, panel.height()));
            ui.interact(grip, Id::unique("metanoia.inspector.grip"), Sense::drag())
        });
    let grip = inner.inner;
    if grip.dragged() {
        let next = (width - grip.drag_delta().x).clamp(min, max);
        ui.ctx().data_mut(|d| d.insert_temp(live_width_id(), next));
    }
    if grip.drag_stopped() {
        let final_width = ui
            .ctx()
            .data(|d| d.get_temp::<f32>(live_width_id()))
            .unwrap_or(width);
        ui.ctx().data_mut(|d| d.remove::<f32>(live_width_id()));
        return Some((final_width / window).clamp(0.2, 0.8));
    }
    None
}

fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Inspector");
    ui.add_space(space::SM);
    let Some(verse) = state.selection.iter().next().copied() else {
        empty_state(ui);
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
                    ot_notice(ui, state, data);
                    for (i, word) in data.words.iter().enumerate() {
                        let text = word_text(word);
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
                        lexicon_footer(ui, data);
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

/// One interlinear row: surface, lemma, morphology, Strong's number and gloss.
pub fn word_text(word: &metanoia_state::StudyWord) -> String {
    let mut parts = vec![word.original_text.clone()];
    for extra in [&word.lemma, &word.morph, &word.strongs, &word.translation] {
        if !extra.is_empty() {
            parts.push(extra.clone());
        }
    }
    parts.join("  ")
}

/// Shown instead of an interlinear for OT books until the Swete Greek text ships.
pub fn ot_notice(ui: &mut Ui, state: &State, data: &metanoia_state::StudyData) {
    let old = metanoia_core::canon::find_book(&state.passage.book)
        .is_some_and(|b| b.testament == metanoia_core::canon::Testament::Old);
    if data.words.is_empty() && old {
        ui.label(RichText::new("Greek OT coming (Swete)").size(size::SM));
    }
}

/// License line the lexicon source requires (CC-BY-SA), shown under the entry.
pub fn lexicon_footer(ui: &mut Ui, data: &metanoia_state::StudyData) {
    let Some(lex) = &data.lexicon else {
        return;
    };
    if lex.license.is_empty() && lex.attribution.is_empty() {
        return;
    }
    ui.add_space(space::XS);
    let text =
        RichText::new(format!("Lexicon ({}): {}", lex.license, lex.attribution)).size(size::XS);
    let footer = ui.label(text);
    set_label(&footer, Role::Label, "Lexicon attribution");
}

/// Faded emblem over a one-line hint, centred in the panel.
fn empty_state(ui: &mut Ui) {
    let p = metanoia_ui::current_palette(ui.ctx());
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).min(120.0));
        ui.add(metanoia_ui::brand::emblem_image(72.0).tint(egui::Color32::from_white_alpha(70)));
        ui.add_space(space::MD);
        ui.label(RichText::new("Select a verse to see its study context.").color(p.fg_muted));
    });
}
