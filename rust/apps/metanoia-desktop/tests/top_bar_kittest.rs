#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! The top bar must fit, without overlaps, at every supported window width.

use std::path::Path;
use std::time::Duration;

use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::views::top_bar::Density;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, SettingsPatch};

fn build_app(data_dir: &Path) -> DesktopApp {
    let content = data_dir.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    DesktopApp::new(runtime, catalog, &egui::Context::default())
}

fn top_bar_rects(h: &Harness<'_, DesktopApp>) -> Vec<(String, egui::Rect)> {
    h.state()
        .ui_nodes()
        .iter()
        .filter(|n| n.rect.max.y <= 80.0)
        .map(|n| (n.label.clone(), n.rect))
        .collect()
}

fn check(width: f32, parallel: bool, inspector: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, 800.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            build_app(dir.path()),
        );
    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            parallel: Some(parallel),
            parallel_witness: Some("grc-rp2018".into()),
            primary_witness: Some("eng-web".into()),
            ..SettingsPatch::default()
        },
    });
    if inspector {
        h.state_mut().dispatch(Action::ToggleInspector);
    }
    for _ in 0..6 {
        h.state_mut().wait_idle(Duration::from_millis(100));
        h.run_steps(1);
    }
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0));
    let rects = top_bar_rects(&h);
    assert!(
        rects.len() >= 8,
        "{width}: too few top-bar widgets {rects:?}"
    );
    for (label, rect) in &rects {
        assert!(
            window.contains_rect(*rect),
            "{width} parallel={parallel}: `{label}` {rect:?} is outside the window; bar: {:?}",
            rects
                .iter()
                .map(|(l, r)| format!("{l}:{:.0}-{:.0}", r.min.x, r.max.x))
                .collect::<Vec<_>>()
        );
    }
    for (i, (la, a)) in rects.iter().enumerate() {
        for (lb, b) in &rects[i + 1..] {
            let overlap = a.intersect(*b);
            assert!(
                overlap.width() <= 0.5 || overlap.height() <= 0.5,
                "{width} parallel={parallel}: `{la}` {a:?} overlaps `{lb}` {b:?}"
            );
        }
    }
}

#[test]
fn top_bar_fits_at_every_width() {
    for width in [900.0, 1024.0, 1280.0, 1440.0, 1920.0] {
        for parallel in [false, true] {
            check(width, parallel, false);
        }
    }
}

#[test]
fn top_bar_fits_with_the_inspector_open() {
    for width in [900.0, 1280.0] {
        check(width, true, true);
    }
}

#[test]
fn density_drops_controls_as_the_window_narrows() {
    assert_eq!(Density::for_width(1900.0), Density::Full);
    assert_eq!(Density::for_width(1264.0), Density::Compact);
    assert_eq!(Density::for_width(884.0), Density::Tight);
}

/// macOS draws the traffic lights over the header's left gutter (full-size content view): no
/// control may start inside it, and the lights are centred on the header pill.
#[test]
fn header_controls_clear_the_traffic_lights() {
    use metanoia_desktop::views::top_bar::{TRAFFIC_LIGHTS_INSET, TRAFFIC_LIGHTS_LEFT};
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            build_app(dir.path()),
        );
    for _ in 0..3 {
        h.run_steps(1);
    }
    let first = top_bar_rects(&h)
        .iter()
        .map(|(_, r)| r.min.x)
        .fold(f32::MAX, f32::min);
    assert!(
        first >= TRAFFIC_LIGHTS_INSET,
        "first header control at x={first} is under the traffic lights"
    );
    if cfg!(target_os = "macos") {
        // Lights (16 + ~56 wide) end well before the pill starts.
        let lights_end = std::hint::black_box(TRAFFIC_LIGHTS_LEFT) + 60.0;
        assert!(
            lights_end < TRAFFIC_LIGHTS_INSET,
            "lights end at {lights_end}"
        );
    }
    let pill = h.state().title_bar_y();
    assert!(
        pill.min >= 0.0 && pill.span() >= 40.0,
        "pill range {pill:?}"
    );
}
