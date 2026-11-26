//! Reading column: the chapter as verse rows, each with hover actions.

use egui::{RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};
use metanoia_ui::tokens::{highlight_color, size, space};
use metanoia_ui::{verse_row_styled, VerseStyle};

use super::{note_editor_id, record_verse, select_only};
use crate::format::passage_title;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    ui.add_space(space::XS);
    ui.label(
        RichText::new(passage_title(&state.passage))
            .size(size::XL)
            .strong(),
    );
    ui.add_space(space::SM);
    match &state.chapter {
        Job::Idle => {}
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Loading chapter...");
            });
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load this chapter: {err}")).color(p.danger));
        }
        Job::Ready(verses) => {
            let style = VerseStyle {
                font_size: state.settings.english_font_size as f32,
                show_number: state.settings.show_verse_numbers,
            };
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for verse in verses {
                        let n = verse.number;
                        let selected = state.selection.contains(&n);
                        let highlight = state
                            .annotations
                            .highlights
                            .get(&n)
                            .and_then(|c| highlight_color(c));
                        let has_note = state
                            .annotations
                            .notes
                            .get(&n)
                            .is_some_and(|notes| !notes.is_empty());
                        let bookmarked = state.annotations.bookmarks.contains_key(&n);
                        let r = verse_row_styled(
                            ui,
                            &style,
                            n,
                            &verse.text,
                            selected,
                            highlight,
                            has_note,
                            bookmarked,
                        );
                        record_verse(&r, n, &verse.text);
                        if r.row.clicked() {
                            actions.push(Action::SelectVerse { number: n });
                        }
                        if r.highlight.clicked() {
                            select_only(state, n, actions);
                            let color = if highlight.is_some() {
                                None
                            } else {
                                Some("gold".to_string())
                            };
                            actions.push(Action::HighlightVerse { color });
                        }
                        if r.note.clicked() {
                            select_only(state, n, actions);
                            if !state.inspector_open {
                                actions.push(Action::ToggleInspector);
                            }
                            ui.ctx().memory_mut(|m| m.request_focus(note_editor_id()));
                        }
                        if r.bookmark.clicked() {
                            select_only(state, n, actions);
                            actions.push(Action::ToggleBookmark);
                        }
                        if r.copy.clicked() {
                            select_only(state, n, actions);
                            actions.push(Action::CopyVerse);
                        }
                        if r.study.clicked() {
                            if !state.inspector_open {
                                actions.push(Action::ToggleInspector);
                            }
                            select_only(state, n, actions);
                        }
                        ui.add_space(space::XS);
                    }
                });
        }
    }
}
