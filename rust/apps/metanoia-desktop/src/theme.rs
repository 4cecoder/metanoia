//! Maps the user's settings to the design-system palette and applies it to egui.

use egui::{Color32, Context};
use metanoia_state::Settings;
use metanoia_ui::tokens::{Mode, Palette};
use metanoia_ui::Theme;

/// Accent swatches offered in Settings: cyan (default), teal, blue.
pub const ACCENTS: [(&str, &str); 3] = [
    ("Cyan", "#7dcfff"),
    ("Teal", "#4fd6be"),
    ("Blue", "#82aaff"),
];

/// Parses `#RRGGBB`. Anything else falls back to the default accent.
pub fn parse_accent(hex: &str) -> Color32 {
    let fallback = Palette::night().accent;
    let Some(digits) = hex.strip_prefix('#') else {
        return fallback;
    };
    if digits.len() != 6 {
        return fallback;
    }
    match u32::from_str_radix(digits, 16) {
        Ok(n) => Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8),
        Err(_) => fallback,
    }
}

pub fn mode(settings: &Settings) -> Mode {
    Mode::from_setting(&settings.theme_mode)
}

/// The palette for the current settings: Night or Day, with the chosen accent.
pub fn palette(settings: &Settings) -> Palette {
    Palette::for_mode(mode(settings)).with_accent(parse_accent(&settings.accent_color))
}

/// Applies the palette, zoom and fonts. Cheap when nothing changed.
pub fn apply(ctx: &Context, settings: &Settings) {
    let palette = palette(settings);
    let mode = mode(settings);
    let scale = metanoia_ui::theme::clamp_ui_scale(settings.ui_scale);
    metanoia_ui::set_reduce_motion(ctx, settings.reduce_motion);
    let applied = metanoia_ui::theme::applied_palette(ctx);
    let zoom_matches = (ctx.zoom_factor() - scale).abs() < 1e-4;
    if applied == Some(palette) && zoom_matches {
        return;
    }
    Theme::apply_palette(ctx, mode, &palette, scale);
}

/// Index of the accent swatch matching the settings, if any.
pub fn accent_index(settings: &Settings) -> Option<usize> {
    ACCENTS
        .iter()
        .position(|(_, hex)| parse_accent(hex) == parse_accent(&settings.accent_color))
}

#[cfg(test)]
mod first_frame_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    /// Regression (QA 2026-11-29): with default settings the "nothing changed" shortcut fired on
    /// the very first frame, so fonts and the SVG icon loader were never installed and Greek text
    /// and every icon rendered as tofu boxes.
    #[test]
    fn default_settings_install_fonts_and_icons_on_first_apply() {
        let ctx = Context::default();
        apply(&ctx, &Settings::default());
        assert!(
            metanoia_ui::fonts::is_installed(&ctx),
            "fonts not installed"
        );
        assert!(
            metanoia_ui::theme::applied_palette(&ctx).is_some(),
            "theme never applied"
        );
    }
}
