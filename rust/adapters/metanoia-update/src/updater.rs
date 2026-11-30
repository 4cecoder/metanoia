//! Silent updater: check -> download -> verify -> stage (background), apply on launch/quit,
//! roll back when a fresh version never reaches its first frame.
//!
//! Layout under `updates_dir` (`~/Library/Application Support/Metanoia/updates`):
//! `state.json`, `prefs.json`, `<tag>/Metanoia.app` (staged), `<tag>/*.part` (in-flight download).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::fetch::{self, Limits};
use crate::plan::{self, InstallKind, Pending, Plan, Startup, UpdateState};
use crate::{stage, swap};

pub const BUNDLE_NAME: &str = "Metanoia.app";

fn state_path(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn prefs_path(dir: &Path) -> PathBuf {
    dir.join("prefs.json")
}

/// "Automatic updates" setting; default on.
pub fn load_auto(dir: &Path) -> bool {
    std::fs::read_to_string(prefs_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("auto").and_then(serde_json::Value::as_bool))
        .unwrap_or(true)
}

pub fn save_auto(dir: &Path, auto: bool) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(
        prefs_path(dir),
        serde_json::json!({ "auto": auto }).to_string(),
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Idle,
    Checking,
    Downloading {
        tag: String,
        done: u64,
        total: u64,
    },
    /// Staged; applies on next launch/quit, or now via "Restart to update".
    Ready {
        tag: String,
    },
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Config {
    pub api_base: String,
    pub updates_dir: PathBuf,
    pub current: String,
    pub kind: InstallKind,
    pub os: String,
    pub arch: String,
    pub nightly: bool,
    /// Tests only: accept http://127.0.0.1 download URLs.
    pub allow_local_http: bool,
    pub limits: Limits,
}

impl Config {
    pub fn production(updates_dir: PathBuf, current: String, kind: InstallKind) -> Self {
        Self {
            api_base: crate::API_BASE.to_string(),
            updates_dir,
            current,
            kind,
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            nightly: false,
            allow_local_http: false,
            limits: Limits::default(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    Staged(String),
    Skipped(&'static str),
}

fn io_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// One full cycle. `auto` gates downloading. `status` receives progress.
pub fn run_cycle(
    cfg: &Config,
    auto: bool,
    status: &mut dyn FnMut(Status),
) -> Result<Outcome, String> {
    std::fs::create_dir_all(&cfg.updates_dir).map_err(io_err)?;
    let sp = state_path(&cfg.updates_dir);
    let mut state = UpdateState::load(&sp);
    status(Status::Checking);
    let release = crate::check_at(&cfg.api_base, &cfg.current, cfg.nightly).map_err(io_err)?;
    state.last_check_ms = now_ms();
    let Some(release) = release else {
        state.save(&sp).map_err(io_err)?;
        return Ok(Outcome::UpToDate);
    };
    let decision = plan::plan(&cfg.current, &release.tag, &state, &cfg.kind, auto);
    match decision {
        Plan::Nothing => {
            state.save(&sp).map_err(io_err)?;
            Ok(Outcome::UpToDate)
        }
        Plan::Skip(why) => {
            eprintln!("metanoia-update: {why}");
            state.save(&sp).map_err(io_err)?;
            Ok(Outcome::Skipped(why))
        }
        Plan::AlreadyStaged => {
            state.save(&sp).map_err(io_err)?;
            Ok(Outcome::Staged(release.tag))
        }
        Plan::Download => {
            let tag = release.tag.clone();
            let asset = plan::pick_asset(&release.assets, &tag, &cfg.os, &cfg.arch)
                .ok_or("no build for this platform in the release")?;
            if !plan::is_trusted_url(&asset.url, cfg.allow_local_http) {
                return Err("untrusted download URL".into());
            }
            let sums = match plan::sums_asset(&release.assets) {
                Some(a) if asset.sha256.is_none() => {
                    if !plan::is_trusted_url(&a.url, cfg.allow_local_http) {
                        return Err("untrusted checksum URL".into());
                    }
                    Some(plan::parse_sums(&fetch::get_text(&a.url).map_err(io_err)?))
                }
                _ => None,
            };
            let expected = plan::expected_digest(asset, sums.as_ref())
                .ok_or("release has no checksum; refusing to install")?;
            let tag_dir = cfg.updates_dir.join(&tag);
            std::fs::create_dir_all(&tag_dir).map_err(io_err)?;
            let part = tag_dir.join(format!("{}.part", asset.name));
            status(Status::Downloading {
                tag: tag.clone(),
                done: 0,
                total: asset.size,
            });
            let mut last = 0u64;
            fetch::download_verified(
                &asset.url,
                &part,
                &expected,
                cfg.limits,
                &mut |done, total| {
                    // Report at most every ~1 MiB so the UI is not spammed.
                    if done == total || done.saturating_sub(last) >= 1 << 20 {
                        last = done;
                        status(Status::Downloading {
                            tag: tag.clone(),
                            done,
                            total,
                        });
                    }
                },
            )
            .map_err(io_err)?;
            let extract = tag_dir.join("extract");
            let _ = std::fs::remove_dir_all(&extract);
            stage::extract_zip(&part, &extract).map_err(io_err)?;
            let app = extract.join(BUNDLE_NAME);
            stage::validate_mac_bundle(&app).map_err(io_err)?;
            let staged = tag_dir.join(BUNDLE_NAME);
            let _ = std::fs::remove_dir_all(&staged);
            std::fs::rename(&app, &staged).map_err(io_err)?;
            let _ = std::fs::remove_dir_all(&extract);
            let _ = std::fs::remove_file(&part);
            // Drop any older staged tag.
            if let Some(old) = state.staged.replace(tag.clone()).filter(|t| *t != tag) {
                let _ = std::fs::remove_dir_all(cfg.updates_dir.join(old));
            }
            state.save(&sp).map_err(io_err)?;
            Ok(Outcome::Staged(tag))
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Swaps the staged bundle over `app`. Records the pending launch so a bad version rolls back.
pub fn apply_staged(updates_dir: &Path, current: &str, app: &Path) -> Result<String, String> {
    let sp = state_path(updates_dir);
    let mut state = UpdateState::load(&sp);
    let tag = state.staged.clone().ok_or("nothing staged")?;
    let staged = updates_dir.join(&tag).join(BUNDLE_NAME);
    stage::validate_mac_bundle(&staged).map_err(io_err)?;
    swap::install(&staged, app).map_err(io_err)?;
    state.staged = None;
    state.previous = Some(current.to_string());
    state.pending = Some(Pending {
        tag: tag.clone(),
        attempts: 0,
    });
    state.save(&sp).map_err(io_err)?;
    let _ = std::fs::remove_dir_all(updates_dir.join(&tag));
    Ok(tag)
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartupOutcome {
    Continue,
    /// A swap or rollback happened; start the app at this path and exit.
    Relaunch(PathBuf),
}

/// First thing in `main`. Never fails the launch: problems are logged and the app starts.
pub fn startup(updates_dir: &Path, current: &str, kind: &InstallKind) -> StartupOutcome {
    let InstallKind::MacBundle { app } = kind else {
        return StartupOutcome::Continue;
    };
    let sp = state_path(updates_dir);
    let mut state = UpdateState::load(&sp);
    let has_previous = swap::previous_slot(app).is_dir();
    match plan::startup(current, &state, kind, has_previous) {
        Startup::Normal { count_attempt } => {
            if count_attempt {
                if let Some(p) = state.pending.as_mut() {
                    p.attempts += 1;
                }
                let _ = state.save(&sp);
            }
            StartupOutcome::Continue
        }
        Startup::ApplyStaged { tag } => match apply_staged(updates_dir, current, app) {
            Ok(_) => StartupOutcome::Relaunch(app.clone()),
            Err(e) => {
                eprintln!("metanoia-update: could not apply {tag}: {e}");
                StartupOutcome::Continue
            }
        },
        Startup::Rollback { bad_tag } => {
            eprintln!("metanoia-update: {bad_tag} failed to start; rolling back");
            match swap::rollback(app) {
                Ok(()) => {
                    state.bad.push(bad_tag);
                    state.pending = None;
                    let _ = state.save(&sp);
                    StartupOutcome::Relaunch(app.clone())
                }
                Err(e) => {
                    eprintln!("metanoia-update: rollback failed: {e}");
                    StartupOutcome::Continue
                }
            }
        }
        Startup::DropStaged => {
            if let Some(tag) = state.staged.take() {
                let _ = std::fs::remove_dir_all(updates_dir.join(tag));
            }
            let _ = state.save(&sp);
            StartupOutcome::Continue
        }
    }
}

/// Call after the first successful frame. Returns the tag when this launch just completed an
/// update (for the one-line "Updated to ..." notice).
pub fn mark_launched_ok(updates_dir: &Path, current: &str) -> Option<String> {
    let sp = state_path(updates_dir);
    let mut state = UpdateState::load(&sp);
    let pending = state.pending.take_if(|p| p.tag == current)?;
    let _ = state.save(&sp);
    Some(pending.tag)
}

/// Starts `app` as a new instance (LaunchServices).
pub fn relaunch(app: &Path) {
    let _ = std::process::Command::new("open")
        .arg("-n")
        .arg(app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[derive(Debug)]
struct Shared {
    status: Mutex<Status>,
    auto: AtomicBool,
}

#[derive(Debug)]
enum Cmd {
    CheckNow,
}

#[derive(Debug)]
/// Background worker handle. Cheap to clone-by-reference; all methods are non-blocking.
pub struct Handle {
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
    cfg: Config,
}

impl Handle {
    /// Starts the worker: first check after `initial_delay`, then every 6 h.
    pub fn spawn(cfg: Config, initial_delay: Duration) -> Self {
        let auto = load_auto(&cfg.updates_dir);
        let staged = UpdateState::load(&state_path(&cfg.updates_dir)).staged;
        let shared = Arc::new(Shared {
            status: Mutex::new(staged.map_or(Status::Idle, |tag| Status::Ready { tag })),
            auto: AtomicBool::new(auto),
        });
        let (tx, rx) = mpsc::channel();
        if matches!(cfg.kind, InstallKind::MacBundle { .. }) {
            let (shared2, cfg2) = (shared.clone(), cfg.clone());
            std::thread::spawn(move || worker(&shared2, &cfg2, &rx, initial_delay));
        } else {
            eprintln!(
                "metanoia-update: auto-update inactive for this install ({:?})",
                cfg.kind
            );
        }
        Self { shared, tx, cfg }
    }

    /// False for dev builds and unsupported layouts.
    pub fn managed(&self) -> bool {
        matches!(self.cfg.kind, InstallKind::MacBundle { .. })
    }

    pub fn status(&self) -> Status {
        self.shared
            .status
            .lock()
            .map_or(Status::Idle, |s| s.clone())
    }

    pub fn auto(&self) -> bool {
        self.shared.auto.load(Ordering::Relaxed)
    }

    pub fn set_auto(&self, on: bool) {
        self.shared.auto.store(on, Ordering::Relaxed);
        save_auto(&self.cfg.updates_dir, on);
    }

    pub fn check_now(&self) {
        let _ = self.tx.send(Cmd::CheckNow);
    }

    /// Swaps the staged bundle in now (on quit, or "Restart to update"). Returns the app path
    /// to relaunch. A no-op error when nothing is staged.
    pub fn apply(&self) -> Result<PathBuf, String> {
        let InstallKind::MacBundle { app } = &self.cfg.kind else {
            return Err("this install cannot self-update".into());
        };
        apply_staged(&self.cfg.updates_dir, &self.cfg.current, app)?;
        set(&self.shared, Status::Idle);
        Ok(app.clone())
    }

    /// Call once after the first frame; returns the tag when this launch completed an update.
    pub fn confirm_launch(&self) -> Option<String> {
        mark_launched_ok(&self.cfg.updates_dir, &self.cfg.current)
    }

    /// On quit: apply a staged update silently (no relaunch). Errors are logged.
    pub fn apply_on_quit(&self) {
        if matches!(self.status(), Status::Ready { .. }) && self.auto() {
            if let Err(e) = self.apply() {
                eprintln!("metanoia-update: apply on quit failed: {e}");
            }
        }
    }
}

fn set(shared: &Shared, s: Status) {
    if let Ok(mut g) = shared.status.lock() {
        *g = s;
    }
}

fn worker(shared: &Arc<Shared>, cfg: &Config, rx: &mpsc::Receiver<Cmd>, initial: Duration) {
    let mut wait = initial;
    loop {
        let manual = match rx.recv_timeout(wait) {
            Ok(Cmd::CheckNow) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let state = UpdateState::load(&state_path(&cfg.updates_dir));
        let due = plan::check_due(now_ms(), state.last_check_ms);
        let auto = shared.auto.load(Ordering::Relaxed);
        if manual || (auto && due) {
            let previous = shared.status.lock().map_or(Status::Idle, |s| s.clone());
            let result = run_cycle(cfg, auto || manual, &mut |s| set(shared, s));
            set(
                shared,
                match result {
                    Ok(Outcome::Staged(tag)) => Status::Ready { tag },
                    Ok(_) => match previous {
                        Status::Ready { tag } => Status::Ready { tag },
                        _ => Status::Idle,
                    },
                    Err(e) => {
                        eprintln!("metanoia-update: {e}");
                        Status::Failed(e)
                    }
                },
            );
        }
        wait = Duration::from_millis(plan::CHECK_INTERVAL_MS as u64);
    }
}
