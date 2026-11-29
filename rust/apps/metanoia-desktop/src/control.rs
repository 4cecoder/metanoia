//! App-control target: maps the control protocol onto the running desktop window.
//!
//! Commands run inside `DesktopApp::logic`, on the UI thread. Pointer and key commands
//! are queued as one batch of input events per UI frame and injected through
//! `eframe::App::raw_input_hook`, so egui sees them exactly like real input. A click
//! takes three frames (move, press, release) so hover is established before the press.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Context, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2,
    RawInput, ScreenshotCallback, TouchPhase, Vec2, ViewportCommand,
};
use metanoia_control::{ControlServer, ControlTarget};
use metanoia_protocol::control::TreeNode;
use metanoia_state::Action;
use metanoia_telemetry::{Telemetry, INSPECT_COMMANDS};
use serde_json::{json, Value};

use crate::app::DesktopApp;
use crate::ui_registry::UiNode;

/// Time the control server may spend on commands per UI frame.
pub const PUMP_BUDGET: Duration = Duration::from_millis(8);
/// While a control server is attached, the window repaints this often so commands are served.
const CONTROL_REPAINT: Duration = Duration::from_millis(16);

/// Control-related state held by `DesktopApp`.
#[derive(Default)]
pub struct ControlState {
    /// Input batches still to inject, one per frame.
    pub input: VecDeque<Vec<Event>>,
    /// Errors from screenshot writes on the render thread.
    pub screenshot_errors: Arc<Mutex<Vec<String>>>,
    pub server: Option<ControlServer>,
    /// Local telemetry journal and ring; answers the inspection commands. `None` if it failed to start.
    pub telemetry: Option<Telemetry>,
}

impl std::fmt::Debug for ControlState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlState")
            .field("server", &self.server.is_some())
            .field("queued_batches", &self.input.len())
            .finish_non_exhaustive()
    }
}

impl DesktopApp {
    /// Serves the app-control protocol on `server` from now on.
    pub fn attach_control(&mut self, server: ControlServer) {
        self.control.server = Some(server);
    }

    /// Gives the control server's inspect commands (events, logs, crashes) the journal.
    pub(crate) fn attach_control_telemetry(&mut self, telemetry: Telemetry) {
        self.control.telemetry = Some(telemetry);
    }

    /// Moves the next queued input batch into `raw`. Called from `raw_input_hook`.
    pub fn apply_control_input(&mut self, raw: &mut RawInput) {
        if let Some(batch) = self.control.input.pop_front() {
            raw.events.extend(batch);
        }
    }

    /// Runs queued control commands. Called once per frame from `logic`.
    pub(crate) fn pump_control(&mut self, ctx: &Context) {
        let Some(mut server) = self.control.server.take() else {
            return;
        };
        {
            let mut target = DesktopControl::new(self, ctx);
            server.pump(&mut target, PUMP_BUDGET);
        }
        if server.should_quit() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.control.server = Some(server);
        // Keeps the UI running while the window is occluded or minimized (for example on a
        // locked screen), so commands are still served. The request holds for one frame.
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint_after(CONTROL_REPAINT);
        if !self.control.input.is_empty() {
            ctx.request_repaint();
        }
    }
}

/// The running app seen through the control protocol.
#[derive(Debug)]
pub struct DesktopControl<'a> {
    app: &'a mut DesktopApp,
    ctx: &'a Context,
}

impl<'a> DesktopControl<'a> {
    pub fn new(app: &'a mut DesktopApp, ctx: &'a Context) -> Self {
        Self { app, ctx }
    }

    fn find(&self, label: &str) -> Result<&UiNode, String> {
        let nodes = self.app.ui_nodes();
        let node = nodes
            .iter()
            .find(|n| n.label == label)
            .or_else(|| {
                let needle = label.to_lowercase();
                nodes
                    .iter()
                    .find(|n| n.label.to_lowercase().contains(&needle))
            })
            .ok_or_else(|| format!("no widget labelled `{label}`"))?;
        if !node.enabled {
            return Err(format!("widget `{label}` is disabled"));
        }
        Ok(node)
    }

    fn queue(&mut self, batches: impl IntoIterator<Item = Vec<Event>>) {
        self.app.control.input.extend(batches);
        self.ctx.request_repaint();
    }

    fn click_batches(pos: Pos2) -> Vec<Vec<Event>> {
        vec![
            vec![Event::PointerMoved(pos)],
            vec![press(pos, true, Modifiers::NONE)],
            vec![press(pos, false, Modifiers::NONE)],
        ]
    }
}

fn press(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// Parses `"cmd"`, `"ctrl"`, `"shift"`, `"alt"` (case-insensitive) into egui modifiers.
pub fn parse_modifiers(names: &[String]) -> Result<Modifiers, String> {
    let mut m = Modifiers::NONE;
    for name in names {
        match name.to_lowercase().as_str() {
            "cmd" | "command" | "meta" => m.command = true,
            "ctrl" | "control" => m.ctrl = true,
            "shift" => m.shift = true,
            "alt" | "option" => m.alt = true,
            other => return Err(format!("unknown modifier `{other}`")),
        }
    }
    Ok(m)
}

fn save_png(image: &egui::ColorImage, path: &Path) -> Result<(), String> {
    let [w, h] = image.size;
    let (w, h) = (
        u32::try_from(w).map_err(|e| e.to_string())?,
        u32::try_from(h).map_err(|e| e.to_string())?,
    );
    let rgba = image::RgbaImage::from_raw(w, h, image.as_raw().to_vec())
        .ok_or_else(|| "screenshot buffer has the wrong size".to_string())?;
    rgba.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| format!("write {}: {e}", path.display()))
}

impl ControlTarget for DesktopControl<'_> {
    fn state_json(&self) -> Value {
        serde_json::to_value(self.app.state()).unwrap_or(Value::Null)
    }

    fn dispatch_json(&mut self, action: Value) -> Result<(), String> {
        let action: Action =
            serde_json::from_value(action).map_err(|e| format!("bad action: {e}"))?;
        self.app.dispatch(action);
        Ok(())
    }

    fn tree(&self) -> Vec<TreeNode> {
        self.app
            .ui_nodes()
            .iter()
            .enumerate()
            .map(|(i, n)| TreeNode {
                id: i as u64 + 1,
                role: n.role.clone(),
                label: Some(n.label.clone()),
                value: n.value.clone(),
                bounds: [n.rect.min.x, n.rect.min.y, n.rect.width(), n.rect.height()],
                enabled: n.enabled,
                focused: n.focused,
                children: Vec::new(),
            })
            .collect()
    }

    fn click(&mut self, label: &str) -> Result<(), String> {
        let pos = self.find(label)?.rect.center();
        self.queue(Self::click_batches(pos));
        Ok(())
    }

    fn type_text(&mut self, label: &str, text: &str) -> Result<(), String> {
        let pos = self.find(label)?.rect.center();
        let mut batches = Self::click_batches(pos);
        batches.push(vec![Event::Text(text.to_string())]);
        self.queue(batches);
        Ok(())
    }

    fn key(&mut self, key: &str, modifiers: &[String]) -> Result<(), String> {
        let key = Key::from_name(key).ok_or_else(|| format!("unknown key `{key}`"))?;
        let modifiers = parse_modifiers(modifiers)?;
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.queue([vec![event(true), event(false)]]);
        Ok(())
    }

    fn scroll(&mut self, label: Option<&str>, dy: f32) -> Result<(), String> {
        let pos = match label {
            Some(label) => self.find(label)?.rect.center(),
            None => self.ctx.content_rect().center(),
        };
        self.queue([
            vec![Event::PointerMoved(pos)],
            vec![Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: MouseWheelSource::Unknown,
            }],
        ]);
        Ok(())
    }

    fn screenshot(&mut self, path: &Path) -> Result<(), String> {
        let path = path.to_path_buf();
        let errors = Arc::clone(&self.app.control.screenshot_errors);
        let callback = ScreenshotCallback::new(move |image| {
            if let Err(err) = save_png(&image, &path) {
                if let Ok(mut list) = errors.lock() {
                    list.push(err);
                }
            }
        });
        self.ctx
            .send_viewport_cmd(ViewportCommand::Screenshot(callback));
        self.ctx.request_repaint();
        Ok(())
    }

    fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        self.ctx
            .send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(w as f32, h as f32)));
        Ok(())
    }

    fn frame(&self) -> u64 {
        self.app.frame_number()
    }

    fn extra(&mut self, cmd: &str, args: &Value) -> Option<Result<Value, String>> {
        if cmd == "screenshot_errors" {
            let errors = self
                .app
                .control
                .screenshot_errors
                .lock()
                .map(|list| list.clone())
                .unwrap_or_default();
            return Some(Ok(json!(errors)));
        }
        match &self.app.control.telemetry {
            Some(telemetry) => metanoia_telemetry::inspect(telemetry, cmd, args),
            None if INSPECT_COMMANDS.contains(&cmd) => {
                Some(Err("telemetry is not running".to_string()))
            }
            None => None,
        }
    }
}
