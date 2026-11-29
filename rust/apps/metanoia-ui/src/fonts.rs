//! Bundled OFL fonts (see `assets/fonts/*-OFL.txt`). Inter is the UI face; the `scripture`
//! family is Literata with Hebrew and Greek fallbacks.

use std::sync::Arc;

use egui::{Context, FontData, FontDefinitions, FontFamily};

pub const INTER: &str = "inter";
pub const LITERATA: &str = "literata";
pub const LITERATA_ITALIC: &str = "literata-italic";
pub const NOTO_SERIF: &str = "noto-serif";
pub const NOTO_SERIF_HEBREW: &str = "noto-serif-hebrew";

/// Family name for verse text: Literata, then Hebrew and Greek fallbacks.
pub fn scripture_family() -> FontFamily {
    FontFamily::Name("scripture".into())
}

/// Italic scripture (Literata Italic, then the serif fallbacks).
pub fn scripture_italic_family() -> FontFamily {
    FontFamily::Name("scripture-italic".into())
}

/// The complete font set. Pure, so tests can inspect it without a context.
pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        defs.font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
    };
    add(INTER, include_bytes!("../assets/fonts/Inter.ttf"));
    add(LITERATA, include_bytes!("../assets/fonts/Literata.ttf"));
    add(
        LITERATA_ITALIC,
        include_bytes!("../assets/fonts/Literata-Italic.ttf"),
    );
    add(NOTO_SERIF, include_bytes!("../assets/fonts/NotoSerif.ttf"));
    add(
        NOTO_SERIF_HEBREW,
        include_bytes!("../assets/fonts/NotoSerifHebrew.ttf"),
    );

    // Inter first, then the serif faces for Greek/Hebrew, then egui's built-in fallbacks.
    let mut proportional = vec![INTER.to_string(), NOTO_SERIF.to_string()];
    proportional.extend(
        defs.families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    defs.families.insert(FontFamily::Proportional, proportional);

    let mut scripture = vec![
        LITERATA.to_string(),
        NOTO_SERIF.to_string(),
        NOTO_SERIF_HEBREW.to_string(),
    ];
    scripture.extend(
        defs.families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    defs.families.insert(scripture_family(), scripture);

    let mut italic = vec![
        LITERATA_ITALIC.to_string(),
        LITERATA.to_string(),
        NOTO_SERIF.to_string(),
        NOTO_SERIF_HEBREW.to_string(),
    ];
    italic.extend(
        defs.families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    defs.families.insert(scripture_italic_family(), italic);
    defs
}

/// True once [`install`] has run on `ctx`.
pub fn is_installed(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("metanoia.fonts"))) == Some(true)
}

/// Installs the bundled fonts on `ctx`. Idempotent per context.
pub fn install(ctx: &Context) {
    if is_installed(ctx) {
        return;
    }
    ctx.set_fonts(definitions());
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("metanoia.fonts"), true));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_registered_in_order() {
        let defs = definitions();
        assert_eq!(defs.families[&FontFamily::Proportional][0], INTER);
        assert_eq!(defs.families[&scripture_family()][0], LITERATA);
        assert!(defs.families[&scripture_family()].contains(&NOTO_SERIF_HEBREW.to_string()));
        assert_eq!(
            defs.families[&scripture_italic_family()][0],
            LITERATA_ITALIC
        );
    }

    #[test]
    fn bundled_font_files_are_real_fonts() {
        let defs = definitions();
        for name in [
            INTER,
            LITERATA,
            LITERATA_ITALIC,
            NOTO_SERIF,
            NOTO_SERIF_HEBREW,
        ] {
            let data = &defs.font_data[name];
            let bytes: &[u8] = data.font.as_ref().as_ref();
            assert!(bytes.len() > 10_000, "{name} is too small");
            let magic = &bytes[..4];
            assert!(
                magic == [0, 1, 0, 0] || magic == *b"true",
                "{name} is not a TrueType font"
            );
        }
    }
}
