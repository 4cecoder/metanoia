//! The QA driver: launches the headed app per episode, executes generated steps
//! over the control socket, checks invariants after every step, shrinks the first
//! failing sequence per invariant, and saves regressions and a report.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use metanoia_protocol::control::{Client, Command as Wire, Response, TreeNode};
use serde_json::{json, Value};

use super::gen::{self, Corpus, QaStep};
use super::invariants::{self, Finding};
use super::report::{self, QaReport, ViolationRecord};
use super::rng::Rng;
use super::shrink::shrink;
use crate::app::{self, LaunchOpts};
use crate::{HarnessError, Result};

/// Steps per generated episode.
pub const EPISODE_LEN: usize = 120;
/// Default shrink budget: each try is a full app run.
pub const SHRINK_TRIES: usize = 24;
const DEFAULT_WINDOW: (u32, u32) = (1280, 800);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
const PING_TIMEOUT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(300);

/// Everything a QA run needs. Paths are absolute.
#[derive(Debug, Clone)]
pub struct QaConfig {
    pub rust_root: PathBuf,
    pub app: PathBuf,
    pub content_dir: PathBuf,
    pub run_dir: PathBuf,
    pub scenarios_dir: PathBuf,
    pub corpus: Corpus,
    pub episode_len: usize,
    pub shrink_tries: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeResult {
    /// `(step index, finding)` where step 0 is the launch and `n` is the nth step.
    pub findings: Vec<(usize, Finding)>,
    pub steps_run: usize,
    pub screenshot: Option<PathBuf>,
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Runs `steps` against a fresh app. With `stop_on_first`, stops after the first finding.
pub fn run_episode(
    cfg: &QaConfig,
    name: &str,
    steps: &[QaStep],
    stop_on_first: bool,
) -> Result<EpisodeResult> {
    let dir = cfg.run_dir.join("episodes").join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|source| HarnessError::Io {
            path: dir.clone(),
            source,
        })?;
    }
    let data = dir.join("data");
    let screens = dir.join("screens");
    // Unix socket paths are capped at ~104 bytes, so the socket lives in the temp dir.
    let socket = std::env::temp_dir().join(format!(
        "mhqa-{}-{}.sock",
        std::process::id(),
        name.replace(|c: char| !c.is_ascii_alphanumeric(), "")
    ));
    let log = dir.join("app.log");
    for sub in [&data, &screens] {
        std::fs::create_dir_all(sub).map_err(|source| HarnessError::Io {
            path: sub.clone(),
            source,
        })?;
    }
    let opts = LaunchOpts {
        app: Some(cfg.app.clone()),
        window: Some(format!("{}x{}", DEFAULT_WINDOW.0, DEFAULT_WINDOW.1)),
        screens: Some(screens.clone()),
        socket: Some(socket.clone()),
        data_dir: Some(data.clone()),
        content_dir: Some(cfg.content_dir.clone()),
        log: Some(log.clone()),
        ..LaunchOpts::default()
    };
    let info = match app::launch(&cfg.rust_root, &opts) {
        Ok(info) => info,
        Err(e) => {
            return Ok(EpisodeResult {
                findings: vec![(0, Finding::new(invariants::LAUNCH, e.to_string()))],
                steps_run: 0,
                screenshot: None,
            })
        }
    };
    let mut ex = Exec {
        cfg,
        opts,
        socket,
        pid: info.pid,
        client: None,
        requested: DEFAULT_WINDOW,
        acked: Vec::new(),
        findings: Vec::new(),
        screenshot: None,
        screens,
        data,
        log,
    };
    let mut steps_run = 0usize;
    for (i, step) in steps.iter().enumerate() {
        let index = i + 1;
        steps_run = index;
        if let Err(stop) = ex.exec(step, index) {
            ex.findings.push((index, stop));
            ex.capture_desktop();
            break;
        }
        if let Err(stop) = ex.check(index) {
            ex.findings.push((index, stop));
            ex.capture_desktop();
            break;
        }
        if stop_on_first && !ex.findings.is_empty() {
            break;
        }
    }
    ex.shutdown(steps_run);
    let _ = std::fs::remove_file(&ex.socket);
    Ok(EpisodeResult {
        findings: ex.findings,
        steps_run,
        screenshot: ex.screenshot,
    })
}

/// Mutable state for one episode.
struct Exec<'a> {
    cfg: &'a QaConfig,
    opts: LaunchOpts,
    socket: PathBuf,
    pid: u32,
    client: Option<Client>,
    requested: (u32, u32),
    /// Note markers whose write the app acknowledged (seen in state) before a kill.
    acked: Vec<String>,
    findings: Vec<(usize, Finding)>,
    screenshot: Option<PathBuf>,
    screens: PathBuf,
    data: PathBuf,
    log: PathBuf,
}

/// A transport failure or a broken invariant that ends the episode.
type Stop = Finding;

impl Exec<'_> {
    fn client(&mut self) -> std::result::Result<&mut Client, Stop> {
        if self.client.is_none() {
            let client = Client::connect(&self.socket).map_err(|e| {
                Finding::new(invariants::RESPONSIVE, format!("cannot connect: {e}"))
            })?;
            self.client = Some(client);
        }
        self.client
            .as_mut()
            .ok_or_else(|| Finding::new(invariants::RESPONSIVE, "no client"))
    }

    /// Sends one command. A transport error (timeout, closed socket) is a responsiveness finding.
    fn call(&mut self, cmd: Wire, timeout: Duration) -> std::result::Result<Response, Stop> {
        let name = command_name(&cmd);
        let client = self.client()?;
        client
            .set_timeout(Some(timeout))
            .map_err(|e| Finding::new(invariants::RESPONSIVE, e.to_string()))?;
        match client.call(cmd) {
            Ok(resp) => Ok(resp),
            Err(e) => {
                self.client = None;
                Err(Finding::new(
                    invariants::RESPONSIVE,
                    format!("no reply to `{name}` within {}s: {e}", timeout.as_secs()),
                ))
            }
        }
    }

    fn state(&mut self) -> std::result::Result<Value, Stop> {
        let resp = self.call(Wire::State { path: None }, CALL_TIMEOUT)?;
        resp.value
            .ok_or_else(|| Finding::new(invariants::STATE_VALID, "state returned no value"))
    }

    /// Runs one step. An error here ends the episode.
    fn exec(&mut self, step: &QaStep, index: usize) -> std::result::Result<(), Stop> {
        match step {
            // Widgets may be absent or disabled in the current state; that is not a bug,
            // so click, type, key and scroll replies are not checked.
            QaStep::Click { label } => {
                self.call(
                    Wire::Click {
                        label: label.clone(),
                    },
                    CALL_TIMEOUT,
                )?;
            }
            QaStep::Type { label, text } => {
                self.call(
                    Wire::Type {
                        label: label.clone(),
                        text: text.clone(),
                    },
                    CALL_TIMEOUT,
                )?;
            }
            QaStep::Key { key, modifiers } => {
                self.call(
                    Wire::Key {
                        key: key.clone(),
                        modifiers: modifiers.clone(),
                    },
                    CALL_TIMEOUT,
                )?;
            }
            QaStep::Scroll { label, dy } => {
                self.call(
                    Wire::Scroll {
                        label: label.clone(),
                        dy: *dy,
                    },
                    CALL_TIMEOUT,
                )?;
            }
            QaStep::Dispatch { action } => {
                let resp = self.call(
                    Wire::Dispatch {
                        action: action.clone(),
                    },
                    CALL_TIMEOUT,
                )?;
                if !resp.ok {
                    self.findings.push((
                        index,
                        Finding::new(
                            invariants::DISPATCH_REJECTED,
                            format!("{}: {}", action["type"], resp.error.unwrap_or_default()),
                        ),
                    ));
                }
            }
            QaStep::Resize { w, h } => {
                self.requested = (*w, *h);
                self.call(Wire::Resize { w: *w, h: *h }, CALL_TIMEOUT)?;
                std::thread::sleep(Duration::from_millis(120));
            }
            QaStep::Pause { ms } => std::thread::sleep(Duration::from_millis(*ms)),
            QaStep::Kill { await_marker } => {
                self.kill_and_relaunch(await_marker.as_deref(), index)?;
            }
        }
        std::thread::sleep(Duration::from_millis(40));
        Ok(())
    }

    /// Per-step invariants: responsive, state valid, UI tree sound.
    fn check(&mut self, index: usize) -> std::result::Result<(), Stop> {
        let resp = self.call(Wire::Ping, PING_TIMEOUT)?;
        if !resp.ok {
            return Err(Finding::new(
                invariants::RESPONSIVE,
                "ping answered with an error",
            ));
        }
        let state = self.state()?;
        let mut found: Vec<Finding> = invariants::check_state(&state, &self.cfg.corpus);
        let window = invariants::effective_window(self.requested);
        let active = state["active_tab"].as_str().map(str::to_string);
        let mut tree_findings = self.tree_findings(window, active.as_deref())?;
        if !tree_findings.is_empty() {
            // Layout can lag a resize or tab switch by a frame; only report what persists.
            std::thread::sleep(SETTLE);
            tree_findings = self.tree_findings(window, active.as_deref())?;
        }
        found.extend(tree_findings);
        if !found.is_empty() {
            self.note_screenshot()?;
        }
        for f in found {
            self.findings.push((index, f));
        }
        Ok(())
    }

    fn tree_findings(
        &mut self,
        window: (f32, f32),
        active: Option<&str>,
    ) -> std::result::Result<Vec<Finding>, Stop> {
        let resp = self.call(Wire::Tree, CALL_TIMEOUT)?;
        let Some(value) = resp.value else {
            return Ok(vec![Finding::new(
                invariants::UI_PRIMARY,
                "tree returned no value",
            )]);
        };
        match serde_json::from_value::<Vec<TreeNode>>(value) {
            Ok(nodes) => Ok(invariants::check_tree(&nodes, window, active)),
            Err(e) => Ok(vec![Finding::new(
                invariants::UI_PRIMARY,
                format!("tree did not parse: {e}"),
            )]),
        }
    }

    /// Whole-desktop capture when the app itself cannot answer (hang, crash). Best effort:
    /// a locked screen gives a useless image, which the report makes visible.
    fn capture_desktop(&mut self) {
        if self.screenshot.is_some() {
            return;
        }
        let path = self.screens.join("desktop.png");
        let ok = Process::new("screencapture")
            .arg("-x")
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if ok && path.exists() {
            self.screenshot = Some(path);
        }
    }

    /// Takes one screenshot per episode, on the first finding.
    fn note_screenshot(&mut self) -> std::result::Result<(), Stop> {
        if self.screenshot.is_some() {
            return Ok(());
        }
        let resp = self.call(
            Wire::Screenshot {
                name: "violation".into(),
            },
            CALL_TIMEOUT,
        )?;
        if resp.ok {
            std::thread::sleep(SETTLE);
            let path = self.screens.join("violation.png");
            if path.exists() {
                self.screenshot = Some(path);
            }
        }
        Ok(())
    }

    /// kill -9, then relaunch on the same data dir. Acknowledged writes must survive.
    fn kill_and_relaunch(
        &mut self,
        await_marker: Option<&str>,
        index: usize,
    ) -> std::result::Result<(), Stop> {
        if let Some(marker) = await_marker {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                let state = self.state()?;
                if invariants::note_contents(&state)
                    .iter()
                    .any(|c| c == marker)
                {
                    self.acked.push(marker.to_string());
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        self.client = None;
        let killed = Process::new("kill")
            .arg("-9")
            .arg(self.pid.to_string())
            .status();
        if !killed.is_ok_and(|s| s.success()) {
            return Err(Finding::new(invariants::RESPONSIVE, "kill -9 failed"));
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && Client::connect(&self.socket).is_ok() {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.opts.window = Some(format!("{}x{}", self.requested.0, self.requested.1));
        let info = app::launch(&self.cfg.rust_root, &self.opts).map_err(|e| {
            Finding::new(
                invariants::LAUNCH,
                format!("relaunch after kill -9 failed: {e}"),
            )
        })?;
        self.pid = info.pid;
        for f in invariants::check_user_db(&self.data.join("user.db"), &self.acked) {
            self.findings.push((index, f));
        }
        Ok(())
    }

    /// Quits the app (or kills it) and runs the end-of-episode checks.
    fn shutdown(&mut self, steps_run: usize) {
        // Own quit call with a short timeout: a hung app must not stall the run for the
        // harness's generous client timeout. Then wait briefly, then kill -9.
        if let Ok(mut client) = Client::connect(&self.socket) {
            if client.set_timeout(Some(PING_TIMEOUT)).is_ok() {
                let _ = client.call(Wire::Quit);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && alive(self.pid) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if alive(self.pid) {
            let _ = Process::new("kill")
                .arg("-9")
                .arg(self.pid.to_string())
                .status();
        }
        for f in invariants::check_user_db(&self.data.join("user.db"), &self.acked) {
            self.findings.push((steps_run, f));
        }
        for f in invariants::check_crash_files(&invariants::list_files(&self.data)) {
            self.findings.push((steps_run, f));
        }
        if let Ok(text) = std::fs::read_to_string(&self.log) {
            for f in invariants::check_log(&text) {
                self.findings.push((steps_run, f));
            }
        }
    }
}

/// True while process `pid` exists (`kill -0`).
fn alive(pid: u32) -> bool {
    Process::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .status()
        .is_ok_and(|s| s.success())
}

fn command_name(cmd: &Wire) -> &'static str {
    match cmd {
        Wire::Ping => "ping",
        Wire::State { .. } => "state",
        Wire::Dispatch { .. } => "dispatch",
        Wire::Click { .. } => "click",
        Wire::Type { .. } => "type",
        Wire::Key { .. } => "key",
        Wire::Scroll { .. } => "scroll",
        Wire::Tree => "tree",
        Wire::Find { .. } => "find",
        Wire::WaitFor { .. } => "wait_for",
        Wire::Assert { .. } => "assert",
        Wire::Screenshot { .. } => "screenshot",
        Wire::Resize { .. } => "resize",
        Wire::Quit => "quit",
    }
}

/// Seed for episode `n` of a run: distinct per episode, reproducible from `seed`.
pub fn episode_seed(seed: u64, n: usize) -> u64 {
    seed.wrapping_mul(1_000_003).wrapping_add(n as u64)
}

/// Runs episodes until the time budget ends. Each invariant gets one shrunk,
/// saved regression. `progress` receives one line per event for the CLI to print.
/// `cfg.run_dir` must already be the run's output directory named `run_id`.
pub fn run_qa(
    cfg: &QaConfig,
    run_id: &str,
    minutes: u64,
    seed: u64,
    progress: &mut dyn FnMut(String),
) -> Result<QaReport> {
    let started = now_unix();
    let date = report::date_stamp(started);
    let deadline = Instant::now() + Duration::from_secs(minutes.saturating_mul(60));
    let mut violations: Vec<ViolationRecord> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut episodes = 0usize;
    let mut total_steps = 0usize;

    loop {
        let ep_seed = episode_seed(seed, episodes);
        let steps = gen::generate(&mut Rng::new(ep_seed), &cfg.corpus, cfg.episode_len);
        let name = format!("ep{episodes:03}");
        let result = run_episode(cfg, &name, &steps, false)?;
        episodes += 1;
        total_steps += result.steps_run;
        progress(format!(
            "episode {name} (seed {ep_seed}): {} steps, {} finding(s)",
            result.steps_run,
            result.findings.len()
        ));

        for (step, finding) in result.findings {
            if seen.insert(finding.invariant.clone()) {
                let record = shrink_and_save(
                    cfg,
                    &steps,
                    &name,
                    ep_seed,
                    step,
                    &finding,
                    &date,
                    result.screenshot.as_deref(),
                    progress,
                )?;
                violations.push(record);
            }
        }
        if Instant::now() >= deadline {
            break;
        }
    }

    Ok(QaReport {
        run_id: run_id.to_string(),
        seed,
        minutes,
        app: cfg.app.display().to_string(),
        content_dir: cfg.content_dir.display().to_string(),
        started_unix: started,
        finished_unix: now_unix(),
        episodes,
        steps: total_steps,
        notes: vec![
            "headless fallback (egui_kittest) not run: it needs metanoia-desktop internals".into(),
            "scenario files drop kill steps (the scenario format cannot kill the app)".into(),
        ],
        violations,
    })
}

/// Shrinks the failing prefix of an episode, re-runs the result once for a screenshot
/// and a reproduction check, and saves the regression scenario.
#[allow(clippy::too_many_arguments)]
fn shrink_and_save(
    cfg: &QaConfig,
    steps: &[QaStep],
    episode: &str,
    seed: u64,
    step: usize,
    finding: &Finding,
    date: &str,
    episode_shot: Option<&Path>,
    progress: &mut dyn FnMut(String),
) -> Result<ViolationRecord> {
    let invariant = finding.invariant.clone();
    // The screenshot from the original episode shows the failure as it first happened.
    // Copy it now: later shrink runs reuse the same directories.
    let shot = match episode_shot {
        Some(src) => {
            let dir = cfg.run_dir.join("violations");
            std::fs::create_dir_all(&dir).map_err(|source| HarnessError::Io {
                path: dir.clone(),
                source,
            })?;
            let dst = dir.join(format!("{invariant}-{seed}.png"));
            std::fs::copy(src, &dst).map_err(|source| HarnessError::Io {
                path: dst.clone(),
                source,
            })?;
            Some(dst)
        }
        None => None,
    };
    let prefix: Vec<QaStep> = steps[..step.min(steps.len())].to_vec();
    if invariant == invariants::LAUNCH || prefix.is_empty() {
        // The failure does not depend on the steps, so there is nothing to shrink or replay.
        progress(format!(
            "VIOLATION {invariant}: {} (no scenario: no steps involved)",
            finding.detail
        ));
        return Ok(ViolationRecord {
            invariant,
            detail: finding.detail.clone(),
            episode: episode.to_string(),
            seed,
            step,
            original_steps: prefix.len(),
            shrunk_steps: 0,
            shrink_tries: 0,
            reproduced: true,
            scenario: None,
            dropped_steps: 0,
            screenshot: shot,
            replay: Vec::new(),
        });
    }
    progress(format!(
        "VIOLATION {invariant}: {} (shrinking {} steps)",
        finding.detail,
        prefix.len()
    ));
    let mut shrink_err: Option<HarnessError> = None;
    let mut calls = 0usize;
    let shrunk = shrink(
        prefix.clone(),
        |candidate| {
            calls += 1;
            match run_episode(cfg, "shrink", candidate, true) {
                Ok(r) => r.findings.iter().any(|(_, f)| f.invariant == invariant),
                Err(e) => {
                    shrink_err = Some(e);
                    false
                }
            }
        },
        super::shrink::tries_for(prefix.len(), cfg.shrink_tries),
    );
    if let Some(e) = shrink_err {
        return Err(e);
    }
    let last = run_episode(cfg, "final", &shrunk, true)?;
    let reproduced = last.findings.iter().any(|(_, f)| f.invariant == invariant);
    let (scenario_value, dropped) = report::scenario_json(
        &format!("regressions_{}_{seed}", invariant.replace('-', "_")),
        DEFAULT_WINDOW,
        &shrunk,
        json!({
            "invariant": invariant,
            "seed": seed,
            "episode": episode,
            "detail": finding.detail,
            "reproduced": reproduced,
        }),
    );
    let path =
        report::save_regression(&cfg.scenarios_dir, date, &invariant, seed, &scenario_value)?;
    progress(format!(
        "  shrunk {} -> {} steps in {calls} tries; reproduced={reproduced}; saved {}",
        prefix.len(),
        shrunk.len(),
        path.display()
    ));
    Ok(ViolationRecord {
        invariant,
        detail: finding.detail.clone(),
        episode: episode.to_string(),
        seed,
        step,
        original_steps: prefix.len(),
        shrunk_steps: shrunk.len(),
        shrink_tries: calls,
        reproduced,
        scenario: Some(path),
        dropped_steps: dropped,
        screenshot: shot,
        replay: shrunk,
    })
}

/// Per-run output directory: `rust/target/mh/qa/<run_id>`.
pub fn run_dir(rust_root: &Path, run_id: &str) -> PathBuf {
    rust_root.join("target/mh/qa").join(run_id)
}

/// Run id: `<date>-seed<seed>-<unix time>`.
pub fn new_run_id(seed: u64) -> String {
    let now = now_unix();
    format!("{}-seed{seed}-{now}", report::date_stamp(now))
}
