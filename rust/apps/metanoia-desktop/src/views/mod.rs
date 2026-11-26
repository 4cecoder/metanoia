//! Rendering only. Views read `State`, and push `Action`s into a buffer that `DesktopApp` dispatches.

use metanoia_state::{Action, State, Tab};

pub use metanoia_ui::set_label;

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
pub const TABS: [(Tab, &str, &str); 8] = [
    (Tab::Reader, "Reader", "\u{25C6}"),
    (Tab::Search, "Search", "\u{25CB}"),
    (Tab::Study, "Study", "\u{25C7}"),
    (Tab::Notes, "Notes", "\u{25A0}"),
    (Tab::Library, "Library", "\u{25A1}"),
    (Tab::Voice, "Voice", "\u{25B6}"),
    (Tab::Stats, "Stats", "\u{2197}"),
    (Tab::Settings, "Settings", "\u{2022}"),
];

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
