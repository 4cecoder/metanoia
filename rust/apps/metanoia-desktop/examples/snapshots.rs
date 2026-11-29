#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Offscreen tab snapshots: renders each tab of the desktop app to a PNG, with no window.
//!
//! Usage: `cargo run -p metanoia-desktop --example snapshots -- [OUTDIR]`
//! Default OUTDIR: `rust/target/mh/screens/offscreen`. Each tab is 1440x900, Night theme,
//! John 3 loaded with verse 16 selected; the inspector is open on the Reader tab.
//!
//! The glass background needs eframe's wgpu render state, which egui_kittest does not
//! provide, so panels use the frosted fallback fill (the same path as `GlassQuality::Off`).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Passage, SettingsPatch, Tab};

/// Tab, file stem.
const TABS: [(Tab, &str); 8] = [
    (Tab::Reader, "reader"),
    (Tab::Search, "search"),
    (Tab::Study, "study"),
    (Tab::Notes, "notes"),
    (Tab::Library, "library"),
    (Tab::Voice, "voice"),
    (Tab::Stats, "stats"),
    (Tab::Settings, "settings"),
];

fn main() -> ExitCode {
    let out = std::env::args()
        .nth(1)
        .map_or_else(default_out, PathBuf::from);
    if let Err(err) = std::fs::create_dir_all(&out) {
        eprintln!("snapshots: cannot create {}: {err}", out.display());
        return ExitCode::FAILURE;
    }
    // METANOIA_CONTENT_DIR, else the repo's rust/target/content (`cargo mh content build`).
    let content = std::env::var_os("METANOIA_CONTENT_DIR").map_or_else(
        || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/content")),
        PathBuf::from,
    );
    let data_dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("snapshots: temp dir: {err}");
            return ExitCode::FAILURE;
        }
    };
    for (tab, stem) in TABS {
        let path = out.join(format!("{stem}.png"));
        if let Err(err) = snapshot(&content, data_dir.path(), tab, &path) {
            eprintln!("snapshots: {stem}: {err}");
            return ExitCode::FAILURE;
        }
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        println!("{} ({bytes} bytes)", path.display());
    }
    let compact_path = out.join("compact-480x320.png");
    if let Err(err) = snapshot_compact(&content, data_dir.path(), &compact_path) {
        eprintln!("snapshots: compact-480x320: {err}");
        return ExitCode::FAILURE;
    }
    println!(
        "{} ({} bytes)",
        compact_path.display(),
        std::fs::metadata(&compact_path)
            .map(|m| m.len())
            .unwrap_or(0)
    );
    let missing_path = out.join("not-in-witness.png");
    if let Err(err) = snapshot_not_in_witness(&content, data_dir.path(), &missing_path) {
        eprintln!("snapshots: not-in-witness: {err}");
        return ExitCode::FAILURE;
    }
    println!(
        "{} ({} bytes)",
        missing_path.display(),
        std::fs::metadata(&missing_path)
            .map(|m| m.len())
            .unwrap_or(0)
    );
    ExitCode::SUCCESS
}

fn default_out() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/mh/screens/offscreen"
    ))
}

fn snapshot(content: &Path, data_dir: &Path, tab: Tab, path: &Path) -> Result<(), String> {
    let paths = Paths {
        content_dir: content.to_path_buf(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).map_err(|e| e.to_string())?;
    let catalog = Catalog::load(content, "orthodox").map_err(|e| e.to_string())?;
    let app = DesktopApp::new(runtime, catalog, &egui::Context::default());

    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .wgpu()
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            theme_mode: Some("night".to_string()),
            // Greek Bible with the English pane beside it.
            parallel: Some(true),
            ..SettingsPatch::default()
        },
    });
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle(&mut harness)?;
    harness
        .state_mut()
        .dispatch(Action::SelectVerse { number: 16 });
    harness.state_mut().dispatch(Action::SwitchTab { tab });
    let inspector_open = harness.state().state().inspector_open;
    if (tab == Tab::Reader) != inspector_open {
        harness.state_mut().dispatch(Action::ToggleInspector);
    }
    for _ in 0..3 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run();
    }

    let image = harness.render()?;
    image
        .save(path)
        .map_err(|e| format!("write {}: {e}", path.display()))
}

/// Runs frames until John 3 is loaded and ready.
fn settle(harness: &mut Harness<'_, DesktopApp>) -> Result<(), String> {
    for _ in 0..300 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        let state = harness.state().state();
        if state.passage.book == "John"
            && state.passage.chapter == 3
            && matches!(state.chapter, Job::Ready(_))
        {
            return Ok(());
        }
    }
    Err("John 3 did not load".into())
}

fn snapshot_compact(content: &Path, data_dir: &Path, path: &Path) -> Result<(), String> {
    let paths = Paths {
        content_dir: content.to_path_buf(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).map_err(|e| e.to_string())?;
    let catalog = Catalog::load(content, "orthodox").map_err(|e| e.to_string())?;
    let app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(480.0, 320.0))
        .wgpu()
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness
        .state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Reader });
    harness.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            theme_mode: Some("night".to_string()),
            parallel: Some(false),
            ..SettingsPatch::default()
        },
    });
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle(&mut harness)?;
    for _ in 0..3 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run();
    }
    let image = harness.render()?;
    image
        .save(path)
        .map_err(|e| format!("write {}: {e}", path.display()))
}

fn snapshot_not_in_witness(content: &Path, data_dir: &Path, path: &Path) -> Result<(), String> {
    let paths = Paths {
        content_dir: content.to_path_buf(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).map_err(|e| e.to_string())?;
    let catalog = Catalog::load(content, "orthodox").map_err(|e| e.to_string())?;
    let app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .wgpu()
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness
        .state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Reader });
    harness.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            theme_mode: Some("night".to_string()),
            parallel: Some(false),
            ..SettingsPatch::default()
        },
    });
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-lxxe", "Matthew", 1, None),
    });
    for _ in 0..300 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        let state = harness.state().state();
        if state.passage.book == "Matthew"
            && state.passage.chapter == 1
            && matches!(state.chapter, Job::Ready(_))
        {
            break;
        }
    }
    for _ in 0..3 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run();
    }
    let image = harness.render()?;
    image
        .save(path)
        .map_err(|e| format!("write {}: {e}", path.display()))
}
