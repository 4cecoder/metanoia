//! Reusable widgets. Each one takes a stable accessible label, so tests and agents can find it.
//!
//! Panels follow "Panels v2" in `docs/DESIGN_SYSTEM.md`: a clear glass core with a vertical tint,
//! a 1 px specular top edge, a hairline rim, an inner glow, layered shadows and depth levels z1-z4.
//! When the GPU glass is not drawing, [`paint_glass`] paints the same recipe with egui shapes.

use egui::{
    Align, Color32, CornerRadius, CursorIcon, Frame, InnerResponse, Label, Layout, Mesh, Painter,
    Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    WidgetInfo,
};

use crate::fonts;
use crate::icons::Icon;
use crate::theme::{current_palette, motion_secs};
use crate::tokens::{radius, scripture, size, space, Palette, FOCUS_RING_WIDTH};

/// Depth level of a glass panel. Rail z1, top bar z2, reading card z3, inspector and popovers z4.
/// Each level adds tint opacity and a longer shadow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Depth {
    Z1,
    #[default]
    Z2,
    Z3,
    Z4,
}

impl Depth {
    /// 0 for z1 up to 3 for z4.
    pub fn level(self) -> u8 {
        match self {
            Depth::Z1 => 0,
            Depth::Z2 => 1,
            Depth::Z3 => 2,
            Depth::Z4 => 3,
        }
    }

    /// Shadow length multiplier: 1.0 at z1, +35% per level.
    pub fn shadow_scale(self) -> f32 {
        1.0 + 0.35 * f32::from(self.level())
    }
}

/// Anything that can draw a liquid-glass panel behind the egui content of a rect.
/// `metanoia-glass`'s `Glass` is adapted to this in the desktop crate, so this crate does not depend on it.
pub trait GlassSink {
    /// Registers `rect` for this frame. Returns false when no glass is drawing, so the caller
    /// paints a frosted fallback instead.
    fn register_panel(&mut self, rect: Rect, radius: f32) -> bool;

    /// Like [`GlassSink::register_panel`] with the depth level (0 for z1 to 3 for z4).
    fn register_panel_depth(&mut self, rect: Rect, radius: f32, _level: u8) -> bool {
        self.register_panel(rect, radius)
    }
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

fn alpha(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0).round() as u8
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

/// Points along a rounded rectangle's outline, clockwise from the top-left corner.
fn rounded_outline(rect: Rect, r: f32, segments: usize) -> Vec<Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let corners = [
        (rect.left() + r, rect.top() + r, PI),
        (rect.right() - r, rect.top() + r, PI + FRAC_PI_2),
        (rect.right() - r, rect.bottom() - r, 0.0),
        (rect.left() + r, rect.bottom() - r, FRAC_PI_2),
    ];
    let mut pts = Vec::with_capacity(4 * (segments + 1));
    for (cx, cy, start) in corners {
        for i in 0..=segments {
            let a = start + FRAC_PI_2 * i as f32 / segments as f32;
            pts.push(Pos2::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    pts
}

/// Fills a rounded rect with a vertical gradient (top to bottom) as one convex mesh.
fn gradient_fill(painter: &Painter, rect: Rect, r: f32, top: Color32, bottom: Color32) {
    let color_at = |y: f32| {
        let t = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        top.lerp_to_gamma(bottom, t)
    };
    let outline = rounded_outline(rect, r, 6);
    let mut mesh = Mesh::default();
    let center = rect.center();
    mesh.colored_vertex(center, color_at(center.y));
    for p in &outline {
        mesh.colored_vertex(*p, color_at(p.y));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(Shape::mesh(mesh));
}

/// A rect filled with a top-to-bottom gradient (used for the rail's active bar).
fn vertical_gradient_rect(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
    painter.add(Shape::mesh(mesh));
}

/// Paints one glass panel with egui shapes: the fallback for when the GPU glass is not drawing.
/// Recipe (DESIGN_SYSTEM.md "Panels v2"): layered shadows, a vertical tint gradient, a 1 px
/// specular top edge fading to transparent at 60% width, a hairline rim and a 12 px inset glow.
pub fn paint_glass(painter: &Painter, rect: Rect, panel_radius: f32, depth: Depth, p: &Palette) {
    let r = panel_radius.clamp(0.0, rect.width().min(rect.height()) / 2.0);
    let lift = depth.shadow_scale();
    // Outer shadow 0 12 32, built from layers; then the tight contact shadow 0 1 2.
    for (spread, a) in [
        (0.0, 0.08),
        (6.0, 0.08),
        (14.0, 0.07),
        (24.0, 0.06),
        (36.0, 0.04),
    ] {
        let s = spread * lift;
        painter.rect_filled(
            rect.translate(egui::vec2(0.0, 12.0 * lift)).expand(s),
            corner(r + s),
            Color32::from_black_alpha(alpha(a)),
        );
    }
    painter.rect_filled(
        rect.translate(egui::vec2(0.0, 1.0)).expand(1.0),
        corner(r + 1.0),
        Color32::from_black_alpha(alpha(0.35)),
    );

    // Clear core: a vertical tint gradient. Each depth level lifts the tint by 4%.
    let lift_tint = 0.04 * f32::from(depth.level());
    let top = p.card_top.lerp_to_gamma(Color32::WHITE, lift_tint);
    let bottom = p.card_bottom.lerp_to_gamma(Color32::WHITE, lift_tint);
    gradient_fill(painter, rect, r, top, bottom);

    // Specular top edge: accent at 0%, transparent at 60% of the width.
    let y = rect.top() + 0.5;
    let x0 = rect.left() + r;
    let x1 = rect.left() + rect.width() * 0.6;
    if x1 > x0 {
        let lit =
            Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), alpha(0.55));
        let clear = Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 0);
        let mut mesh = Mesh::default();
        mesh.colored_vertex(Pos2::new(x0, y - 0.5), lit);
        mesh.colored_vertex(Pos2::new(x1, y - 0.5), clear);
        mesh.colored_vertex(Pos2::new(x1, y + 0.5), clear);
        mesh.colored_vertex(Pos2::new(x0, y + 0.5), lit);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
    }

    // Hairline rim and the inner glow, 12 px inset.
    painter.rect_stroke(
        rect,
        corner(r),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(200, 215, 255, 26)),
        StrokeKind::Inside,
    );
    let inset = 12.0;
    let glow =
        Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), alpha(0.08));
    if rect.width() > 2.0 * inset && rect.height() > 2.0 * inset {
        painter.rect_stroke(
            rect.shrink(inset),
            corner((r - inset).max(0.0)),
            Stroke::new(1.0, glow),
            StrokeKind::Inside,
        );
    }
}

/// Registers `rect` as a glass panel at depth z2 and runs `add` inside it, inset by [`space::LG`].
/// Without glass, the painted fallback is used instead.
pub fn glass_panel<R>(
    ui: &mut Ui,
    glass: &mut dyn GlassSink,
    rect: Rect,
    panel_radius: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    glass_panel_at(ui, glass, rect, panel_radius, Depth::default(), add)
}

/// [`glass_panel`] at an explicit depth level.
pub fn glass_panel_at<R>(
    ui: &mut Ui,
    glass: &mut dyn GlassSink,
    rect: Rect,
    panel_radius: f32,
    depth: Depth,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    if !glass.register_panel_depth(rect, panel_radius, depth.level()) {
        let p = current_palette(ui.ctx());
        // Layer painter, not the panel's own painter: the shadow may extend past its clip rect.
        let painter = ui.ctx().layer_painter(ui.layer_id());
        paint_glass(&painter, rect, panel_radius, depth, &p);
    }
    // Content sits 16 px in, clear of the 12 px inner glow.
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(space::LG)), add)
}

/// One left-rail tab: icon, label, and a selected marker. Accessible role Tab, name = `label`.
pub fn rail_tab(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let p = current_palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
    response.clone().on_hover_cursor(CursorIcon::PointingHand);
    let hovered = response.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, corner(radius::CONTROL), p.selection);
        // 2 px cyan-to-teal bar with a soft glow.
        let bar = Rect::from_min_size(
            rect.left_top() + egui::vec2(0.0, 8.0),
            egui::vec2(2.0, rect.height() - 16.0),
        );
        let glow = bar.expand2(egui::vec2(3.0, 2.0));
        let halo =
            Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), alpha(0.35));
        painter.rect_filled(glow, CornerRadius::same(3), halo);
        vertical_gradient_rect(painter, bar, p.accent, p.accent_teal);
    } else if hovered {
        painter.rect_filled(rect, corner(radius::CONTROL), p.glass_fill);
    }
    let color = if selected { p.accent } else { p.fg_muted };
    let icon_rect = Rect::from_center_size(
        rect.left_center() + egui::vec2(20.0, 0.0),
        egui::vec2(18.0, 18.0),
    );
    icon.image(18.0, color).paint_at(ui, icon_rect);
    ui.painter().text(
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

/// Shared look for controls: a glass tint with a hairline rim, a 4% lift on hover (160 ms, or
/// instant under reduce motion), a 0.98 squeeze while pressed, and an accent ring when selected.
#[allow(clippy::too_many_arguments)]
fn control(
    ui: &mut Ui,
    icon: Option<Icon>,
    text: &str,
    selected: bool,
    rounding: f32,
    min_size: egui::Vec2,
    icon_color: Color32,
) -> Response {
    let p = current_palette(ui.ctx());
    let font = egui::FontId::proportional(size::SM);
    let text_color = if selected { p.accent } else { p.fg_primary };
    let galley = (!text.is_empty()).then(|| {
        ui.painter()
            .layout_no_wrap(text.to_string(), font, text_color)
    });
    let icon_w = if icon.is_some() { 16.0 } else { 0.0 };
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x);
    let gap = if icon.is_some() && galley.is_some() {
        space::SM
    } else {
        0.0
    };
    let width = if text.is_empty() {
        min_size.x
    } else {
        (icon_w + gap + text_w + 2.0 * space::MD).max(min_size.x)
    };
    let height = min_size.y;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    response.clone().on_hover_cursor(CursorIcon::PointingHand);

    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let lift = ui.ctx().animate_bool_with_time(
        response.id.with("hover_lift"),
        hovered,
        motion_secs(ui.ctx()),
    );
    let draw = if pressed {
        rect.scale_from_center(0.98)
    } else {
        rect
    };

    let fill = if selected {
        p.selection
    } else {
        let a = (f32::from(p.glass_fill.a()) + 10.0 * lift).min(255.0) as u8;
        Color32::from_rgba_unmultiplied(p.glass_fill.r(), p.glass_fill.g(), p.glass_fill.b(), a)
    };
    let stroke = Stroke::new(1.0, if selected { p.accent } else { p.glass_edge });
    let painter = ui.painter();
    painter.rect(draw, corner(rounding), fill, stroke, StrokeKind::Inside);

    let icon_tint = if hovered { p.accent } else { icon_color };
    let content_w = icon_w + gap + text_w;
    let mut x = draw.center().x - content_w / 2.0;
    if let Some(icon) = icon {
        let icon_rect =
            Rect::from_center_size(Pos2::new(x + 8.0, draw.center().y), egui::vec2(16.0, 16.0));
        icon.image(16.0, if selected { p.accent } else { icon_tint })
            .paint_at(ui, icon_rect);
        x += icon_w + gap;
    }
    if let Some(galley) = galley {
        let pos = Pos2::new(x, draw.center().y - galley.size().y / 2.0);
        painter.galley(pos, galley, text_color);
    }
    focus_ring(ui, &response);
    response
}

/// A pill-shaped text button. `selected` draws it in the accent colour.
pub fn pill_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = current_palette(ui.ctx());
    let response = control(
        ui,
        None,
        label,
        selected,
        radius::PILL,
        egui::vec2(0.0, 26.0),
        p.fg_primary,
    );
    set_label(&response, Role::Button, label);
    response
}

/// A labelled glass button with an optional icon. Accessible name = `label`; it is also the tooltip
/// when `label` differs from the visible text.
pub fn glass_button(
    ui: &mut Ui,
    icon: Option<Icon>,
    text: &str,
    label: &str,
    selected: bool,
) -> Response {
    let p = current_palette(ui.ctx());
    let response = control(
        ui,
        icon,
        text,
        selected,
        radius::CONTROL,
        egui::vec2(0.0, 28.0),
        p.fg_primary,
    )
    .on_hover_text(label);
    set_label(&response, Role::Button, label);
    response
}

/// A square icon-only button that can be shown selected (a collapsed toggle). `label` is the
/// accessible name and tooltip.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let p = current_palette(ui.ctx());
    let response = control(
        ui,
        Some(icon),
        "",
        selected,
        radius::CONTROL,
        egui::vec2(28.0, 28.0),
        p.fg_primary,
    )
    .on_hover_text(label);
    set_label(&response, Role::Button, label);
    response
}

/// A square icon button. The icon is shown; `label` is the accessible name and tooltip.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let p = current_palette(ui.ctx());
    let response = control(
        ui,
        Some(icon),
        "",
        false,
        radius::CONTROL,
        egui::vec2(28.0, 28.0),
        p.fg_primary,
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

const VERSE_NUM_WIDTH: f32 = 28.0;
const ACTION_SIZE: f32 = 26.0;
const ACTION_GAP: f32 = 2.0;
const VERSE_ACTIONS_WIDTH: f32 = 5.0 * ACTION_SIZE + 4.0 * ACTION_GAP;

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

/// Width the reading column needs for verse rows at `font_size`: the 72ch measure plus the number
/// and action columns. The reader centres a column of this width (or less, in a narrow window).
pub fn verse_column_width(style: &VerseStyle) -> f32 {
    let number = if style.show_number {
        VERSE_NUM_WIDTH
    } else {
        0.0
    };
    scripture_measure(style.font_size) + number + VERSE_ACTIONS_WIDTH + space::MD
}

/// The 72ch measure in points, using Literata's average advance of half an em.
pub fn scripture_measure(font_size: f32) -> f32 {
    font_size * 0.5 * scripture::MEASURE_CH
}

/// [`verse_row`] with explicit display options.
/// True when a verse row at `avail` points can't fit readable text (240 pt) beside the action
/// gutter, so the actions float over the row instead.
pub fn verse_row_is_compact(avail: f32, number_width: f32) -> bool {
    avail < number_width + 240.0 + VERSE_ACTIONS_WIDTH + space::MD
}

/// The five hover actions in order, faded to `reveal`.
fn verse_actions(
    ui: &mut Ui,
    n: u16,
    reveal: f32,
) -> (Response, Response, Response, Response, Response) {
    ui.spacing_mut().item_spacing.x = ACTION_GAP;
    ui.set_opacity(reveal);
    let highlight = verse_action(
        ui,
        Icon::Highlighter,
        "Highlight",
        &format!("Highlight verse {n}"),
    );
    let note = verse_action(ui, Icon::StickyNote, "Note", &format!("Note verse {n}"));
    let bookmark = verse_action(
        ui,
        Icon::Bookmark,
        "Bookmark",
        &format!("Bookmark verse {n}"),
    );
    let copy = verse_action(ui, Icon::Copy, "Copy", &format!("Copy verse {n}"));
    let study = verse_action(
        ui,
        Icon::GraduationCap,
        "Study",
        &format!("Study verse {n}"),
    );
    (highlight, note, bookmark, copy, study)
}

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

    // Narrow rows can't spare a 150 pt action gutter next to readable text: the actions float over
    // the row's top-right corner instead (QA 2026-11-29: they overflowed the card at ~540 px).
    let compact = verse_row_is_compact(ui.available_width(), number_width);

    let background = ui.painter().add(Shape::Noop);
    // The scripture label is selectable, so it takes clicks (including right-clicks) before the
    // row does; the row response is unioned with it below.
    let mut text_response: Option<Response> = None;
    let scope = ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
        ui.horizontal_top(|ui| {
            if style.show_number {
                ui.allocate_ui_with_layout(
                    egui::vec2(number_width, 0.0),
                    Layout::top_down(Align::RIGHT),
                    |ui| {
                        // Muted superscript verse number.
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(n.to_string())
                                .size(size::XS - 1.0)
                                .raised()
                                .color(if selected { p.gold } else { p.fg_muted }),
                        );
                    },
                );
            }
            let gutter = if compact { 0.0 } else { VERSE_ACTIONS_WIDTH };
            let text_w = (ui.available_width() - gutter - number_width - space::MD)
                .min(scripture_measure(font_size))
                .max(if compact { 60.0 } else { 120.0 });
            ui.allocate_ui_with_layout(
                egui::vec2(text_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    text_response = Some(
                        ui.add(
                            Label::new(
                                RichText::new(text)
                                    .font(egui::FontId::new(font_size, fonts::scripture_family()))
                                    .color(p.fg_scripture),
                            )
                            .wrap(),
                        ),
                    );
                },
            );
            if compact {
                None
            } else {
                Some(
                    ui.allocate_ui_with_layout(
                        egui::vec2(VERSE_ACTIONS_WIDTH, 0.0),
                        Layout::left_to_right(Align::Min),
                        |ui| verse_actions(ui, n, reveal),
                    )
                    .inner,
                )
            }
        })
        .inner
    });
    let actions = match scope.inner {
        Some(actions) => actions,
        None => {
            // Floating action strip: a child Ui, so it takes no layout space.
            let r = scope.response.rect;
            let strip = Rect::from_min_size(
                egui::pos2(r.right() - VERSE_ACTIONS_WIDTH - 6.0, r.top() + 2.0),
                egui::vec2(VERSE_ACTIONS_WIDTH + 4.0, ACTION_SIZE + 4.0),
            );
            if reveal > 0.0 {
                ui.painter().rect_filled(
                    strip.expand(2.0),
                    corner(radius::PILL),
                    Color32::from_rgba_unmultiplied(
                        p.bg_base.r(),
                        p.bg_base.g(),
                        p.bg_base.b(),
                        235,
                    ),
                );
            }
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(strip.shrink(2.0))
                    .layout(Layout::left_to_right(Align::Min)),
            );
            verse_actions(&mut child, n, reveal)
        }
    };

    let row = match &text_response {
        Some(text) => scope.response.clone().union(text.clone()),
        None => scope.response.clone(),
    };
    let rect = row.rect;
    let hovered = ui.rect_contains_pointer(rect);
    if hovered != hovered_before {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|d| d.insert_temp(hover_key, hovered));

    // Selection is a gold left bar, not a fill. Highlights wash the row in their colour.
    let fill = if let Some(c) = highlight {
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 56)
    } else if hovered {
        Color32::from_rgba_unmultiplied(p.glass_fill.r(), p.glass_fill.g(), p.glass_fill.b(), 90)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().set(
        background,
        Shape::rect_filled(rect, corner(radius::CONTROL), fill),
    );
    if selected {
        let bar = Rect::from_min_size(
            rect.left_top() + egui::vec2(-space::SM, 3.0),
            egui::vec2(3.0, rect.height() - 6.0),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), p.gold);
    }
    if has_note {
        ui.painter()
            .circle_filled(rect.right_top() + egui::vec2(-6.0, 6.0), 3.0, p.accent_teal);
    }
    if bookmarked {
        ui.painter().rect_filled(
            Rect::from_min_size(
                rect.right_top() + egui::vec2(-12.0, 0.0),
                egui::vec2(6.0, 3.0),
            ),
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

    let (highlight, note, bookmark, copy, study) = actions;
    VerseRowResponse {
        row,
        highlight,
        note,
        bookmark,
        copy,
        study,
    }
}

/// A verse action: a small muted icon. `name` is the tooltip; `label` is the accessible name.
fn verse_action(ui: &mut Ui, icon: Icon, name: &str, label: &str) -> Response {
    let p = current_palette(ui.ctx());
    let response = control(
        ui,
        Some(icon),
        "",
        false,
        radius::CONTROL,
        egui::vec2(ACTION_SIZE, ACTION_SIZE),
        p.fg_muted,
    )
    .on_hover_text(name);
    set_label(&response, Role::Button, label);
    response
}

/// Small caps-style heading. Visible only: it exposes no accessible name, so tab names stay unique.
pub fn section_header(ui: &mut Ui, title: &str) -> Response {
    let p = current_palette(ui.ctx());
    ui.label(
        RichText::new(title.to_uppercase())
            .size(11.0)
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
            // Fill the slot a grid gives it (bounded), but never narrower than 150 pt.
            let fill = ui.available_width();
            ui.set_min_width(if fill.is_finite() && fill < 600.0 {
                fill.max(0.0)
            } else {
                150.0
            });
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

/// How a [`confirm_dialog`] was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    Confirmed,
    Cancelled,
}

/// A centred confirm dialog for destructive actions. While `open` is true it shows `title`, `body`,
/// a Cancel button and a `confirm_label` button in the danger colour. Escape also cancels.
/// Answering sets `open` to false and returns the choice; while open with no answer, it returns
/// `None`. Each button gets `set_label` and is also passed to `record`, so the caller can expose it
/// to control commands.
pub fn confirm_dialog(
    ctx: &egui::Context,
    id: egui::Id,
    title: &str,
    body: &str,
    confirm_label: &str,
    open: &mut bool,
    mut record: impl FnMut(&Response, Role, &str),
) -> Option<Confirmation> {
    if !*open {
        return None;
    }
    let p = current_palette(ctx);
    let mut answer = None;
    egui::Window::new(title)
        .id(id)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(320.0);
            ui.label(RichText::new(body).color(p.fg_primary));
            ui.add_space(space::MD);
            ui.horizontal_wrapped(|ui| {
                let cancel = ui.button("Cancel");
                set_label(&cancel, Role::Button, "Cancel");
                record(&cancel, Role::Button, "Cancel");
                if cancel.clicked() {
                    answer = Some(Confirmation::Cancelled);
                }
                let confirm = ui.add(egui::Button::new(
                    RichText::new(confirm_label).color(p.danger),
                ));
                set_label(&confirm, Role::Button, confirm_label);
                record(&confirm, Role::Button, confirm_label);
                if confirm.clicked() {
                    answer = Some(Confirmation::Confirmed);
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = Some(Confirmation::Cancelled);
    }
    if answer.is_some() {
        *open = false;
    }
    answer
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
        assert!(!sink.register_panel_depth(Rect::NOTHING, 14.0, 2));
    }

    #[test]
    fn depth_levels_map_to_shadow_and_tint() {
        assert_eq!(Depth::Z1.level(), 0);
        assert_eq!(Depth::Z4.level(), 3);
        assert_eq!(Depth::default(), Depth::Z2);
        assert!(Depth::Z4.shadow_scale() > Depth::Z1.shadow_scale());
    }

    #[test]
    fn rounded_outline_stays_inside_the_rect() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), egui::vec2(100.0, 50.0));
        for p in rounded_outline(rect, 12.0, 6) {
            assert!(rect.expand(0.001).contains(p), "{p:?} outside {rect:?}");
        }
    }
}
