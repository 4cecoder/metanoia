//! Universal dynamic right-click context menus across every Desktop page and flow.
//!
//! Provides:
//! - Page-level smart fallback menus (`page_context_menu`) so right-clicking any empty area or
//!   header still offers relevant actions for the active tab, passage, and TTS state.
//! - Status-bar context menu (`status_bar_context_menu`).
//! - Reusable item-level context menus for Search hits, Bookmarks, Highlights, Notes, Chibi
//!   Narrator cards, and Stats chapters.

use egui::{Id, Response, Sense, Ui};
use metanoia_state::{Action, Passage, SettingsPatch, State, Tab, TtsStatus};

use crate::format::{book_display_name, passage_title};

/// Attaches the dynamic page-level context menu to the background of a panel.
/// Call BEFORE rendering child widgets so child-specific `.context_menu(...)` handlers win.
pub fn attach_page_context_menu(
    ui: &mut Ui,
    rect: egui::Rect,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let tab_tag = format!("{:?}", state.active_tab);
    let resp = ui.interact(
        rect,
        ui.scope_id().with(("metanoia.page_ctx", tab_tag)),
        Sense::click(),
    );
    resp.context_menu(|ui| {
        render_page_menu_items(ui, state, actions);
    });
}

/// Attaches a dynamic context menu to the full-width bottom studio status bar.
pub fn attach_status_bar_menu(
    ui: &mut Ui,
    bar_rect: egui::Rect,
    state: &State,
    actions: &mut Vec<Action>,
) {
    let resp = ui.interact(
        bar_rect,
        Id::unique("metanoia.status_bar_ctx"),
        Sense::click(),
    );
    resp.context_menu(|ui| {
        render_narration_actions(ui, state, actions);
        ui.separator();
        let title = passage_title(&state.passage);
        if ui.button(format!("Copy reference ({title})")).clicked() {
            ui.ctx().copy_text(title);
            ui.close();
        }
        if ui.button("Open Voice Hub").clicked() {
            actions.push(Action::SwitchTab { tab: Tab::Voice });
            ui.close();
        }
        if ui.button("Share Voice over LAN (QR)").clicked() {
            super::voice::open_share_subpage(ui.ctx());
            actions.push(Action::SwitchTab { tab: Tab::Voice });
            ui.close();
        }
        ui.separator();
        render_view_toggles(ui, state, actions);
    });
}

fn render_page_menu_items(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    ui.set_min_width(210.0);
    let title = passage_title(&state.passage);

    // 1. Tab-specific primary actions
    match state.active_tab {
        Tab::Reader => {
            if ui.button(format!("Copy reference ({title})")).clicked() {
                ui.ctx().copy_text(title);
                ui.close();
            }
            if ui.button("Open Greek Study & Tutor").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Study });
                ui.close();
            }
            if ui.button("Open Voice Hub").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Voice });
                ui.close();
            }
        }
        Tab::Search => {
            if ui.button("Focus search bar (Cmd+K)").clicked() {
                super::top_bar::open_search(ui.ctx());
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
        Tab::Study => {
            if ui.button(format!("Open {title} in Reader")).clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
            if ui.button(format!("Copy reference ({title})")).clicked() {
                ui.ctx().copy_text(title);
                ui.close();
            }
        }
        Tab::Notes => {
            if ui.button("Refresh Notes").clicked() {
                actions.push(Action::LoadNotes);
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
        Tab::Library => {
            if ui.button("Refresh Library").clicked() {
                actions.push(Action::LoadLibrary);
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
        Tab::Voice => {
            if ui.button("Share a Voice over LAN (QR)").clicked() {
                super::voice::open_share_subpage(ui.ctx());
                ui.close();
            }
            if ui.button("Open Narrators Gallery").clicked() {
                super::voice::open_subpage(ui.ctx(), 1);
                ui.close();
            }
            if ui.button("Open Models & LAN Cache").clicked() {
                super::voice::open_subpage(ui.ctx(), 4);
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
        Tab::Stats => {
            if ui.button("Refresh Reading Stats").clicked() {
                actions.push(Action::LoadStats);
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
        Tab::Settings => {
            let is_dark = state.settings.theme_mode.eq_ignore_ascii_case("dark");
            let next_theme = if is_dark { "light" } else { "dark" };
            let label = if is_dark {
                "Switch to Light Theme"
            } else {
                "Switch to Dark Theme"
            };
            if ui.button(label).clicked() {
                actions.push(Action::UpdateSettings {
                    patch: SettingsPatch {
                        theme_mode: Some(next_theme.to_string()),
                        ..SettingsPatch::default()
                    },
                });
                ui.close();
            }
            if ui.button("Back to Reader").clicked() {
                actions.push(Action::SwitchTab { tab: Tab::Reader });
                ui.close();
            }
        }
    }

    ui.separator();
    render_narration_actions(ui, state, actions);
    ui.separator();
    render_view_toggles(ui, state, actions);
}

fn render_narration_actions(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    match state.tts.status {
        TtsStatus::Playing | TtsStatus::Synthesizing => {
            if ui.button("Pause Narration").clicked() {
                actions.push(Action::TtsPause);
                ui.close();
            }
            if ui.button("Stop Narration").clicked() {
                actions.push(Action::TtsStop);
                ui.close();
            }
        }
        TtsStatus::Paused => {
            if ui.button("Resume Narration").clicked() {
                actions.push(Action::TtsPlay);
                ui.close();
            }
            if ui.button("Stop Narration").clicked() {
                actions.push(Action::TtsStop);
                ui.close();
            }
        }
        TtsStatus::Idle => {
            let title = passage_title(&state.passage);
            if ui.button(format!("Narrate {title}")).clicked() {
                actions.push(Action::TtsPlay);
                ui.close();
            }
        }
    }
}

fn render_view_toggles(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let parallel_label = if state.settings.parallel {
        "Hide Parallel Witness"
    } else {
        "Show Parallel Witness"
    };
    if ui.button(parallel_label).clicked() {
        actions.push(Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(!state.settings.parallel),
                ..SettingsPatch::default()
            },
        });
        ui.close();
    }
    let inspector_label = if state.inspector_open {
        "Hide Inspector"
    } else {
        "Show Inspector"
    };
    if ui.button(inspector_label).clicked() {
        actions.push(Action::ToggleInspector);
        ui.close();
    }
}

/// Dynamic right-click menu for a Search result row.
pub fn attach_search_hit_menu(
    resp: &Response,
    index: usize,
    passage: &Passage,
    text: &str,
    actions: &mut Vec<Action>,
) {
    let title = passage_title(passage);
    resp.context_menu(|ui| {
        ui.set_min_width(195.0);
        if ui.button(format!("Open {title} in Reader")).clicked() {
            actions.push(Action::OpenSearchHit { index });
            ui.close();
        }
        if ui.button("Copy with reference").clicked() {
            ui.ctx().copy_text(format!("{title} — {text}"));
            ui.close();
        }
        if ui.button("Copy text only").clicked() {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
        if let Some(verse) = passage.verse {
            ui.separator();
            if ui.button("Highlight verse (Yellow)").clicked() {
                actions.push(Action::OpenSearchHit { index });
                actions.push(Action::HighlightVerse {
                    color: Some("yellow".to_string()),
                });
                ui.close();
            }
            if ui.button("Speak verse").clicked() {
                actions.push(Action::OpenSearchHit { index });
                actions.push(Action::TtsSpeakVerse { number: verse });
                ui.close();
            }
        }
    });
}

/// Dynamic right-click menu for a Library Bookmark or Highlight row.
pub fn attach_library_item_menu(
    resp: &Response,
    version: &str,
    book: &str,
    chapter: u16,
    verse: u16,
    note_preview: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let title = format!("{} {}:{}", book_display_name(book), chapter, verse);
    resp.context_menu(|ui| {
        ui.set_min_width(195.0);
        if ui.button(format!("Open {title} in Reader")).clicked() {
            actions.push(Action::OpenVerse {
                passage: Passage::new(version, book, chapter, Some(verse)),
                verse,
            });
            ui.close();
        }
        if ui.button(format!("Copy reference ({title})")).clicked() {
            let clip = match note_preview {
                Some(n) if !n.trim().is_empty() => format!("{title}: {n}"),
                _ => title.clone(),
            };
            ui.ctx().copy_text(clip);
            ui.close();
        }
        if ui.button("Speak verse").clicked() {
            actions.push(Action::OpenVerse {
                passage: Passage::new(version, book, chapter, Some(verse)),
                verse,
            });
            actions.push(Action::TtsSpeakVerse { number: verse });
            ui.close();
        }
    });
}

/// Dynamic right-click menu for a Note row in the Notes tab.
pub fn attach_note_item_menu(
    resp: &Response,
    note_id: i64,
    book: &str,
    chapter: u16,
    verse: u16,
    content: &str,
    actions: &mut Vec<Action>,
) {
    let title = format!("{} {}:{}", book_display_name(book), chapter, verse);
    resp.context_menu(|ui| {
        ui.set_min_width(195.0);
        if ui.button(format!("Open {title} in Reader")).clicked() {
            actions.push(Action::OpenNote { id: note_id });
            ui.close();
        }
        if ui.button("Copy note text").clicked() {
            ui.ctx().copy_text(content.to_string());
            ui.close();
        }
        if ui.button("Copy reference + note").clicked() {
            ui.ctx().copy_text(format!("{title}\n{content}"));
            ui.close();
        }
        ui.separator();
        if ui.button("Delete note").clicked() {
            actions.push(Action::DeleteNote { id: note_id });
            ui.close();
        }
    });
}

/// Dynamic right-click menu for a Chibi Narrator card in the Voice Hub.
pub fn attach_voice_card_menu(
    resp: &Response,
    voice_id: &str,
    voice_label: &str,
    selected: bool,
    actions: &mut Vec<Action>,
) {
    resp.context_menu(|ui| {
        ui.set_min_width(200.0);
        if !selected && ui.button(format!("Select {voice_label}")).clicked() {
            actions.push(Action::UpdateSettings {
                patch: SettingsPatch {
                    selected_voice: Some(voice_id.to_string()),
                    ..SettingsPatch::default()
                },
            });
            ui.close();
        }
        if ui.button(format!("Audition {voice_label}")).clicked() {
            actions.push(Action::UpdateSettings {
                patch: SettingsPatch {
                    selected_voice: Some(voice_id.to_string()),
                    ..SettingsPatch::default()
                },
            });
            actions.push(Action::TtsSpeakText {
                text: "In the beginning was the Word, and the Word was with God.".to_string(),
            });
            ui.close();
        }
        if ui
            .button(format!("Share {voice_label} over LAN (QR)"))
            .clicked()
        {
            super::voice_share::select_voice_and_prepare_send(voice_id);
            super::voice::open_share_subpage(ui.ctx());
            ui.close();
        }
        ui.separator();
        if ui.button("Copy narrator name").clicked() {
            ui.ctx().copy_text(voice_label.to_string());
            ui.close();
        }
    });
}
