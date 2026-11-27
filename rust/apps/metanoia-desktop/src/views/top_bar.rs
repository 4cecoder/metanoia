//! Top glass bar: passage picker, version, search field and narration controls.

use egui::{ComboBox, DragValue, Frame, Key, Panel, RichText, Role, TextEdit, Ui};
use metanoia_db::corpus::{ENGLISH_BIBLE, GREEK_BIBLE};
use metanoia_state::{Action, Passage, SettingsPatch, State, Tab};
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

    let book_combo = ComboBox::from_id_salt("book")
        .selected_text(book_display_name(&passage.book))
        .width(170.0)
        .show_ui(ui, |ui| {
            for (section, books) in catalog.sections() {
                ui.label(RichText::new(section.label()).small().strong());
                for book in books {
                    let selected = book.work == passage.book;
                    if ui
                        .selectable_label(selected, book_display_name(&book.work))
                        .clicked()
                    {
                        actions.push(Action::Navigate {
                            passage: Passage::new(&passage.version, &book.work, 1, None),
                        });
                    }
                }
            }
        });
    set_label(&book_combo.response, Role::ComboBox, "Book");

    let count = catalog.chapter_count(&passage.book);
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

    witness_picker(ui, state, catalog, actions);
    parallel_controls(ui, state, catalog, actions);
}

/// Witness picker: the two continuous Bibles first, then every shipping witness grouped
/// by language. The last entry opens the source card of the current selection.
fn witness_picker(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    let passage = &state.passage;
    let combo = ComboBox::from_id_salt("witness")
        .selected_text(catalog.witness_label(&passage.version))
        .width(190.0)
        .show_ui(ui, |ui| {
            let mut choose = |ui: &mut Ui, id: &str, label: &str| {
                if ui.selectable_label(id == passage.version, label).clicked() {
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            primary_witness: Some(id.to_string()),
                            ..SettingsPatch::default()
                        },
                    });
                    actions.push(Action::Navigate {
                        passage: Passage::new(id, &passage.book, passage.chapter, None),
                    });
                }
            };
            ui.label(RichText::new("Continuous").small().strong());
            for id in [GREEK_BIBLE, ENGLISH_BIBLE] {
                choose(ui, id, &catalog.witness_label(id));
            }
            for (language, witnesses) in catalog.language_groups() {
                ui.label(RichText::new(language).small().strong());
                for w in witnesses {
                    choose(ui, &w.id, &w.name);
                }
            }
            ui.separator();
            if ui.button("Source card").clicked() {
                set_source_card(ui.ctx(), true);
            }
        });
    set_label(&combo.response, Role::ComboBox, "Witness");
}

/// The "Parallel" toggle and, while it is on, the second pane's witness.
fn parallel_controls(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    let s = &state.settings;
    let toggle = glass_button(ui, None, "Parallel", "Parallel", s.parallel);
    set_label(&toggle, Role::Button, "Parallel");
    if toggle.clicked() {
        actions.push(Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(!s.parallel),
                ..SettingsPatch::default()
            },
        });
    }
    if !s.parallel {
        return;
    }
    let combo = ComboBox::from_id_salt("second_witness")
        .selected_text(catalog.witness_label(&s.parallel_witness))
        .width(150.0)
        .show_ui(ui, |ui| {
            let mut ids: Vec<(String, String)> = [GREEK_BIBLE, ENGLISH_BIBLE]
                .iter()
                .map(|id| ((*id).to_string(), catalog.witness_label(id)))
                .collect();
            ids.extend(
                catalog
                    .witnesses()
                    .iter()
                    .map(|w| (w.id.clone(), w.name.clone())),
            );
            for (id, label) in ids {
                if ui
                    .selectable_label(id == s.parallel_witness, label)
                    .clicked()
                {
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            parallel_witness: Some(id),
                            ..SettingsPatch::default()
                        },
                    });
                }
            }
        });
    set_label(&combo.response, Role::ComboBox, "Second witness");
}

fn source_card_id() -> egui::Id {
    egui::Id::unique("metanoia.source_card_open")
}

fn set_source_card(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(source_card_id(), open));
}

/// Floating card with edition, license and attribution of the selected witness (for the
/// composites, of every witness they draw from). Opened from the witness picker.
pub fn source_card(ctx: &egui::Context, state: &State, catalog: &Catalog) {
    let mut open: bool = ctx.data(|d| d.get_temp(source_card_id())).unwrap_or(false);
    if !open {
        return;
    }
    let id = &state.passage.version;
    egui::Window::new("Source card")
        .open(&mut open)
        .collapsible(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(catalog.witness_label(id)).strong());
            let shown = catalog.concrete_witnesses(id);
            if shown.is_empty() {
                ui.label("No source information for this witness.");
            }
            for w in shown {
                ui.separator();
                ui.label(RichText::new(&w.name).strong());
                ui.label(format!("Edition: {}", w.edition));
                ui.label(format!(
                    "Language: {} ({})",
                    crate::catalog::language_name(&w.language),
                    w.script
                ));
                ui.label(format!("License: {}", w.license));
                ui.label(format!("Attribution: {}", w.attribution));
                if !w.source_url.is_empty() {
                    ui.label(format!("Source: {}", w.source_url));
                }
            }
        });
    set_source_card(ctx, open);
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
