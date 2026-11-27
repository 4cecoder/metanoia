//! Study tab: interlinear words, Strong's lexicon entry and cross references for the selected verse.

use egui::{RichText, Ui};
use metanoia_state::{Action, Job, Passage, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::set_label;

use crate::format::book_display_name;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Study");
    ui.add_space(space::SM);
    let Some(verse) = state.selection.iter().next().copied() else {
        ui.label("Select a verse in the Reader to study it.");
        return;
    };
    ui.label(format!(
        "{} {}:{}",
        book_display_name(&state.passage.book),
        state.passage.chapter,
        verse
    ));
    ui.add_space(space::SM);
    match &state.study {
        Job::Idle => {
            ui.label("Loading study...");
        }
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading study...");
            });
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load study: {err}")).color(p.danger));
        }
        Job::Ready(data) if data.verse != verse => {
            ui.label("Loading study...");
        }
        Job::Ready(data) => {
            // Long interlinear lists scroll inside the card instead of spilling past it.
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| study_columns(ui, state, data, actions));
        }
    }
}

fn study_columns(
    ui: &mut Ui,
    state: &State,
    data: &metanoia_state::StudyData,
    actions: &mut Vec<Action>,
) {
    {
        {
            ui.columns(2, |cols| {
                let ui = &mut cols[0];
                section_header(ui, "Interlinear");
                super::inspector::ot_notice(ui, state, data);
                for (i, word) in data.words.iter().enumerate() {
                    let text = super::inspector::word_text(word);
                    let row = ui.selectable_label(data.selected_word == Some(i), text);
                    set_label(&row, egui::Role::ListItem, &format!("Word {}", i + 1));
                    if row.clicked() {
                        actions.push(Action::SelectWord { index: i });
                    }
                }
                let ui = &mut cols[1];
                section_header(ui, "Lexicon");
                match &data.lexicon {
                    Some(lex) => {
                        ui.label(
                            RichText::new(&lex.lemma)
                                .size(size::LG)
                                .color(metanoia_ui::current_palette(ui.ctx()).fg_primary),
                        );
                        ui.label(format!("{} \u{00b7} {}", lex.strongs, lex.transliteration));
                        ui.label(&lex.definition);
                        if !lex.usage.is_empty() {
                            ui.label(RichText::new(&lex.usage).size(size::SM));
                        }
                    }
                    None => {
                        ui.label("Select a word to see its entry.");
                    }
                }
                super::inspector::lexicon_footer(ui, data);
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
            });
        }
    }
}
