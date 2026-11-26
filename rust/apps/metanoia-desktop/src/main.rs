//! `metanoia` desktop binary: parses flags, builds the runtime, and runs the eframe window.

use std::path::PathBuf;
use std::process::ExitCode;

use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::paths::{default_data_dir, find_content_db, parse_args};
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};

fn main() -> ExitCode {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!("metanoia: {msg}");
            eprintln!("usage: metanoia [--content-db PATH] [--data-dir PATH] [--window WxH]");
            return ExitCode::from(2);
        }
    };

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let cwd = std::env::current_dir().ok();
    let mut starts: Vec<&std::path::Path> = Vec::new();
    if let Some(dir) = exe_dir.as_deref() {
        starts.push(dir);
    }
    if let Some(dir) = cwd.as_deref() {
        starts.push(dir);
    }
    let content_db = match cli.content_db.clone().or_else(|| find_content_db(&starts)) {
        Some(path) => path,
        None => {
            eprintln!("metanoia: data/bible.db not found; pass --content-db PATH");
            return ExitCode::FAILURE;
        }
    };
    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);

    let paths = Paths {
        content_db: content_db.clone(),
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let catalog = match Catalog::load(&content_db) {
        Ok(catalog) => catalog,
        Err(err) => {
            eprintln!("metanoia: cannot read {}: {err}", content_db.display());
            return ExitCode::FAILURE;
        }
    };
    let runtime = match Runtime::new(paths) {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("metanoia: {err}");
            return ExitCode::FAILURE;
        }
    };

    let (w, h) = cli.window;
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_title("Metanoia - Bible Study")
            .with_inner_size([w as f32, h as f32])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Metanoia",
        options,
        Box::new(move |cc| {
            let mut app = DesktopApp::new(runtime, catalog, &cc.egui_ctx);
            app.attach_render_state(cc.wgpu_render_state.clone());
            Ok(Box::new(app))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("metanoia: window error: {err}");
            ExitCode::FAILURE
        }
    }
}
