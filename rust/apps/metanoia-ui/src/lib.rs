//! Tokyo Night Glass design system for the Metanoia desktop app: tokens, fonts, egui theme and
//! reusable components. Behaviour lives in `metanoia-state`; this crate only draws.

pub mod brand;
pub mod components;
pub mod dialog;
pub mod fonts;
pub mod icons;
pub mod theme;
pub mod tokens;

pub use components::{
    confirm_dialog, focus_ring, glass_button, glass_panel, glass_panel_at, icon_button,
    icon_toggle, paint_glass, pill_button, rail_tab, section_header, segmented, set_label,
    set_value, stat_tile, toast, verse_column_width, verse_row, verse_row_styled, Confirmation,
    Depth, GlassSink, NoGlass, VerseRowResponse, VerseStyle,
};
pub use icons::Icon;
pub use theme::{current_palette, motion_secs, set_reduce_motion, Theme};
pub use tokens::{contrast_ratio, highlight_color, Mode, Palette};
