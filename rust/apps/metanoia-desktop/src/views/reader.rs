//! Reading column: the chapter as verse rows, each with hover actions. The column is centred in
//! the card and is at most the 72ch measure plus the number and action columns.

use egui::{RichText, ScrollArea, Ui};
use metanoia_state::{Action, Job, State};
use metanoia_ui::tokens::{highlight_color, size, space};
use metanoia_ui::{current_palette, verse_column_width, verse_row_styled, VerseStyle};

use super::{note_editor_id, record_verse, select_only};
use crate::format::passage_title;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let style = VerseStyle {
        font_size: state.settings.english_font_size as f32,
        show_number: state.settings.show_verse_numbers,
    };
    let column = verse_column_width(&style);
    ui.add_space(space::XS);
    centred_column(ui, column, |ui| {
        let p = current_palette(ui.ctx());
        // Indented by the verse-number column so the heading lines up with the scripture.
        ui.horizontal(|ui| {
            if style.show_number {
                ui.add_space(number_indent());
            }
            ui.label(
                RichText::new(passage_title(&state.passage))
                    .size(size::XL)
                    .color(p.fg_primary),
            );
        });
    });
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
            let p = current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load this chapter: {err}")).color(p.danger));
        }
        Job::Ready(verses) => {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    centred_column(ui, column, |ui| {
                        for verse in verses {
                            verse_row(ui, &style, state, actions, verse);
                            ui.add_space(space::XS);
                        }
                    });
                });
        }
    }
}

/// Width of the verse-number column (matches `metanoia_ui`'s verse rows).
const NUMBER_INDENT: f32 = 28.0;

fn number_indent() -> f32 {
    NUMBER_INDENT
}

/// Runs `add` in a column `width` points wide, centred in the available width (or full width when
/// the window is narrower).
fn centred_column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let avail = ui.available_width();
    let col = width.min(avail);
    let pad = ((avail - col) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(col);
            add(ui);
        });
    });
}

fn verse_row(
    ui: &mut Ui,
    style: &VerseStyle,
    state: &State,
    actions: &mut Vec<Action>,
    verse: &metanoia_state::Verse,
) {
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
        style,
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
}
