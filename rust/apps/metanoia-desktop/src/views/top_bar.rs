//! Top glass bar: passage picker, version, search field and narration controls.

use egui::{ComboBox, DragValue, Frame, Key, Panel, Role, TextEdit, Ui};
use metanoia_state::{Action, Passage, State, Tab};
use metanoia_ui::tokens::{radius, space};
use metanoia_ui::{glass_button, glass_panel_at, icon_button, Depth, Icon};

use crate::catalog::Catalog;
use crate::format::{book_display_name, chapter_of_label, clamp_chapter};
use crate::glass::GlassPanels;

use super::set_label;

/// Id of the search field, so the Cmd+K shortcut can focus it.
pub fn search_id() -> egui::Id {
    egui::Id::unique("metanoia.search_field")
}

pub fn show(
    ui: &mut Ui,
    state: &State,
    catalog: &Catalog,
    sink: &mut GlassPanels<'_>,
    actions: &mut Vec<Action>,
) {
    Panel::top("top_bar")
        .exact_size(80.0)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect().shrink(space::SM);
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z2, |ui| {
                ui.horizontal_centered(|ui| {
                    passage_picker(ui, state, catalog, actions);
                    search_field(ui, state, actions);
                    narration(ui, state, actions);
                });
            });
        });
}

fn passage_picker(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    let passage = &state.passage;
    let books = catalog.book_names(&passage.version);

    let book_combo = ComboBox::from_id_salt("book")
        .selected_text(book_display_name(&passage.book))
        .width(170.0)
        .show_ui(ui, |ui| {
            for name in &books {
                let selected = *name == passage.book;
                if ui
                    .selectable_label(selected, book_display_name(name))
                    .clicked()
                {
                    actions.push(Action::Navigate {
                        passage: Passage::new(&passage.version, name, 1, None),
                    });
                }
            }
        });
    set_label(&book_combo.response, Role::ComboBox, "Book");

    let count = catalog.chapter_count(&passage.version, &passage.book);
    let prev = icon_button(ui, Icon::ChevronLeft, "Previous chapter");
    set_label(&prev, Role::Button, "Previous chapter");
    if prev.clicked() {
        actions.push(Action::PrevChapter);
    }

    let mut chapter = passage.chapter;
    let max = count.unwrap_or(1).max(1);
    let drag = ui.add(DragValue::new(&mut chapter).range(1..=max).speed(0.1));
    set_label(&drag, Role::SpinButton, "Chapter");
    if drag.changed() {
        actions.push(Action::Navigate {
            passage: Passage::new(
                &passage.version,
                &passage.book,
                clamp_chapter(chapter, count),
                None,
            ),
        });
    }
    ui.label(chapter_of_label(count));

    let next = icon_button(ui, Icon::ChevronRight, "Next chapter");
    set_label(&next, Role::Button, "Next chapter");
    if next.clicked() {
        actions.push(Action::NextChapter);
    }

    let version_combo = ComboBox::from_id_salt("version")
        .selected_text(passage.version.clone())
        .width(90.0)
        .show_ui(ui, |ui| {
            for v in catalog.versions() {
                if ui.selectable_label(*v == passage.version, v).clicked() {
                    let c = catalog.chapter_count(v, &passage.book);
                    actions.push(Action::Navigate {
                        passage: Passage::new(
                            v,
                            &passage.book,
                            clamp_chapter(passage.chapter, c),
                            None,
                        ),
                    });
                }
            }
        });
    set_label(&version_combo.response, Role::ComboBox, "Version");
}

fn search_field(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let mut query = state.search_query.clone();
    let search = ui.add(
        TextEdit::singleline(&mut query)
            .id(search_id())
            .hint_text("Search scripture")
            .desired_width(220.0),
    );
    set_label(&search, Role::SearchInput, "Search");
    if search.changed() {
        actions.push(Action::SetSearchQuery { query });
    }
    if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        actions.push(Action::SubmitSearch);
        actions.push(Action::SwitchTab { tab: Tab::Search });
    }
}

fn narration(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let play = glass_button(ui, Some(Icon::Play), "Play", "Play narration", false);
    set_label(&play, Role::Button, "Play narration");
    if play.clicked() {
        actions.push(Action::TtsPlay);
    }
    let stop = glass_button(ui, Some(Icon::Square), "Stop", "Stop narration", false);
    set_label(&stop, Role::Button, "Stop narration");
    if stop.clicked() {
        actions.push(Action::TtsStop);
    }
    let inspector = glass_button(
        ui,
        Some(Icon::PanelRight),
        "Inspector",
        "Toggle inspector",
        state.inspector_open,
    );
    set_label(&inspector, Role::Button, "Toggle inspector");
    if inspector.clicked() {
        actions.push(Action::ToggleInspector);
    }
}
