//! Left glass rail: the eight tabs. Each dispatches `SwitchTab`.
//!
//! At standard window sizes, tabs stack vertically with icon and label. When the
//! window is too short or narrow (down to 480x320), the rail switches to a
//! compact 2x4 icon grid so all eight tabs stay inside the window without
//! overflow or overlap.

use egui::{
    Align, CornerRadius, CursorIcon, Frame, Layout, Panel, Rect, Response, RichText, Role, Sense,
    Ui, WidgetInfo,
};
use metanoia_state::{Action, State};
use metanoia_ui::tokens::{radius, size, space};
use metanoia_ui::{glass_panel_at, rail_tab, Depth, Icon};

use super::TABS;
use crate::glass::GlassPanels;
use crate::ui_registry::record;

/// Minimum window height at which the full 8-row labelled rail fits comfortably.
const FULL_HEIGHT_MIN: f32 = 520.0;
/// Minimum window width at which the 196 px labelled rail leaves room for content.
const FULL_WIDTH_MIN: f32 = 640.0;

pub fn show(ui: &mut Ui, state: &State, sink: &mut GlassPanels<'_>, actions: &mut Vec<Action>) {
    let content_rect = ui.ctx().content_rect();
    let compact = content_rect.height() < FULL_HEIGHT_MIN || content_rect.width() < FULL_WIDTH_MIN;
    let width = if compact { 124.0 } else { 196.0 };

    Panel::left("rail")
        .exact_size(width)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let rect = ui.max_rect().shrink(space::SM);
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z1, |ui| {
                if compact {
                    show_compact(ui, state, actions);
                } else {
                    show_full(ui, state, actions);
                }
            });
        });
}

fn show_full(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
        ui.add_space(space::SM);
        let p = metanoia_ui::current_palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::SM;
            ui.add(metanoia_ui::brand::emblem_image(28.0));
            ui.label(
                RichText::new("Metanoia")
                    .size(size::LG)
                    .strong()
                    .color(p.fg_primary),
            );
        });
        ui.add_space(space::LG);
        for (index, (tab, label, icon)) in TABS.into_iter().enumerate() {
            let response = rail_tab(ui, icon, label, state.active_tab == tab)
                .on_hover_text(shortcut(label, index));
            record(&response, Role::Tab, label, None);
            if response.clicked() {
                actions.push(Action::SwitchTab { tab });
            }
            ui.add_space(space::XS);
        }
    });
}

/// 2-column by 4-row icon grid for short or narrow windows (e.g. 480x320).
fn show_compact(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let gap = space::XS;
    let avail_w = ui.available_width();
    let avail_h = ui.available_height();
    let cell_w = ((avail_w - gap) / 2.0).clamp(24.0, 36.0);
    let cell_h = ((avail_h - gap * 3.0) / 4.0).clamp(24.0, 36.0);
    let cell = egui::vec2(cell_w, cell_h);

    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    for (row_index, row) in TABS.chunks(2).enumerate() {
        ui.horizontal(|ui| {
            for (column, &(tab, label, icon)) in row.iter().enumerate() {
                let response = compact_rail_tab(ui, icon, label, state.active_tab == tab, cell)
                    .on_hover_text(shortcut(label, row_index * 2 + column));
                record(&response, Role::Tab, label, None);
                if response.clicked() {
                    actions.push(Action::SwitchTab { tab });
                }
            }
        });
    }
}

fn compact_rail_tab(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    cell: egui::Vec2,
) -> Response {
    let p = metanoia_ui::current_palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(cell, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let corner = CornerRadius::same(radius::CONTROL as u8);
    if selected {
        painter.rect_filled(rect, corner, p.selection);
    } else if response.hovered() {
        painter.rect_filled(rect, corner, p.glass_fill);
    }
    let color = if selected { p.accent } else { p.fg_muted };
    let icon_side = (cell.x.min(cell.y) * 0.55).clamp(14.0, 18.0);
    let icon_rect = Rect::from_center_size(rect.center(), egui::vec2(icon_side, icon_side));
    icon.image(icon_side, color).paint_at(ui, icon_rect);
    let name = label.to_string();
    response.widget_info(move || WidgetInfo::selected(Role::Tab, true, selected, name.clone()));
    response
}

fn shortcut(label: &str, index: usize) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    };
    format!("{label}  {modifier}{}", index + 1)
}
