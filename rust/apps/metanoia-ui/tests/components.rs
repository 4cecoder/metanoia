#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Components rendered in an egui_kittest harness. Each asserts its accessible label is exposed.

use egui::Rect;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_ui::{
    glass_panel, rail_tab, segmented, stat_tile, toast, verse_row, GlassSink, Icon, NoGlass, Theme,
};

#[derive(Default)]
struct Clicks {
    tab: Option<&'static str>,
    highlighted: Option<u16>,
    copied: Option<u16>,
    chosen: Option<usize>,
    row_selected: bool,
}

#[test]
fn rail_tab_exposes_label_and_reports_click() {
    let mut harness = Harness::new_ui_state(
        |ui, s: &mut Clicks| {
            Theme::apply(ui.ctx(), metanoia_ui::Mode::Night, 1.0);
            if rail_tab(ui, Icon::BookOpen, "Reader", true).clicked() {
                s.tab = Some("Reader");
            }
            if rail_tab(ui, Icon::Search, "Search", false).clicked() {
                s.tab = Some("Search");
            }
        },
        Clicks::default(),
    );
    harness.run();
    harness.get_by_label("Search").click();
    harness.run();
    assert_eq!(harness.state().tab, Some("Search"));
    harness.get_by_label("Reader");
}

#[test]
fn verse_row_exposes_actions_and_selects() {
    let mut harness = Harness::new_ui_state(
        |ui, s: &mut Clicks| {
            Theme::apply(ui.ctx(), metanoia_ui::Mode::Night, 1.0);
            let r = verse_row(
                ui,
                16,
                "For God so loved the world",
                false,
                None,
                false,
                false,
            );
            if r.row.clicked() {
                s.row_selected = true;
            }
            if r.highlight.clicked() {
                s.highlighted = Some(16);
            }
            if r.copy.clicked() {
                s.copied = Some(16);
            }
        },
        Clicks::default(),
    );
    harness.run();
    let verse = harness.get_by_label("Verse 16");
    assert!(verse
        .value()
        .unwrap_or_default()
        .contains("For God so loved"));
    harness.get_by_label("Note verse 16");
    harness.get_by_label("Bookmark verse 16");
    harness.get_by_label("Study verse 16");
    harness.get_by_label("Highlight verse 16").click();
    harness.run();
    assert_eq!(harness.state().highlighted, Some(16));
    harness.get_by_label("Copy verse 16").click();
    harness.run();
    assert_eq!(harness.state().copied, Some(16));
}

#[test]
fn segmented_reports_chosen_option() {
    let mut harness = Harness::new_ui_state(
        |ui, s: &mut Clicks| {
            Theme::apply(ui.ctx(), metanoia_ui::Mode::Night, 1.0);
            if let Some(i) = segmented(ui, "Glass quality", &["Off", "Static", "Fluid"], 2) {
                s.chosen = Some(i);
            }
        },
        Clicks::default(),
    );
    harness.run();
    harness.get_by_label("Glass quality");
    harness.get_by_label("Static").click();
    harness.run();
    assert_eq!(harness.state().chosen, Some(1));
}

#[test]
fn glass_panel_without_glass_paints_fallback_and_lays_out_content() {
    let mut harness = Harness::new_ui(|ui| {
        Theme::apply(ui.ctx(), metanoia_ui::Mode::Day, 1.0);
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(300.0, 200.0));
        let mut sink = NoGlass;
        glass_panel(ui, &mut sink, rect, 14.0, |ui| {
            ui.label("Inside the panel");
        });
    });
    harness.run();
    harness.get_by_label("Inside the panel");
}

#[test]
fn stat_tile_and_toast_expose_labels() {
    let mut harness = Harness::new_ui(|ui| {
        Theme::apply(ui.ctx(), metanoia_ui::Mode::Night, 1.0);
        stat_tile(ui, "Chapters read", "42", "all time");
        toast(ui, "Could not save note", true);
    });
    harness.run();
    assert_eq!(harness.query_all_by_label("Chapters read").count(), 2);
    assert_eq!(harness.query_all_by_label("Could not save note").count(), 2);
}

#[test]
fn glass_sink_is_called_with_the_panel_rect() {
    #[derive(Default)]
    struct Recorder(Vec<(Rect, f32)>);
    impl GlassSink for Recorder {
        fn register_panel(&mut self, rect: Rect, radius: f32) -> bool {
            self.0.push((rect, radius));
            true
        }
    }
    let mut harness = Harness::new_ui_state(
        |ui, rec: &mut Recorder| {
            Theme::apply(ui.ctx(), metanoia_ui::Mode::Night, 1.0);
            let rect = Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(120.0, 90.0));
            glass_panel(ui, rec, rect, 22.0, |ui| {
                ui.label("Rail");
            });
        },
        Recorder::default(),
    );
    harness.run();
    let panels = &harness.state().0;
    assert!(!panels.is_empty());
    assert_eq!(panels[0].1, 22.0);
}

#[test]
fn verse_rows_go_compact_when_text_would_get_squeezed() {
    use metanoia_ui::components::verse_row_is_compact;
    assert!(
        verse_row_is_compact(380.0, 24.0),
        "phone-ish width floats the actions"
    );
    assert!(
        !verse_row_is_compact(900.0, 24.0),
        "wide rows keep the action gutter"
    );
}
