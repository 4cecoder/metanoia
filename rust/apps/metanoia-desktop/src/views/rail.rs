//! Left glass rail: the eight tabs. Each dispatches `SwitchTab`.

use egui::{Align, Frame, Layout, Panel, RichText, Ui};
use metanoia_state::{Action, State};
use metanoia_ui::tokens::{radius, size, space};
use metanoia_ui::{glass_panel_at, rail_tab, Depth};

use egui::Role;

use super::TABS;
use crate::glass::GlassPanels;
use crate::ui_registry::record;

pub fn show(ui: &mut Ui, state: &State, sink: &mut GlassPanels<'_>, actions: &mut Vec<Action>) {
    Panel::left("rail")
        .exact_size(196.0)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect().shrink(space::SM);
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z1, |ui| {
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                    ui.add_space(space::SM);
                    let p = metanoia_ui::current_palette(ui.ctx());
                    ui.label(
                        RichText::new("Metanoia")
                            .size(size::LG)
                            .strong()
                            .color(p.accent),
                    );
                    ui.add_space(space::LG);
                    for (tab, label, icon) in TABS {
                        let response = rail_tab(ui, icon, label, state.active_tab == tab);
                        record(&response, Role::Tab, label, None);
                        if response.clicked() {
                            actions.push(Action::SwitchTab { tab });
                        }
                        ui.add_space(space::XS);
                    }
                });
            });
        });
}
