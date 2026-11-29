//! Applies the design tokens to egui: visuals, rounded widgets, selection and focus colours,
//! text styles (Heading, Body, Small, Monospace, Scripture) and the UI zoom from settings.

use egui::{Color32, Context, CornerRadius, FontId, Id, Stroke, TextStyle, Visuals};

use crate::fonts;
use crate::tokens::{radius, scripture, size, space, Mode, Palette, FOCUS_RING_WIDTH};

/// Id under which the active palette is stored in the egui context data.
pub fn palette_id() -> Id {
    Id::unique("metanoia.palette")
}

/// The palette last applied by [`Theme::apply`] (Night when nothing was applied yet).
pub fn current_palette(ctx: &Context) -> Palette {
    applied_palette(ctx).unwrap_or(Palette::night())
}

/// The palette last applied with [`Theme::apply_palette`], or `None` before the first apply.
/// Use this (not [`current_palette`]) to decide whether the theme still needs installing.
pub fn applied_palette(ctx: &Context) -> Option<Palette> {
    ctx.data(|d| d.get_temp::<Palette>(palette_id()))
}

/// Id of the reduce-motion flag, so widgets can skip their 160 ms transitions.
fn reduce_motion_id() -> Id {
    Id::unique("metanoia.reduce_motion")
}

/// Records the reduce-motion setting. Widgets read it through [`motion_secs`].
pub fn set_reduce_motion(ctx: &Context, reduce: bool) {
    ctx.data_mut(|d| d.insert_temp(reduce_motion_id(), reduce));
}

/// The transition time for UI micro-interactions: 160 ms, or zero under reduce motion.
pub fn motion_secs(ctx: &Context) -> f32 {
    let reduce = ctx
        .data(|d| d.get_temp::<bool>(reduce_motion_id()))
        .unwrap_or(false);
    if reduce {
        0.0
    } else {
        crate::tokens::MOTION_SECS
    }
}

/// Entry point for applying the design system to a context.
#[derive(Debug, Clone, Copy)]
pub struct Theme;

impl Theme {
    /// Installs the bundled fonts (once per context), then applies `mode` and `ui_scale`.
    pub fn apply(ctx: &Context, mode: Mode, ui_scale: f32) {
        Self::apply_palette(ctx, mode, &Palette::for_mode(mode), ui_scale);
    }

    /// Like [`Theme::apply`] for an explicit palette (for example with a custom accent).
    pub fn apply_palette(ctx: &Context, mode: Mode, palette: &Palette, ui_scale: f32) {
        fonts::install(ctx);
        egui_extras::install_image_loaders(ctx);
        ctx.data_mut(|d| d.insert_temp(palette_id(), *palette));
        ctx.set_visuals(visuals(palette, mode.is_dark()));
        ctx.set_zoom_factor(clamp_ui_scale(ui_scale));
        ctx.global_style_mut(|style| {
            style.text_styles = text_styles();
            style.spacing.item_spacing = egui::vec2(space::SM, space::SM);
            style.spacing.button_padding = egui::vec2(space::MD, 6.0);
        });
    }
}

/// Visuals from a palette. Panel fills are transparent so the glass background shows through.
pub fn visuals(palette: &Palette, dark: bool) -> Visuals {
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.dark_mode = dark;
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = palette.bg_base;
    v.extreme_bg_color = palette.bg_deep;
    v.faint_bg_color = palette.glass_fill;
    v.override_text_color = Some(palette.fg_primary);
    v.hyperlink_color = palette.accent_blue;
    v.error_fg_color = palette.danger;
    v.warn_fg_color = palette.gold;
    v.window_corner_radius = CornerRadius::same(radius::PANEL as u8);
    v.menu_corner_radius = CornerRadius::same(radius::CONTROL as u8);
    v.selection.bg_fill = palette.selection;
    // The selection stroke doubles as the keyboard focus ring for text fields.
    v.selection.stroke = Stroke::new(FOCUS_RING_WIDTH, palette.accent);

    let round = CornerRadius::same(radius::CONTROL as u8);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = round;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.glass_edge);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.fg_primary);
    v.widgets.inactive.weak_bg_fill = palette.glass_fill;
    v.widgets.inactive.bg_fill = palette.glass_fill;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.glass_edge);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.fg_primary);
    v.widgets.hovered.weak_bg_fill = palette.selection;
    v.widgets.hovered.bg_fill = palette.selection;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.fg_primary);
    v.widgets.active.weak_bg_fill = palette.accent;
    v.widgets.active.bg_fill = palette.accent;
    v.widgets.active.bg_stroke = Stroke::new(FOCUS_RING_WIDTH, palette.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0, palette.bg_deep);
    v
}

/// UI scale from settings, clamped to the supported 0.8..=1.6 range.
pub fn clamp_ui_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.8, 1.6)
    } else {
        1.0
    }
}

/// The text styles: Inter for UI, Literata for scripture, tabular-looking monospace for numbers.
pub fn text_styles() -> std::collections::BTreeMap<TextStyle, FontId> {
    let mut styles = std::collections::BTreeMap::new();
    styles.insert(TextStyle::Heading, FontId::proportional(size::XL));
    styles.insert(TextStyle::Body, FontId::proportional(size::MD));
    styles.insert(TextStyle::Button, FontId::proportional(size::SM));
    styles.insert(TextStyle::Small, FontId::proportional(size::XS));
    styles.insert(TextStyle::Monospace, FontId::monospace(size::SM));
    styles.insert(
        TextStyle::Name("Scripture".into()),
        FontId::new(scripture::SIZE, fonts::scripture_family()),
    );
    styles
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn night_visuals_use_tokens() {
        let p = Palette::night();
        let v = visuals(&p, true);
        assert!(v.dark_mode);
        assert_eq!(v.panel_fill, Color32::TRANSPARENT);
        assert_eq!(v.selection.bg_fill, p.selection);
        assert_eq!(v.selection.stroke, Stroke::new(FOCUS_RING_WIDTH, p.accent));
        assert_eq!(v.widgets.inactive.corner_radius, CornerRadius::same(10));
        assert_eq!(v.override_text_color, Some(p.fg_primary));
    }

    #[test]
    fn day_visuals_are_light() {
        let v = visuals(&Palette::day(), false);
        assert!(!v.dark_mode);
        assert_eq!(v.error_fg_color, Palette::day().danger);
    }

    #[test]
    fn apply_sets_style_and_palette() {
        let ctx = Context::default();
        Theme::apply(&ctx, Mode::Day, 1.25);
        assert_eq!(current_palette(&ctx), Palette::day());
        assert!(!ctx.global_style().visuals.dark_mode);
        let style = ctx.global_style();
        assert_eq!(
            style.text_styles[&TextStyle::Name("Scripture".into())].size,
            19.0
        );
        assert_eq!(style.text_styles[&TextStyle::Body].size, 15.0);
        assert_eq!(style.text_styles[&TextStyle::Heading].size, 24.0);
    }

    #[test]
    fn ui_scale_is_clamped() {
        assert_eq!(clamp_ui_scale(2.0), 1.6);
        assert_eq!(clamp_ui_scale(0.1), 0.8);
        assert_eq!(clamp_ui_scale(f32::NAN), 1.0);
        assert_eq!(clamp_ui_scale(1.25), 1.25);
    }

    #[test]
    fn apply_installs_fonts_once() {
        let ctx = Context::default();
        Theme::apply(&ctx, Mode::Night, 1.0);
        assert!(ctx.data(|d| d.get_temp::<bool>(Id::unique("metanoia.fonts"))) == Some(true));
        Theme::apply(&ctx, Mode::Night, 1.0);
        assert_eq!(current_palette(&ctx), Palette::night());
    }
}
