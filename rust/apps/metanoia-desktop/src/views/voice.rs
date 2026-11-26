//! Voice tab: narration status. On-device narration is not wired to the UI yet.

use egui::{Role, Ui};
use metanoia_state::{Action, State};
use metanoia_ui::tokens::space;
use metanoia_ui::{pill_button, section_header};

use crate::ui_registry::record;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Voice");
    ui.add_space(space::SM);
    ui.label(format!("Selected voice: {}", state.settings.selected_voice));
    ui.label("Coming: on-device narration.");
    ui.add_space(space::MD);
    let play = pill_button(ui, "Play narration", false);
    record(&play, Role::Button, "Play narration", None);
    if play.clicked() {
        actions.push(Action::TtsPlay);
    }
}
