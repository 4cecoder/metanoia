//! Settings tab: one screen of summaries. Every control dispatches `UpdateSettings`.

use egui::{Checkbox, ComboBox, Role, Slider, Ui};
use metanoia_db::corpus::{ENGLISH_BIBLE, GREEK_BIBLE};
use metanoia_state::{Action, GlassQuality, SettingsPatch, State};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::{segmented, set_label};

use crate::catalog::Catalog;
use crate::theme::{accent_index, ACCENTS};

pub fn content(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    section_header(ui, "Settings");
    ui.add_space(space::SM);
    let s = &state.settings;
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        section_header(ui, "Appearance");
        let theme_index = usize::from(crate::theme::mode(s) == metanoia_ui::Mode::Day);
        if let Some(i) = segmented(ui, "Theme", &["Night", "Day"], theme_index) {
            let mode = if i == 1 { "day" } else { "night" };
            patch(
                actions,
                SettingsPatch {
                    theme_mode: Some(mode.to_string()),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::SM);
        if let Some(i) = segmented(
            ui,
            "Accent",
            &[ACCENTS[0].0, ACCENTS[1].0, ACCENTS[2].0],
            accent_index(s).unwrap_or(0),
        ) {
            patch(
                actions,
                SettingsPatch {
                    accent_color: Some(ACCENTS[i].1.to_string()),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::MD);

        let mut scripture = s.english_font_size as f32;
        ui.label("Scripture size");
        let slider = ui.add(Slider::new(&mut scripture, 14.0..=32.0).step_by(1.0));
        set_label(&slider, Role::Slider, "Scripture size");
        if slider.changed() {
            patch(
                actions,
                SettingsPatch {
                    english_font_size: Some(scripture.round() as i32),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::SM);

        let mut scale = s.ui_scale;
        ui.label("UI scale");
        let slider = ui.add(Slider::new(&mut scale, 0.8..=1.6).step_by(0.05));
        set_label(&slider, Role::Slider, "UI scale");
        if slider.changed() {
            patch(
                actions,
                SettingsPatch {
                    ui_scale: Some(scale),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::SM);

        let mut reduce = s.reduce_motion;
        let check = ui.add(Checkbox::new(&mut reduce, "Reduce motion"));
        if check.changed() {
            patch(
                actions,
                SettingsPatch {
                    reduce_motion: Some(reduce),
                    ..Default::default()
                },
            );
        }
        ui.label(egui::RichText::new("Off also stops the fluid motion.").size(size::XS));

        let ui = &mut cols[1];
        section_header(ui, "Reading");
        let mut witness = s.primary_witness.clone();
        let combo = ComboBox::from_id_salt("primary_witness")
            .selected_text(catalog.witness_label(&witness))
            .show_ui(ui, |ui| {
                for id in [GREEK_BIBLE, ENGLISH_BIBLE] {
                    ui.selectable_value(&mut witness, id.to_string(), catalog.witness_label(id));
                }
                for w in catalog.witnesses() {
                    ui.selectable_value(&mut witness, w.id.clone(), &w.name);
                }
            });
        set_label(&combo.response, Role::ComboBox, "Default witness");
        if witness != s.primary_witness {
            patch(
                actions,
                SettingsPatch {
                    primary_witness: Some(witness),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::SM);

        let mut show_numbers = s.show_verse_numbers;
        if ui
            .add(Checkbox::new(&mut show_numbers, "Show verse numbers"))
            .changed()
        {
            patch(
                actions,
                SettingsPatch {
                    show_verse_numbers: Some(show_numbers),
                    ..Default::default()
                },
            );
        }
        ui.add_space(space::MD);

        section_header(ui, "Liquid glass");
        let index = match s.glass_quality {
            GlassQuality::Off => 0,
            GlassQuality::Static => 1,
            GlassQuality::Fluid => 2,
        };
        if let Some(i) = segmented(ui, "Glass quality", &["Off", "Static", "Fluid"], index) {
            let quality = match i {
                0 => GlassQuality::Off,
                1 => GlassQuality::Static,
                _ => GlassQuality::Fluid,
            };
            patch(
                actions,
                SettingsPatch {
                    glass_quality: Some(quality),
                    ..Default::default()
                },
            );
        }
    });
}

fn patch(actions: &mut Vec<Action>, patch: SettingsPatch) {
    actions.push(Action::UpdateSettings { patch });
}
