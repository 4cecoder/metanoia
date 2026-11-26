//! `DesktopApp`: owns the runtime and renders `State`. Every interaction is an `Action`.

use std::time::Duration;

use egui::Ui;
use metanoia_runtime::Runtime;
use metanoia_state::{Action, State};

use crate::catalog::Catalog;
use crate::theme;
use crate::views;

pub struct DesktopApp {
    runtime: Runtime,
    catalog: Catalog,
}

impl std::fmt::Debug for DesktopApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopApp")
            .field("runtime", &self.runtime)
            .field("catalog", &self.catalog)
            .finish()
    }
}

impl DesktopApp {
    /// Wires the runtime waker to `ctx` and opens the initial passage. The state default
    /// (Genesis 1, NKJV) is used when the catalog has that version; otherwise the first
    /// version and its first book are used.
    pub fn new(mut runtime: Runtime, catalog: Catalog, ctx: &egui::Context) -> Self {
        let waker = ctx.clone();
        runtime.set_waker(move || waker.request_repaint());
        let mut passage = runtime.state().passage.clone();
        if !catalog.versions().contains(&passage.version) {
            if let Some(first) = catalog.versions().first() {
                passage.version = first.clone();
                passage.book = catalog
                    .book_names(first)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                passage.chapter = 1;
            }
        }
        runtime.dispatch(Action::Navigate { passage });
        Self { runtime, catalog }
    }

    /// Applies completed background results. Runs once per frame before `show`.
    pub fn logic(&mut self) {
        self.runtime.poll();
    }

    /// Sends an action through the runtime. The only way the UI changes state.
    pub fn dispatch(&mut self, action: Action) {
        self.runtime.dispatch(action);
    }

    pub fn state(&self) -> &State {
        self.runtime.state()
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// Blocks up to `timeout` until no runtime work is in flight, then applies results.
    pub fn wait_idle(&mut self, timeout: Duration) -> bool {
        let idle = self.runtime.run_until_idle(timeout);
        self.runtime.poll();
        idle
    }

    /// Renders the whole window. Collects the user's actions, then dispatches them.
    pub fn show(&mut self, ui: &mut Ui) {
        theme::apply(
            ui.ctx(),
            self.runtime.state().settings.english_font_size as f32,
        );
        let mut actions: Vec<Action> = Vec::new();
        {
            let state = self.runtime.state();
            views::top_bar::show(ui, state, &self.catalog, &mut actions);
            views::status::show(ui, state, self.runtime.last_error());
            views::search::show(ui, state, &mut actions);
            views::reader::show(ui, state, &mut actions);
        }
        for action in actions {
            self.dispatch(action);
        }
    }
}

impl eframe::App for DesktopApp {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.logic();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
