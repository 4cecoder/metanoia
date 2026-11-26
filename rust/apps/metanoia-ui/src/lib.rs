//! Tokyo Night Glass design system for the Metanoia desktop app: tokens, fonts, egui theme and
//! reusable components. Behaviour lives in `metanoia-state`; this crate only draws.

pub mod components;
pub mod fonts;
pub mod theme;
pub mod tokens;

pub use components::{
    focus_ring, glass_panel, icon_button, pill_button, rail_tab, section_header, segmented,
    set_label, set_value, stat_tile, toast, verse_row, verse_row_styled, GlassSink, NoGlass,
    VerseRowResponse, VerseStyle,
};
pub use theme::{current_palette, Theme};
pub use tokens::{highlight_color, Mode, Palette};
