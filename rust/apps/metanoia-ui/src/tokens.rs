//! Design tokens from `docs/DESIGN_SYSTEM.md` ("Tokyo Night Glass"). One table, two modes.
//!
//! Colours with alpha are stored with `from_rgba_unmultiplied`, alpha rounded from the doc's 0..1 value.
//! The unit test parses the doc's colour table and checks every value here against it.

use egui::Color32;

/// Night is the default dark theme, Day the light one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Night,
    Day,
}

impl Mode {
    /// Parses the `theme_mode` setting. Anything but `"day"` is Night.
    pub fn from_setting(value: &str) -> Mode {
        if value.eq_ignore_ascii_case("day") {
            Mode::Day
        } else {
            Mode::Night
        }
    }

    pub fn is_dark(self) -> bool {
        self == Mode::Night
    }
}

/// Every colour token of the design system for one mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg_deep: Color32,
    pub bg_base: Color32,
    pub glass_fill: Color32,
    pub glass_edge: Color32,
    pub glass_shadow: Color32,
    pub fg_primary: Color32,
    pub fg_scripture: Color32,
    pub fg_muted: Color32,
    pub accent: Color32,
    pub accent_teal: Color32,
    pub accent_blue: Color32,
    pub gold: Color32,
    pub danger: Color32,
    pub selection: Color32,
    /// Opaque top and bottom of the clear-glass card interior (the near-solid text surface).
    pub card_top: Color32,
    pub card_bottom: Color32,
}

impl Palette {
    pub fn for_mode(mode: Mode) -> Palette {
        match mode {
            Mode::Night => Palette::night(),
            Mode::Day => Palette::day(),
        }
    }

    /// Dark ("Night") palette: the default.
    pub fn night() -> Palette {
        Palette {
            bg_deep: Color32::from_rgb(0x0b, 0x0d, 0x1a),
            bg_base: Color32::from_rgb(0x11, 0x13, 0x1f),
            glass_fill: Color32::from_rgba_unmultiplied(26, 28, 44, 140),
            glass_edge: Color32::from_rgba_unmultiplied(125, 207, 255, 71),
            glass_shadow: Color32::from_rgba_unmultiplied(0, 0, 0, 115),
            fg_primary: Color32::from_rgb(0xc8, 0xd3, 0xf5),
            fg_scripture: Color32::from_rgb(0xe4, 0xe8, 0xff),
            fg_muted: Color32::from_rgb(0x7a, 0x83, 0xb0),
            accent: Color32::from_rgb(0x7d, 0xcf, 0xff),
            accent_teal: Color32::from_rgb(0x4f, 0xd6, 0xbe),
            accent_blue: Color32::from_rgb(0x82, 0xaa, 0xff),
            gold: Color32::from_rgb(0xe0, 0xaf, 0x68),
            danger: Color32::from_rgb(0xff, 0x75, 0x7f),
            selection: Color32::from_rgba_unmultiplied(130, 170, 255, 46),
            // rgba(40,46,72,0.62) and rgba(18,20,34,0.70) composited over bg.deep.
            card_top: Color32::from_rgb(29, 34, 55),
            card_bottom: Color32::from_rgb(16, 18, 32),
        }
    }

    /// Light ("Day") palette.
    pub fn day() -> Palette {
        Palette {
            bg_deep: Color32::from_rgb(0xe9, 0xec, 0xf5),
            bg_base: Color32::from_rgb(0xf4, 0xf6, 0xfb),
            glass_fill: Color32::from_rgba_unmultiplied(255, 255, 255, 140),
            glass_edge: Color32::from_rgba_unmultiplied(42, 96, 160, 56),
            glass_shadow: Color32::from_rgba_unmultiplied(30, 40, 80, 46),
            fg_primary: Color32::from_rgb(0x1f, 0x23, 0x35),
            fg_scripture: Color32::from_rgb(0x14, 0x18, 0x2a),
            fg_muted: Color32::from_rgb(0x5a, 0x62, 0x83),
            accent: Color32::from_rgb(0x1d, 0x7f, 0xbf),
            accent_teal: Color32::from_rgb(0x11, 0x8c, 0x7e),
            accent_blue: Color32::from_rgb(0x3a, 0x64, 0xc8),
            gold: Color32::from_rgb(0xa8, 0x74, 0x1a),
            danger: Color32::from_rgb(0xc5, 0x3b, 0x49),
            selection: Color32::from_rgba_unmultiplied(58, 100, 200, 36),
            // White glass at 0.72 and 0.60 over bg.deep.
            card_top: Color32::from_rgb(251, 252, 254),
            card_bottom: Color32::from_rgb(247, 248, 252),
        }
    }

    /// Returns this palette with the accent replaced (the user's accent setting).
    #[must_use]
    pub fn with_accent(mut self, accent: Color32) -> Palette {
        self.accent = accent;
        self
    }

    /// Looks up a colour by its doc name, e.g. `"glass.edge"`.
    pub fn token(&self, name: &str) -> Option<Color32> {
        Some(match name {
            "bg.deep" => self.bg_deep,
            "bg.base" => self.bg_base,
            "glass.fill" => self.glass_fill,
            "glass.edge" => self.glass_edge,
            "glass.shadow" => self.glass_shadow,
            "fg.primary" => self.fg_primary,
            "fg.scripture" => self.fg_scripture,
            "fg.muted" => self.fg_muted,
            "accent" => self.accent,
            "accent.teal" => self.accent_teal,
            "accent.blue" => self.accent_blue,
            "gold" => self.gold,
            "danger" => self.danger,
            "selection" => self.selection,
            _ => return None,
        })
    }
}

/// WCAG 2.x relative luminance of an opaque colour (alpha is ignored).
pub fn relative_luminance(c: Color32) -> f32 {
    fn linear(channel: u8) -> f32 {
        let v = f32::from(channel) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
}

/// WCAG 2.x contrast ratio between two opaque colours, from 1.0 to 21.0.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Highlight palette for user highlights: gold, teal, blue, rose, sage. Purple is never used.
pub const HIGHLIGHTS: [(&str, Color32); 5] = [
    ("gold", Color32::from_rgb(0xe0, 0xaf, 0x68)),
    ("teal", Color32::from_rgb(0x4f, 0xd6, 0xbe)),
    ("blue", Color32::from_rgb(0x82, 0xaa, 0xff)),
    ("rose", Color32::from_rgb(0xff, 0x9e, 0x9e)),
    ("sage", Color32::from_rgb(0xa9, 0xdc, 0x76)),
];

/// Colour for a stored highlight name (`"gold"`, `"teal"`, ...). Unknown names give `None`.
pub fn highlight_color(name: &str) -> Option<Color32> {
    HIGHLIGHTS.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

/// Spacing scale: 4 / 8 / 12 / 16 / 24 / 32 points.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Corner radii: panels 14, controls 10, pills 999.
pub mod radius {
    pub const PANEL: f32 = 14.0;
    pub const CONTROL: f32 = 10.0;
    pub const PILL: f32 = 999.0;
}

/// Type sizes for UI text: 12 / 13 / 15 / 18 / 24 / 32.
pub mod size {
    pub const XS: f32 = 12.0;
    pub const SM: f32 = 13.0;
    pub const MD: f32 = 15.0;
    pub const LG: f32 = 18.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Scripture (Literata) defaults.
pub mod scripture {
    /// Default verse size in points.
    pub const SIZE: f32 = 19.0;
    /// Line height as a multiple of the font size.
    pub const LINE_HEIGHT: f32 = 1.55;
    /// Measure: the reading column is at most 72 average characters wide.
    pub const MEASURE_CH: f32 = 72.0;
}

/// UI motion: 160 ms ease-out. Zero when reduce motion is on.
pub const MOTION_SECS: f32 = 0.16;

/// Keyboard focus ring width in points.
pub const FOCUS_RING_WIDTH: f32 = 2.0;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    const DOC: &str = include_str!("../../../../docs/DESIGN_SYSTEM.md");

    /// Parses `#rrggbb` or `rgba(r,g,b,a)` (a in 0..1) the way the doc writes them.
    fn parse_doc_color(text: &str) -> Color32 {
        let t = text.trim().trim_matches('`');
        if let Some(hex) = t.strip_prefix('#') {
            let n = u32::from_str_radix(hex, 16).unwrap();
            return Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8);
        }
        let inner = t.strip_prefix("rgba(").unwrap().strip_suffix(')').unwrap();
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        let channel = |i: usize| parts[i].parse::<u8>().unwrap();
        let alpha = (parts[3].parse::<f32>().unwrap() * 255.0).round() as u8;
        Color32::from_rgba_unmultiplied(channel(0), channel(1), channel(2), alpha)
    }

    /// Rows of the colour table: `| \`token\` | dark | light | use |`.
    fn doc_color_rows() -> Vec<(String, String, String)> {
        DOC.lines()
            .filter(|l| l.starts_with("| `") && l.matches('|').count() >= 4)
            .filter_map(|l| {
                let cells: Vec<&str> = l.split('|').map(str::trim).collect();
                let name = cells.get(1)?.trim_matches('`').to_string();
                let dark = cells.get(2)?.to_string();
                let light = cells.get(3)?.to_string();
                (dark.contains('#') || dark.contains("rgba")).then_some((name, dark, light))
            })
            .collect()
    }

    #[test]
    fn every_doc_colour_token_matches() {
        let rows = doc_color_rows();
        assert_eq!(rows.len(), 14, "colour table rows: {rows:?}");
        for (name, dark, light) in rows {
            assert_eq!(
                Palette::night().token(&name),
                Some(parse_doc_color(&dark)),
                "night {name}"
            );
            assert_eq!(
                Palette::day().token(&name),
                Some(parse_doc_color(&light)),
                "day {name}"
            );
        }
    }

    #[test]
    fn highlight_palette_matches_doc() {
        assert_eq!(
            highlight_color("rose"),
            Some(Color32::from_rgb(0xff, 0x9e, 0x9e))
        );
        assert_eq!(
            highlight_color("sage"),
            Some(Color32::from_rgb(0xa9, 0xdc, 0x76))
        );
        assert_eq!(highlight_color("purple"), None);
    }

    #[test]
    fn scale_radius_and_motion_values() {
        assert_eq!(
            [
                space::XS,
                space::SM,
                space::MD,
                space::LG,
                space::XL,
                space::XXL
            ],
            [4.0, 8.0, 12.0, 16.0, 24.0, 32.0]
        );
        assert_eq!(
            (radius::PANEL, radius::CONTROL, radius::PILL),
            (14.0, 10.0, 999.0)
        );
        assert_eq!(MOTION_SECS, 0.16);
        assert_eq!(scripture::SIZE, 19.0);
        assert_eq!(scripture::LINE_HEIGHT, 1.55);
        assert_eq!(FOCUS_RING_WIDTH, 2.0);
    }

    #[test]
    fn text_on_card_surface_meets_contrast_targets() {
        for (mode, p) in [("night", Palette::night()), ("day", Palette::day())] {
            // Scripture must reach WCAG AA (4.5:1) on both ends of the card gradient.
            for surface in [p.card_top, p.card_bottom] {
                let scripture = contrast_ratio(p.fg_scripture, surface);
                assert!(scripture >= 4.5, "{mode} scripture {scripture:.2}:1");
                let primary = contrast_ratio(p.fg_primary, surface);
                assert!(primary >= 4.5, "{mode} primary {primary:.2}:1");
                // Muted text (verse numbers, labels) needs 3:1 at minimum.
                let muted = contrast_ratio(p.fg_muted, surface);
                assert!(muted >= 3.0, "{mode} muted {muted:.2}:1");
            }
        }
    }

    #[test]
    fn contrast_ratio_matches_wcag_reference_values() {
        let black = Color32::BLACK;
        let white = Color32::WHITE;
        assert!((contrast_ratio(black, white) - 21.0).abs() < 0.01);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mode_from_setting() {
        assert_eq!(Mode::from_setting("day"), Mode::Day);
        assert_eq!(Mode::from_setting("night"), Mode::Night);
        assert_eq!(Mode::from_setting("system"), Mode::Night);
    }
}
