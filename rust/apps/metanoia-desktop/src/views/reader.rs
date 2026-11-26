//! Central reader: the chapter as a scrollable list of numbered verses.

use egui::text::LayoutJob;
use egui::{CentralPanel, FontId, RichText, ScrollArea, TextFormat, Ui, WidgetInfo};
use metanoia_state::{Action, Job, State};

use crate::format::{passage_title, verse_label};
use crate::theme;

pub fn show(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    CentralPanel::default().show(ui, |ui| {
        ui.add_space(8.0);
        ui.heading(passage_title(&state.passage));
        ui.add_space(8.0);
        match &state.chapter {
            Job::Idle => {}
            Job::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading chapter...");
                });
            }
            Job::Failed(err) => {
                ui.label(
                    RichText::new(format!("Could not load this chapter: {err}")).color(theme::RED),
                );
            }
            Job::Ready(verses) => {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let size = state.settings.english_font_size as f32;
                        for verse in verses {
                            let selected = state.selection.contains(&verse.number);
                            let mut job = LayoutJob::default();
                            job.append(
                                &format!("{}  ", verse.number),
                                0.0,
                                TextFormat {
                                    font_id: FontId::proportional(size * 0.8),
                                    color: if selected { theme::GOLD } else { theme::ACCENT },
                                    ..Default::default()
                                },
                            );
                            job.append(
                                &verse.text,
                                0.0,
                                TextFormat {
                                    font_id: FontId::proportional(size),
                                    color: theme::FG,
                                    ..Default::default()
                                },
                            );
                            let row = ui.selectable_label(selected, job);
                            let label = verse_label(verse.number);
                            let text = verse.text.clone();
                            row.widget_info(move || {
                                let mut info = WidgetInfo::selected(
                                    egui::Role::ListItem,
                                    true,
                                    selected,
                                    label.clone(),
                                );
                                info.current_text_value = Some(text.clone());
                                info
                            });
                            if row.clicked() {
                                actions.push(Action::SelectVerse {
                                    number: verse.number,
                                });
                            }
                        }
                    });
            }
        }
    });
}
