use serde::{Deserialize, Serialize};

use crate::model::{Passage, State, Tab};

/// The part of the UI a user expects back after a restart. Saved to `session.json`
/// by the runtime and applied on startup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub passage: Passage,
    pub active_tab: Tab,
    pub inspector_open: bool,
}

impl Session {
    pub fn capture(state: &State) -> Self {
        Self {
            passage: state.passage.clone(),
            active_tab: state.active_tab,
            inspector_open: state.inspector_open,
        }
    }

    /// Copies the saved fields into `state`. Chapter data is not touched; the
    /// caller navigates to `passage` to load it.
    pub fn restore_into(&self, state: &mut State) {
        state.passage = self.passage.clone();
        state.active_tab = self.active_tab;
        state.inspector_open = self.inspector_open;
    }
}
