//! Top bar: book picker, chapter controls, version picker, search field.

use egui::{Button, ComboBox, DragValue, Panel, Ui};
use metanoia_state::{Action, Passage, State};

use crate::catalog::Catalog;
use crate::format::{book_display_name, chapter_of_label, clamp_chapter};
use crate::theme;
use crate::views::set_label;

pub fn show(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    Panel::top("top_bar").show(ui, |ui| {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let passage = &state.passage;
            let books = catalog.book_names(&passage.version);

            let book_combo = ComboBox::from_id_salt("book")
                .selected_text(book_display_name(&passage.book))
                .width(180.0)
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
            set_label(&book_combo.response, egui::Role::ComboBox, "Book");

            let count = catalog.chapter_count(&passage.version, &passage.book);
            let prev = ui
                .add(Button::new("\u{2039}").min_size(egui::vec2(28.0, 0.0)))
                .on_hover_text("Previous chapter");
            set_label(&prev, egui::Role::Button, "Previous chapter");
            if prev.clicked() {
                actions.push(Action::PrevChapter);
            }

            let mut chapter = passage.chapter;
            let max = count.unwrap_or(1).max(1);
            let drag = ui.add(DragValue::new(&mut chapter).range(1..=max).speed(0.1));
            set_label(&drag, egui::Role::SpinButton, "Chapter");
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
            ui.label(egui::RichText::new(chapter_of_label(count)).color(theme::FG_DIM));

            let next = ui
                .add(Button::new("\u{203a}").min_size(egui::vec2(28.0, 0.0)))
                .on_hover_text("Next chapter");
            set_label(&next, egui::Role::Button, "Next chapter");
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
            set_label(&version_combo.response, egui::Role::ComboBox, "Version");

            let mut query = state.search_query.clone();
            let search = ui.add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text("Search Scripture")
                    .desired_width(f32::INFINITY),
            );
            set_label(&search, egui::Role::SearchInput, "Search");
            if search.changed() {
                actions.push(Action::SetSearchQuery { query });
            }
            if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                actions.push(Action::SubmitSearch);
            }
        });
        ui.add_space(6.0);
    });
}
