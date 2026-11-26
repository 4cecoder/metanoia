//! Reusable widgets. Each one takes a stable accessible label, so tests and agents can find it.

use egui::{
    Align, Button, Color32, CornerRadius, CursorIcon, Frame, InnerResponse, Label, Layout, Rect,
    Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::fonts;
use crate::theme::current_palette;
use crate::tokens::{radius, scripture, size, space, Palette, FOCUS_RING_WIDTH};

/// Anything that can draw a liquid-glass panel behind the egui content of a rect.
/// `metanoia-glass`'s `Glass` is adapted to this in the desktop crate, so this crate does not depend on it.
pub trait GlassSink {
    /// Registers `rect` for this frame. Returns false when no glass is drawing, so the caller
    /// paints a frosted fallback instead.
    fn register_panel(&mut self, rect: Rect, radius: f32) -> bool;
}

/// A sink that never draws glass. Useful when the wgpu renderer is unavailable.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoGlass;

impl GlassSink for NoGlass {
    fn register_panel(&mut self, _rect: Rect, _radius: f32) -> bool {
        false
    }
}

fn corner(r: f32) -> CornerRadius {
    CornerRadius::same(r.clamp(0.0, 255.0) as u8)
}

/// Gives a widget a stable accessible label (AccessKit name).
pub fn set_label(response: &Response, role: Role, label: &str) {
    let label = label.to_string();
    response.widget_info(move || WidgetInfo::labeled(role, true, label.clone()));
}

/// Like [`set_label`] but also exposes a current text value (for verse text and stats).
pub fn set_value(response: &Response, role: Role, label: &str, value: &str) {
    let label = label.to_string();
    let value = value.to_string();
    response.widget_info(move || {
        let mut info = WidgetInfo::labeled(role, true, label.clone());
        info.current_text_value = Some(value.clone());
        info
    });
}

/// Draws a 2 px accent ring around a widget that has keyboard focus.
pub fn focus_ring(ui: &Ui, response: &Response) {
    if response.has_focus() {
        let p = current_palette(ui.ctx());
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            corner(radius::CONTROL),
            Stroke::new(FOCUS_RING_WIDTH, p.accent),
            StrokeKind::Outside,
        );
    }
}

/// Registers `rect` as a glass panel and runs `add` inside it, inset by [`space::MD`].
/// Without glass, a frosted fill is painted instead.
pub fn glass_panel<R>(
    ui: &mut Ui,
    glass: &mut dyn GlassSink,
    rect: Rect,
    panel_radius: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    if !glass.register_panel(rect, panel_radius) {
        let p = current_palette(ui.ctx());
        ui.painter().rect(
            rect,
            corner(panel_radius),
            p.glass_fill,
            Stroke::new(1.0, p.glass_edge),
            StrokeKind::Inside,
        );
    }
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(space::MD)), add)
}

/// One left-rail tab: icon, label, and a selected marker. Accessible role Tab, name = `label`.
pub fn rail_tab(ui: &mut Ui, icon: &str, label: &str, selected: bool) -> Response {
    let p = current_palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
    response.clone().on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, corner(radius::CONTROL), p.selection);
        let bar = Rect::from_min_size(rect.left_top(), egui::vec2(3.0, rect.height()));
        painter.rect_filled(bar, CornerRadius::same(2), p.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, corner(radius::CONTROL), p.glass_fill);
    }
    let color = if selected { p.accent } else { p.fg_muted };
    let icon_pos = rect.left_center() + egui::vec2(16.0, 0.0);
    painter.text(
        icon_pos,
        egui::Align2::LEFT_CENTER,
        icon,
        egui::FontId::proportional(size::LG),
        color,
    );
    painter.text(
        rect.left_center() + egui::vec2(44.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(size::MD),
        if selected { p.fg_primary } else { color },
    );
    focus_ring(ui, &response);
    let name = label.to_string();
    response.widget_info(move || WidgetInfo::selected(Role::Tab, true, selected, name.clone()));
    response
}

/// A pill-shaped text button. `selected` draws it in the accent colour.
pub fn pill_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = current_palette(ui.ctx());
    let mut text = RichText::new(label).size(size::SM);
    if selected {
        text = text.color(p.bg_deep);
    }
    let response = ui.add(
        Button::new(text)
            .selected(selected)
            .corner_radius(corner(radius::PILL))
            .min_size(egui::vec2(0.0, 26.0)),
    );
    set_label(&response, Role::Button, label);
    response
}

/// A square icon button. The icon is shown; `label` is the accessible name and tooltip.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str) -> Response {
    let response = ui
        .add(
            Button::new(RichText::new(icon).size(size::MD))
                .corner_radius(corner(radius::CONTROL))
                .min_size(egui::vec2(28.0, 28.0)),
        )
        .on_hover_text(label);
    set_label(&response, Role::Button, label);
    response
}

/// Result of [`verse_row`]. `row` is clicked to select the verse; the others are the hover actions.
#[derive(Debug)]
pub struct VerseRowResponse {
    pub row: Response,
    pub highlight: Response,
    pub note: Response,
    pub bookmark: Response,
    pub copy: Response,
    pub study: Response,
}

const VERSE_NUM_WIDTH: f32 = 36.0;
const VERSE_ACTIONS_WIDTH: f32 = 330.0;

/// One verse of the reading column. Actions (Highlight, Note, Bookmark, Copy, Study) are always in the
/// accessibility tree and fade in on hover or selection, so pointer and keyboard users see the same controls.
/// Accessible names: `Verse N`, `Highlight verse N`, `Note verse N`, `Bookmark verse N`, `Copy verse N`,
/// `Study verse N`.
pub fn verse_row(
    ui: &mut Ui,
    n: u16,
    text: &str,
    selected: bool,
    highlight: Option<Color32>,
    has_note: bool,
    bookmarked: bool,
) -> VerseRowResponse {
    verse_row_styled(
        ui,
        &VerseStyle::default(),
        n,
        text,
        selected,
        highlight,
        has_note,
        bookmarked,
    )
}

/// Display options for verse rows, from the user's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerseStyle {
    /// Scripture size in points.
    pub font_size: f32,
    /// Shows the verse number column.
    pub show_number: bool,
}

impl Default for VerseStyle {
    fn default() -> Self {
        Self {
            font_size: scripture::SIZE,
            show_number: true,
        }
    }
}

/// [`verse_row`] with explicit display options.
#[allow(clippy::too_many_arguments)]
pub fn verse_row_styled(
    ui: &mut Ui,
    style: &VerseStyle,
    n: u16,
    text: &str,
    selected: bool,
    highlight: Option<Color32>,
    has_note: bool,
    bookmarked: bool,
) -> VerseRowResponse {
    let p = current_palette(ui.ctx());
    let font_size = style.font_size;
    let number_width = if style.show_number {
        VERSE_NUM_WIDTH
    } else {
        0.0
    };
    let hover_key = ui.make_persistent_id(("verse_hover", n));
    let hovered_before = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(hover_key))
        .unwrap_or(false);
    // No fade: an animation would keep the UI repainting for a few frames on every hover change.
    let reveal = if selected || hovered_before { 1.0 } else { 0.0 };

    let background = ui.painter().add(Shape::Noop);
    let scope = ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
        ui.horizontal_top(|ui| {
            if style.show_number {
                ui.allocate_ui_with_layout(
                    egui::vec2(number_width, 0.0),
                    Layout::top_down(Align::RIGHT),
                    |ui| {
                        ui.label(
                            RichText::new(n.to_string())
                                .size(size::SM)
                                .color(if selected { p.gold } else { p.fg_muted }),
                        );
                    },
                );
            }
            let text_w =
                (ui.available_width() - VERSE_ACTIONS_WIDTH - number_width - space::MD).max(120.0);
            ui.allocate_ui_with_layout(
                egui::vec2(text_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(text)
                                .font(egui::FontId::new(font_size, fonts::scripture_family()))
                                .color(p.fg_scripture),
                        )
                        .wrap(),
                    );
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(VERSE_ACTIONS_WIDTH, 0.0),
                Layout::left_to_right(Align::Min),
                |ui| {
                    ui.set_opacity(reveal);
                    let highlight = action_button(ui, "Highlight", &format!("Highlight verse {n}"));
                    let note = action_button(ui, "Note", &format!("Note verse {n}"));
                    let bookmark = action_button(ui, "Bookmark", &format!("Bookmark verse {n}"));
                    let copy = action_button(ui, "Copy", &format!("Copy verse {n}"));
                    let study = action_button(ui, "Study", &format!("Study verse {n}"));
                    (highlight, note, bookmark, copy, study)
                },
            )
            .inner
        })
        .inner
    });

    let row = scope.response.clone();
    let rect = row.rect;
    let hovered = ui.rect_contains_pointer(rect);
    if hovered != hovered_before {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|d| d.insert_temp(hover_key, hovered));

    let fill = if selected {
        p.selection
    } else if let Some(c) = highlight {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 56)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().set(
        background,
        Shape::rect_filled(rect, corner(radius::CONTROL), fill),
    );
    if has_note {
        ui.painter().circle_filled(
            rect.left_center() + egui::vec2(-8.0, 0.0),
            3.0,
            p.accent_teal,
        );
    }
    if bookmarked {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.left_top(), egui::vec2(3.0, 14.0)),
            CornerRadius::same(1),
            p.gold,
        );
    }

    let name = format!("Verse {n}");
    let value = text.to_string();
    row.widget_info(move || {
        let mut info = WidgetInfo::selected(Role::ListItem, true, selected, name.clone());
        info.current_text_value = Some(value.clone());
        info
    });

    let (highlight, note, bookmark, copy, study) = scope.inner;
    VerseRowResponse {
        row,
        highlight,
        note,
        bookmark,
        copy,
        study,
    }
}

/// A small text button for a verse action. `label` is the accessible name (it includes the verse number).
fn action_button(ui: &mut Ui, text: &str, label: &str) -> Response {
    let response = ui.add(
        Button::new(RichText::new(text).size(size::XS))
            .corner_radius(corner(radius::PILL))
            .min_size(egui::vec2(0.0, 22.0)),
    );
    set_label(&response, Role::Button, label);
    response
}

/// Small caps-style heading. Visible only: it exposes no accessible name, so tab names stay unique.
pub fn section_header(ui: &mut Ui, title: &str) -> Response {
    let p = current_palette(ui.ctx());
    ui.label(
        RichText::new(title.to_uppercase())
            .size(size::XS)
            .strong()
            .color(p.fg_muted),
    )
}

/// A statistic: big value, label, and a sublabel. Accessible name = `label`, value = `value`.
pub fn stat_tile(ui: &mut Ui, label: &str, value: &str, sublabel: &str) -> Response {
    let p = current_palette(ui.ctx());
    let response = Frame::NONE
        .fill(p.glass_fill)
        .stroke(Stroke::new(1.0, p.glass_edge))
        .corner_radius(corner(radius::PANEL))
        .inner_margin(space::LG)
        .show(ui, |ui| {
            ui.set_min_width(150.0);
            ui.label(RichText::new(value).size(size::XL).color(p.accent));
            ui.label(RichText::new(label).size(size::SM).color(p.fg_primary));
            if !sublabel.is_empty() {
                ui.label(RichText::new(sublabel).size(size::XS).color(p.fg_muted));
            }
        })
        .response;
    set_value(&response, Role::Group, label, value);
    response
}

/// A transient message pill. `danger` uses the danger colour for the border and text.
pub fn toast(ui: &mut Ui, message: &str, danger: bool) -> Response {
    let p: Palette = current_palette(ui.ctx());
    let color = if danger { p.danger } else { p.fg_primary };
    let response = Frame::NONE
        .fill(p.glass_fill)
        .stroke(Stroke::new(
            1.0,
            if danger { p.danger } else { p.glass_edge },
        ))
        .corner_radius(corner(radius::PILL))
        .inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(message).size(size::SM).color(color));
        })
        .response;
    set_label(&response, Role::Label, message);
    response
}

/// A segmented control. Each option is a pill named by its text. Returns the index clicked this frame.
/// The group is named `group_label`.
pub fn segmented(
    ui: &mut Ui,
    group_label: &str,
    options: &[&str],
    selected: usize,
) -> Option<usize> {
    let mut clicked = None;
    let group = ui.horizontal(|ui| {
        for (i, option) in options.iter().enumerate() {
            if pill_button(ui, option, i == selected).clicked() {
                clicked = Some(i);
            }
        }
    });
    set_label(&group.response, Role::Group, group_label);
    clicked
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn no_glass_reports_not_drawn() {
        let mut sink = NoGlass;
        assert!(!sink.register_panel(Rect::NOTHING, 14.0));
    }
}
