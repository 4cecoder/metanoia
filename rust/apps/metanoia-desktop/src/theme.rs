//! Tokyo Night tokens (from `assets/themes/tokyo-night.css`) and the egui visuals built from them.

use egui::{Color32, Context, FontId, Stroke, TextStyle, Visuals};

pub const BG: Color32 = Color32::from_rgb(0x1a, 0x1b, 0x26);
pub const BG_DARK: Color32 = Color32::from_rgb(0x16, 0x16, 0x1e);
pub const PANEL: Color32 = Color32::from_rgb(0x24, 0x28, 0x3b);
pub const SURFACE: Color32 = Color32::from_rgb(0x2f, 0x33, 0x4d);
pub const BORDER: Color32 = Color32::from_rgb(0x41, 0x48, 0x68);
pub const FG: Color32 = Color32::from_rgb(0xc0, 0xca, 0xf5);
pub const FG_DIM: Color32 = Color32::from_rgb(0x56, 0x5f, 0x89);
pub const ACCENT: Color32 = Color32::from_rgb(0x7a, 0xa2, 0xf7);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0x3d, 0x59, 0xa1);
pub const CYAN: Color32 = Color32::from_rgb(0x7d, 0xcf, 0xff);
pub const GOLD: Color32 = Color32::from_rgb(0xe0, 0xaf, 0x68);
pub const RED: Color32 = Color32::from_rgb(0xf7, 0x76, 0x8e);

/// Applies the Tokyo Night visuals and the text sizes for the given settings.
pub fn apply(ctx: &Context, body_size: f32) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = BG_DARK;
    visuals.faint_bg_color = PANEL;
    visuals.override_text_color = Some(FG);
    visuals.hyperlink_color = CYAN;
    visuals.error_fg_color = RED;
    visuals.selection.bg_fill = ACCENT_DEEP;
    visuals.selection.stroke = Stroke::new(1.0, FG);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.weak_bg_fill = SURFACE;
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.hovered.weak_bg_fill = ACCENT_DEEP;
    visuals.widgets.hovered.bg_fill = ACCENT_DEEP;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_fill = ACCENT;
    ctx.set_visuals(visuals);

    ctx.global_style_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(body_size));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(15.0));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(26.0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_match_tokyo_night_hex() {
        assert_eq!(BG, Color32::from_rgb(0x1a, 0x1b, 0x26));
        assert_eq!(ACCENT, Color32::from_rgb(0x7a, 0xa2, 0xf7));
        assert_eq!(FG, Color32::from_rgb(0xc0, 0xca, 0xf5));
    }
}
