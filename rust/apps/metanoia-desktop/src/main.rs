//! `metanoia` desktop binary: parses flags, builds the runtime, and runs the eframe window.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::integrations::AdapterIntegrations;
use metanoia_desktop::paths::{default_data_dir, find_content_dir, parse_args, Cli};
use metanoia_desktop::tts::{find_voices_json, DesktopAudioSink, VoiceCatalog, WorkerConfig};
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::Action;

fn main() -> ExitCode {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(cli) => cli,
        Err(msg) => {
            eprintln!("metanoia: {msg}");
            eprintln!(
                "usage: metanoia [--content-dir DIR] [--legacy-db PATH] [--data-dir PATH] [--window WxH] [--control PATH] [--screens DIR]"
            );
            return ExitCode::from(2);
        }
    };

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let cwd = std::env::current_dir().ok();
    let mut starts: Vec<&Path> = Vec::new();
    if let Some(dir) = exe_dir.as_deref() {
        starts.push(dir);
    }
    if let Some(dir) = cwd.as_deref() {
        starts.push(dir);
    }
    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);
    // Self-update: first thing, before any window. Swaps in a staged update or rolls back a
    // version that never started, then relaunches. Dev builds and unknown layouts skip.
    let current = metanoia_desktop::RELEASE_VERSION;
    let updates_dir = data_dir.join("updates");
    let install = std::env::current_exe()
        .map_or(metanoia_update::plan::InstallKind::Unsupported, |exe| {
            metanoia_update::plan::classify_exe(&exe, std::env::consts::OS)
        });
    if install == metanoia_update::plan::InstallKind::Dev {
        eprintln!("metanoia: dev build, auto-update disabled");
    }
    if let metanoia_update::updater::StartupOutcome::Relaunch(app) =
        metanoia_update::updater::startup(&updates_dir, current, &install)
    {
        metanoia_update::updater::relaunch(&app);
        return ExitCode::SUCCESS;
    }
    let updater = Arc::new(metanoia_update::updater::Handle::spawn(
        metanoia_update::updater::Config::production(updates_dir, current.to_string(), install),
        std::time::Duration::from_secs(20),
    ));
    let env_dir = std::env::var_os("METANOIA_CONTENT_DIR").map(PathBuf::from);
    let content_dir = match cli
        .content_dir
        .clone()
        .or_else(|| find_content_dir(env_dir.as_deref(), &data_dir, &starts))
    {
        Some(path) => path,
        None => {
            eprintln!(
                "metanoia: content shards not found; pass --content-dir DIR, set \
                 METANOIA_CONTENT_DIR, or run `cargo mh content build` (see README)"
            );
            return ExitCode::FAILURE;
        }
    };

    let paths = Paths {
        content_dir: content_dir.clone(),
        content_db: cli.legacy_db.clone(),
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let found_voices = find_voices_json(&starts);
    let user_voices = data_dir.join("voices.json");
    let voice_base = found_voices
        .as_ref()
        .map(|(_, base)| base.clone())
        .unwrap_or_else(|| data_dir.clone());
    let voices = VoiceCatalog::load(
        found_voices.as_ref().map(|(p, _)| p.as_path()),
        user_voices,
        &voice_base,
    );
    let audio_sink = Arc::new(DesktopAudioSink::new(WorkerConfig {
        voices_json: found_voices.as_ref().map(|(p, _)| p.clone()),
        base_dir: Some(voice_base),
        speed_file: Some(data_dir.join("tts_speed.json")),
        ..WorkerConfig::default()
    }));
    audio_sink.seed_clones(&voices);
    let mut runtime = match Runtime::with_audio(paths, audio_sink.clone()) {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("metanoia: {err}");
            return ExitCode::FAILURE;
        }
    };
    let catalog = match Catalog::load(&content_dir, &runtime.state().settings.canon) {
        Ok(catalog) => catalog,
        Err(err) => {
            eprintln!("metanoia: cannot read {}: {err}", content_dir.display());
            return ExitCode::FAILURE;
        }
    };
    let control_server = match start_control(&cli) {
        Ok(server) => server,
        Err(msg) => {
            eprintln!("metanoia: {msg}");
            return ExitCode::FAILURE;
        }
    };
    let telemetry = start_telemetry(&data_dir.join("telemetry"));

    let (w, h) = cli.window;
    // The last window geometry wins over the command-line default when one was saved.
    let saved_window = runtime.state().settings.window;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Metanoia - Bible Study")
        .with_inner_size(match saved_window {
            Some(g) => [g.width.max(480.0), g.height.max(320.0)],
            None => [w as f32, h as f32],
        })
        .with_min_inner_size([480.0, 320.0])
        // macOS: no grey system title bar; content runs under the traffic lights, which sit in
        // the gutter left of the glass header (no-ops on other platforms).
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    if let Some(g) = saved_window {
        viewport = viewport.with_position([g.x, g.y]);
    }
    runtime.set_integrations(Arc::new(AdapterIntegrations));
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: viewport.with_icon(window_icon()),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Metanoia",
        options,
        Box::new(move |cc| {
            let mut app = DesktopApp::new(runtime, catalog, &cc.egui_ctx);
            // Managed installs update silently in the background; others keep the daily
            // check that shows a dismissible banner (the reducer decides whether it is due).
            if !updater.managed() {
                app.dispatch(Action::CheckForUpdate {
                    now_ms: now_millis(),
                    current: metanoia_desktop::RELEASE_VERSION.to_string(),
                });
            }
            app.attach_updater(updater);
            app.attach_voice(voices, audio_sink);
            app.set_voice_data_dir(&data_dir);
            app.attach_render_state(cc.wgpu_render_state.clone());
            if let Some(telemetry) = telemetry {
                app.attach_telemetry(telemetry);
            }
            #[cfg(unix)]
            if let Some(server) = control_server {
                app.attach_control(server);
            }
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

/// Starts the local telemetry journal and installs the crash hook. Telemetry is
/// local-only; a failure disables it with a warning and never stops the app.
fn start_telemetry(dir: &Path) -> Option<metanoia_telemetry::Telemetry> {
    use metanoia_telemetry::{install_panic_hook, Config, EventKind, Telemetry, Versions};
    use std::sync::Arc;

    let version = metanoia_desktop::RELEASE_VERSION.to_string();
    let versions = Versions {
        app: version.clone(),
        core: version.clone(),
        engine: version,
        content: "unknown".into(),
        models: "unknown".into(),
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
    };
    match Telemetry::init(Config::new(dir, versions)) {
        Ok(telemetry) => {
            telemetry.record(
                telemetry
                    .event(EventKind::Lifecycle, "app.start")
                    .with_ok(true),
            );
            // The snapshot is empty for now: the UI state is not shared with the hook thread.
            install_panic_hook(telemetry.clone(), Arc::new(|| serde_json::json!({})));
            Some(telemetry)
        }
        Err(err) => {
            eprintln!("metanoia: telemetry disabled: {err}");
            None
        }
    }
}

/// Binds the app-control socket when `--control` is given. The pointer file next to the
/// socket (`<socket>.json`) holds the socket path, so tools can find a running app.
#[cfg(unix)]
fn start_control(cli: &Cli) -> Result<Option<metanoia_control::ControlServer>, String> {
    let Some(socket) = cli.control.as_ref() else {
        return Ok(None);
    };
    let pointer = PathBuf::from(format!("{}.json", socket.display()));
    let mut server = metanoia_control::ControlServer::bind_with_pointer(socket, &pointer)
        .map_err(|e| format!("control socket: {e}"))?;
    if let Some(dir) = cli.screens.as_ref() {
        std::fs::create_dir_all(dir).map_err(|e| format!("--screens {}: {e}", dir.display()))?;
        server.set_screenshot_dir(dir.clone());
    }
    Ok(Some(server))
}

/// The control protocol needs a Unix socket; other platforms refuse the flag.
#[cfg(not(unix))]
fn start_control(cli: &Cli) -> Result<Option<()>, String> {
    match cli.control {
        Some(_) => Err("--control is only supported on Unix".into()),
        None => Ok(None),
    }
}

/// The window/dock icon, rasterised from the bundled emblem SVG.
fn window_icon() -> egui::IconData {
    const SIZE: u32 = 256;
    metanoia_ui::brand::emblem_rgba(SIZE)
        .map(|rgba| egui::IconData {
            rgba,
            width: SIZE,
            height: SIZE,
        })
        .unwrap_or_default()
}

/// Epoch milliseconds for the reducer (update check and backup timestamps).
fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
