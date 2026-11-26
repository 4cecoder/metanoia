use crate::action::{Action, Effect};
use crate::model::State;
use crate::reducer::{reduce, Canon};

type Subscriber = Box<dyn FnMut(&State)>;

/// Owns the single `State`, the canon used for bounds, and change subscribers.
pub struct Store {
    state: State,
    canon: Box<dyn Canon>,
    subscribers: Vec<Subscriber>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("state", &self.state)
            .field("subscribers", &self.subscribers.len())
            .finish_non_exhaustive()
    }
}

impl Store {
    pub fn new(state: State, canon: Box<dyn Canon>) -> Self {
        Self {
            state,
            canon,
            subscribers: Vec::new(),
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Registers a callback run after every dispatch that changes the state.
    pub fn subscribe(&mut self, f: impl FnMut(&State) + 'static) {
        self.subscribers.push(Box::new(f));
    }

    pub fn dispatch(&mut self, action: Action) -> Vec<Effect> {
        let before = self.state.clone();
        let effects = reduce(&mut self.state, action, self.canon.as_ref());
        if self.state != before {
            for sub in &mut self.subscribers {
                sub(&self.state);
            }
        }
        effects
    }

    pub fn snapshot_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.state)
    }

    /// FFI entry point: parses an `Action`, dispatches it, and returns the effects as a JSON array.
    pub fn dispatch_json(&mut self, action_json: &str) -> Result<String, serde_json::Error> {
        let action: Action = serde_json::from_str(action_json)?;
        let effects = self.dispatch(action);
        serde_json::to_string(&effects)
    }
}
