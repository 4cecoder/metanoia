//! Rendering only. Views read `State`, and push `Action`s into a buffer that `DesktopApp` dispatches.

use egui::{Response, Role, Ui};
use metanoia_state::{Action, State, Tab};
use metanoia_ui::{Icon, VerseRowResponse};

use crate::ui_registry::record;

pub mod inspector;
pub mod library;
pub mod notes;
pub mod rail;
pub mod reader;
pub mod search;
pub mod settings;
pub mod stats;
pub mod status;
pub mod study;
pub mod top_bar;
pub mod voice;

/// Left-rail tabs in rail order: tab, accessible label (also the visible name), icon.
pub const TABS: [(Tab, &str, Icon); 8] = [
    (Tab::Reader, "Reader", Icon::BookOpen),
    (Tab::Search, "Search", Icon::Search),
    (Tab::Study, "Study", Icon::GraduationCap),
    (Tab::Notes, "Notes", Icon::NotebookPen),
    (Tab::Library, "Library", Icon::Library),
    (Tab::Voice, "Voice", Icon::Mic),
    (Tab::Stats, "Stats", Icon::ChartColumn),
    (Tab::Settings, "Settings", Icon::Settings),
];

/// Labels a widget for accessibility and records it in the control registry.
pub fn set_label(response: &Response, role: Role, label: &str) {
    metanoia_ui::set_label(response, role, label);
    record(response, role, label, None);
}

/// [`metanoia_ui::segmented`] that also records each option, so control commands can click it.
pub fn segmented(
    ui: &mut Ui,
    group_label: &str,
    options: &[&str],
    selected: usize,
) -> Option<usize> {
    let mut clicked = None;
    let group = ui.horizontal(|ui| {
        for (i, option) in options.iter().enumerate() {
            let response = metanoia_ui::pill_button(ui, option, i == selected);
            record(&response, Role::Button, option, None);
            if response.clicked() {
                clicked = Some(i);
            }
        }
    });
    set_label(&group.response, Role::Group, group_label);
    clicked
}

/// [`metanoia_ui::stat_tile`] that also records the tile with its value.
pub fn stat_tile(ui: &mut Ui, label: &str, value: &str, sublabel: &str) -> Response {
    let response = metanoia_ui::stat_tile(ui, label, value, sublabel);
    record(&response, Role::Group, label, Some(value));
    response
}

/// Records one verse row and its hover actions. Labels match `metanoia_ui::verse_row_styled`.
pub fn record_verse(r: &VerseRowResponse, n: u16, text: &str) {
    record(&r.row, Role::ListItem, &format!("Verse {n}"), Some(text));
    record(
        &r.highlight,
        Role::Button,
        &format!("Highlight verse {n}"),
        None,
    );
    record(&r.note, Role::Button, &format!("Note verse {n}"), None);
    record(
        &r.bookmark,
        Role::Button,
        &format!("Bookmark verse {n}"),
        None,
    );
    record(&r.copy, Role::Button, &format!("Copy verse {n}"), None);
    record(&r.study, Role::Button, &format!("Study verse {n}"), None);
}

/// Makes `verse` the only selected verse. Actions that act on the selection (highlight, bookmark, copy)
/// use this so they apply to the verse the user hovered.
pub fn select_only(state: &State, verse: u16, actions: &mut Vec<Action>) {
    if state.selection.len() == 1 && state.selection.contains(&verse) {
        return;
    }
    actions.push(Action::ClearSelection);
    actions.push(Action::SelectVerse { number: verse });
}

/// Id of the note editor in the inspector, so the Note action can focus it.
pub fn note_editor_id() -> egui::Id {
    egui::Id::unique("metanoia.note_editor")
}

/// True while any tab's data is loading, for the status pill spinner.
pub fn busy(state: &State) -> bool {
    use metanoia_state::Job;
    matches!(state.chapter, Job::Loading)
        || matches!(state.search, Job::Loading)
        || matches!(state.study, Job::Loading)
        || matches!(state.notes_list, Job::Loading)
        || matches!(state.library, Job::Loading)
        || matches!(state.stats, Job::Loading)
}
