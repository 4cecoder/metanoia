//! `DesktopApp`: owns the runtime and renders `State`. Every interaction is an `Action`.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{CentralPanel, Context, Frame, Key, LayerId, Modifiers, Rect, Ui};
use metanoia_glass::{Glass, GlassConfig, Quality};
use metanoia_runtime::Runtime;
use metanoia_state::{
    Action, GlassQuality, Job, Passage, SettingsPatch, State, Tab, WindowGeometry,
    CHAPTER_READ_AFTER_MS,
};
use metanoia_ui::tokens::{radius, space};
use metanoia_ui::{glass_panel_at, Depth};

use crate::catalog::Catalog;
#[cfg(unix)]
use crate::control::ControlState;
use crate::glass::GlassPanels;
use crate::telemetry_log;
use crate::theme;
use crate::tts::{DesktopAudioSink, VoiceCatalog};
use crate::ui_registry::{self, UiNode};
use crate::views::{self, TABS};
use crate::voice_capture::VoiceCaptureState;

/// Seconds between `Tick` actions (read-time clock and stats refresh).
const TICK: Duration = Duration::from_secs(1);

pub struct DesktopApp {
    runtime: Runtime,
    catalog: Catalog,
    voices: VoiceCatalog,
    voice_capture: VoiceCaptureState,
    audio_sink: Option<Arc<DesktopAudioSink>>,
    /// When the voices file was last checked for changes.
    last_voice_check: Option<Instant>,
    /// wgpu state from eframe. `None` when the renderer is not wgpu; the UI then paints frosted fallbacks.
    render_state: Option<eframe::egui_wgpu::RenderState>,
    glass: Option<Glass>,
    /// Quality and reduce-motion the current `glass` was built with.
    glass_key: Option<(GlassQuality, bool)>,
    glass_error: Option<String>,
    last_tick: Option<Instant>,
    /// Last time the window geometry was written to settings (throttle).
    last_window_save: Option<Instant>,
    /// Last local-clock check for the daily reminder.
    last_reminder_poll: Option<Instant>,
    /// Last backup poll when no chapter is loaded (backups must not wait for the reader).
    last_backup_poll: Option<Instant>,
    /// Frames drawn so far (control protocol `frame`).
    frame: u64,
    /// Y range of the header pill last frame; the macOS traffic lights centre on it.
    title_bar_y: egui::Rangef,
    /// Labelled widgets drawn in the last frame.
    ui_nodes: Vec<UiNode>,
    /// Local telemetry journal behind the Voice tab's log panel (none in tests unless attached).
    telemetry: Option<metanoia_telemetry::Telemetry>,
    /// Last passage and narration status written to telemetry, so only changes are logged.
    logged_passage: Option<(String, u16)>,
    logged_tts: Option<String>,
    /// Background auto-updater (none in tests and unmanaged installs).
    updater: Option<Arc<metanoia_update::updater::Handle>>,
    /// Set for the session after an update just completed ("Updated to ...").
    updated_to: Option<String>,
    launch_confirmed: bool,
    #[cfg(unix)]
    pub(crate) control: ControlState,
}

impl std::fmt::Debug for DesktopApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopApp")
            .field("runtime", &self.runtime)
            .field("catalog", &self.catalog)
            .field("glass", &self.glass.is_some())
            .field("glass_error", &self.glass_error)
            .finish_non_exhaustive()
    }
}

impl DesktopApp {
    /// Wires the runtime waker to `ctx` and opens the initial passage. The state default
    /// (Genesis 1, Greek Bible) is used when the catalog has that witness and book;
    /// otherwise the primary witness setting and the first book are used.
    pub fn new(mut runtime: Runtime, catalog: Catalog, ctx: &Context) -> Self {
        let waker = ctx.clone();
        runtime.set_waker(move || waker.request_repaint());
        let mut passage = runtime.state().passage.clone();
        if !catalog.knows_witness(&passage.version) {
            passage.version = runtime.state().settings.primary_witness.clone();
        }
        if catalog.chapter_count(&passage.book).is_none() {
            passage.book = catalog.book_names().first().cloned().unwrap_or_default();
            passage.chapter = 1;
        }
        // A chosen default book is opened on launch, instead of the saved passage.
        let settings = runtime.state().settings.clone();
        if !settings.default_book.is_empty()
            && catalog.chapter_count(&settings.default_book).is_some()
        {
            passage = Passage::new(&passage.version, &settings.default_book, 1, None);
        }
        runtime.dispatch(Action::Navigate { passage });
        if settings.show_interlinear_default && !runtime.state().inspector_open {
            runtime.dispatch(Action::ToggleInspector);
        }
        Self {
            runtime,
            catalog,
            voices: VoiceCatalog::default(),
            voice_capture: VoiceCaptureState::new(&crate::paths::default_data_dir()),
            audio_sink: None,
            last_voice_check: None,
            render_state: None,
            glass: None,
            glass_key: None,
            glass_error: None,
            last_tick: None,
            last_window_save: None,
            last_reminder_poll: None,
            last_backup_poll: None,
            frame: 0,
            title_bar_y: egui::Rangef::new(0.0, 0.0),
            ui_nodes: Vec::new(),
            telemetry: None,
            logged_passage: None,
            logged_tts: None,
            updater: None,
            updated_to: None,
            launch_confirmed: false,
            #[cfg(unix)]
            control: ControlState::default(),
        }
    }

    /// Attaches the silent auto-updater. Its first frame confirms a freshly installed version.
    pub fn attach_updater(&mut self, handle: Arc<metanoia_update::updater::Handle>) {
        self.updater = Some(handle);
    }

    /// Per-frame updater glue: publish status for Settings, serve its requests.
    fn pump_updater(&mut self, ctx: &Context) {
        let Some(handle) = self.updater.clone() else {
            return;
        };
        crate::updater_ui::publish(
            ctx,
            crate::updater_ui::View {
                managed: handle.managed(),
                auto: handle.auto(),
                status: handle.status(),
            },
        );
        if crate::updater_ui::handle_requests(ctx, &handle, &mut self.updated_to) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Poll the worker's progress at a relaxed pace; no repaint storm while idle.
        ctx.request_repaint_after(Duration::from_secs(30));
    }

    /// Attaches the telemetry journal that the Voice tab's log panel reads and writes.
    /// One journal feeds both the log panel and the control server's inspect commands.
    pub fn attach_telemetry(&mut self, telemetry: metanoia_telemetry::Telemetry) {
        // The control server (and its inspect commands) is Unix-only.
        #[cfg(unix)]
        self.attach_control_telemetry(telemetry.clone());
        self.telemetry = Some(telemetry);
    }

    /// Labelled widgets drawn in the last frame, in draw order.
    /// Y range of the header pill from the last frame (what the macOS traffic lights centre on).
    pub fn title_bar_y(&self) -> egui::Rangef {
        self.title_bar_y
    }

    pub fn ui_nodes(&self) -> &[UiNode] {
        &self.ui_nodes
    }

    /// Frames drawn so far.
    pub fn frame_number(&self) -> u64 {
        self.frame
    }

    /// Gives the app the wgpu render state. The glass background is built from it on the first frame.
    pub fn attach_render_state(&mut self, render_state: Option<eframe::egui_wgpu::RenderState>) {
        self.render_state = render_state;
        self.glass_key = None;
    }

    /// Attaches the voice catalog and desktop TTS worker sink for the Voice tab.
    pub fn attach_voice(&mut self, voices: VoiceCatalog, sink: Arc<DesktopAudioSink>) {
        self.voices = voices;
        self.audio_sink = Some(sink);
        self.sync_remote_server();
    }

    /// Syncs the configured remote Home GPU / Tailnet TTS server URL to `audio_sink`.
    fn sync_remote_server(&self) {
        if let Some(sink) = &self.audio_sink {
            let settings = &self.runtime.state().settings;
            sink.set_custom_model_dir(&settings.custom_model_dir);
            let url = if settings.remote_server_enabled
                && !settings.remote_server_url.trim().is_empty()
            {
                Some(settings.remote_server_url.clone())
            } else {
                None
            };
            sink.set_remote_server(url);
        }
    }

    /// Configures the directory where voice capture caches clips and saves cloned WAVs.
    pub fn set_voice_data_dir(&mut self, data_dir: &std::path::Path) {
        self.voice_capture.set_data_dir(data_dir);
    }

    /// Picks up voice clones added while the app runs (checked about once a second).
    fn refresh_voices(&mut self) {
        let due = self
            .last_voice_check
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if !due {
            return;
        }
        self.last_voice_check = Some(Instant::now());
        if self.voices.reload_if_changed() {
            if let Some(sink) = &self.audio_sink {
                sink.seed_clones(&self.voices);
            }
        }
    }

    /// Accesses the voice catalog (built-in narrators + user clones).
    pub fn voices(&self) -> &VoiceCatalog {
        &self.voices
    }

    /// Mutable voice catalog (tests register clones directly).
    pub fn voices_mut(&mut self) -> &mut VoiceCatalog {
        &mut self.voices
    }

    /// Mutable access to voice capture state (waveform clip editor, import/grab, mic).
    pub fn voice_capture_mut(&mut self) -> &mut VoiceCaptureState {
        &mut self.voice_capture
    }

    /// Read-only access to voice capture state.
    pub fn voice_capture(&self) -> &VoiceCaptureState {
        &self.voice_capture
    }

    /// Applies completed background results and sends the clock tick. Runs once per frame before `show`.
    pub fn logic(&mut self) {
        self.runtime.poll();
        self.voice_capture.poll();
        self.prefetch_when_idle();
        self.poll_reminder_and_backup();
        let state = self.runtime.state();
        if let Some(sink) = &self.audio_sink {
            sink.set_pitch(state.settings.speech_pitch);
            sink.set_custom_model_dir(&state.settings.custom_model_dir);
            let url = if state.settings.remote_server_enabled
                && !state.settings.remote_server_url.trim().is_empty()
            {
                Some(state.settings.remote_server_url.clone())
            } else {
                None
            };
            sink.set_remote_server(url);
        }
        if let Some(telemetry) = &self.telemetry {
            let passage = (state.passage.book.clone(), state.passage.chapter);
            if self.logged_passage.as_ref() != Some(&passage) {
                telemetry_log::record_passage(telemetry, &passage.0, passage.1);
                self.logged_passage = Some(passage);
            }
            let status = format!("{:?}", state.tts.status).to_lowercase();
            if self.logged_tts.as_deref() != Some(status.as_str()) {
                telemetry_log::record_tts_status(telemetry, &status);
                self.logged_tts = Some(status);
            }
        }
        if !state.reading.recorded && matches!(state.chapter, Job::Ready(_)) {
            let now_ms = now_millis();
            let ready_to_record = state
                .reading
                .started_ms
                .is_some_and(|start| now_ms.saturating_sub(start) >= CHAPTER_READ_AFTER_MS);
            let due = state.reading.started_ms.is_none()
                || ready_to_record
                || self.last_tick.is_none_or(|t| t.elapsed() >= TICK);
            if due {
                self.last_tick = Some(Instant::now());
                self.dispatch(Action::Tick { now_ms });
            }
        }
    }

    /// Feeds the local clock to the daily reminder, and ticks the reducer so a due backup starts
    /// even when no chapter is loaded. Both are cheap and skipped when their feature is off.
    fn poll_reminder_and_backup(&mut self) {
        let settings = self.runtime.state().settings.clone();
        if settings.daily_reminder_enabled
            && self
                .last_reminder_poll
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.last_reminder_poll = Some(Instant::now());
            let now = jiff::Zoned::now();
            let local_minute =
                u16::try_from(i32::from(now.hour()) * 60 + i32::from(now.minute())).unwrap_or(0);
            // Local day number: any value that changes exactly at local midnight works.
            let local_secs = now.timestamp().as_second() + i64::from(now.offset().seconds());
            let local_day = local_secs.div_euclid(86_400);
            self.dispatch(Action::ReminderCheck {
                local_minute,
                local_day,
            });
        }
        let backups_on =
            !settings.backup_dir.trim().is_empty() && settings.backup_interval_days > 0;
        if backups_on
            && self
                .last_backup_poll
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.last_backup_poll = Some(Instant::now());
            self.dispatch(Action::Tick {
                now_ms: now_millis(),
            });
        }
    }

    /// Writes the window geometry to settings when it changed, at most once a second.
    fn persist_window(&mut self, ctx: &Context) {
        let Some(rect) = ctx.input(|i| i.viewport().inner_rect) else {
            return;
        };
        let geometry = WindowGeometry {
            x: rect.min.x,
            y: rect.min.y,
            width: rect.width(),
            height: rect.height(),
        };
        if self.runtime.state().settings.window == Some(geometry) {
            return;
        }
        let wait = self
            .last_window_save
            .map(|t| Duration::from_secs(1).saturating_sub(t.elapsed()));
        match wait {
            Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
            _ => {
                self.last_window_save = Some(Instant::now());
                self.dispatch(Action::UpdateSettings {
                    patch: SettingsPatch {
                        window: Some(geometry),
                        ..Default::default()
                    },
                });
            }
        }
    }

    /// Warms the cache with the neighbours of a loaded chapter once nothing else is loading.
    fn prefetch_when_idle(&mut self) {
        if !self.runtime.is_idle() {
            return;
        }
        let state = self.runtime.state();
        if !matches!(state.chapter, Job::Ready(_)) {
            return;
        }
        let p = &state.passage;
        let key = (
            Passage::new(&p.version, &p.book, p.chapter, None),
            state.settings.parallel,
        );
        if state.reader.prefetched.as_ref() != Some(&key) {
            self.runtime.dispatch(Action::PrefetchNeighbours);
        }
    }

    /// Sends an action through the runtime. The only way the UI changes state.
    pub fn dispatch(&mut self, action: Action) {
        let sync_remote = matches!(
            action,
            Action::SetRemoteServer { .. } | Action::UpdateSettings { .. }
        );
        self.runtime.dispatch(action);
        if sync_remote {
            self.sync_remote_server();
        }
    }

    pub fn state(&self) -> &State {
        self.runtime.state()
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The glass background, when the GPU backend could build it.
    pub fn glass(&self) -> Option<&Glass> {
        self.glass.as_ref()
    }

    /// Why the glass background is not drawing, if it failed to start.
    pub fn glass_error(&self) -> Option<&str> {
        self.glass_error.as_deref()
    }

    /// Blocks up to `timeout` until no runtime work is in flight, then applies results.
    pub fn wait_idle(&mut self, timeout: Duration) -> bool {
        let idle = self.runtime.run_until_idle(timeout);
        self.runtime.poll();
        idle
    }

    /// Rebuilds the glass when its quality or reduce-motion setting changed.
    fn sync_glass(&mut self) {
        let settings = &self.runtime.state().settings;
        let key = (settings.glass_quality, settings.reduce_motion);
        if self.glass_key == Some(key) {
            return;
        }
        self.glass_key = Some(key);
        let Some(render_state) = self.render_state.as_ref() else {
            self.glass = None;
            return;
        };
        let quality = match key.0 {
            GlassQuality::Off => Quality::Off,
            GlassQuality::Static => Quality::Static,
            GlassQuality::Fluid => Quality::Fluid,
        };
        let cfg = GlassConfig {
            quality,
            reduce_motion: key.1,
            ..GlassConfig::default()
        };
        match Glass::new(render_state, cfg) {
            Ok(glass) => {
                self.glass = Some(glass);
                self.glass_error = None;
            }
            Err(err) => {
                self.glass = None;
                self.glass_error = Some(err.to_string());
            }
        }
    }

    /// Renders the whole window. Collects the user's actions, then dispatches them.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.frame += 1;
        ui_registry::begin_frame();
        self.sync_glass();
        self.refresh_voices();
        let settings = self.runtime.state().settings.clone();
        theme::apply(&ctx, &settings);
        self.persist_window(&ctx);
        if let Some(delay) = next_tick_delay(self.runtime.state(), now_millis()) {
            ctx.request_repaint_after(delay);
        }
        if let Some(glass) = self.glass.as_mut() {
            glass.begin_frame(&ctx);
        } else {
            // Frosted fallback fill. Painted before the views: the background layer is drawn in
            // insertion order, so a fill added after them would cover the whole window.
            let fill = theme::palette(&settings).bg_deep;
            ctx.layer_painter(LayerId::background())
                .rect_filled(ctx.content_rect(), 0.0, fill);
        }

        let mut actions: Vec<Action> = Vec::new();
        let mut inspector_divider: Option<f32> = None;
        {
            let state = self.runtime.state();
            keyboard(&ctx, state, &self.catalog, &mut actions);
            let mut sink = GlassPanels {
                glass: self.glass.as_mut(),
            };
            views::top_bar::update_banner(ui, state, &mut actions);
            if let Some(h) = &self.updater {
                crate::updater_ui::strip(ui, &h.status(), self.updated_to.as_deref());
            }
            self.title_bar_y =
                views::top_bar::show(ui, state, &self.catalog, &mut sink, &mut actions);
            views::rail::show(ui, state, &mut sink, &mut actions);
            if views::inspector_width(
                ctx.content_rect().width(),
                state.inspector_open,
                !state.selection.is_empty(),
            )
            .is_some()
            {
                inspector_divider = views::inspector::show(ui, state, &mut sink, &mut actions);
            }
            central(
                ui,
                state,
                &self.catalog,
                &mut self.voices,
                &mut self.voice_capture,
                self.audio_sink.as_deref(),
                self.telemetry.as_ref(),
                self.runtime.last_error(),
                &self.runtime.paths().user_db,
                &mut sink,
                &mut actions,
            );
            views::top_bar::source_card(&ctx, state, &self.catalog);
            views::top_bar::books_popover(&ctx, state, &self.catalog, &mut actions);
        }
        self.ui_nodes = ui_registry::end_frame();
        if let Some(fraction) = inspector_divider {
            // The grip was released: persist the new divider position.
            actions.push(Action::UpdateSettings {
                patch: SettingsPatch {
                    divider_fraction: Some(fraction),
                    ..Default::default()
                },
            });
        }
        for action in actions {
            self.dispatch(action);
        }
        if let Some(text) = self.runtime.take_clipboard() {
            // Through egui, so eframe writes the OS clipboard and tests can observe it.
            ctx.copy_text(text);
        }

        if let Some(glass) = self.glass.as_mut() {
            glass.paint_background(&ctx);
        }
    }
}

/// Reader keyboard shortcuts. Typing in a field suppresses the plain-key ones.
fn keyboard(ctx: &Context, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
        views::top_bar::open_search(ctx);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L)) {
        ctx.memory_mut(|m| m.request_focus(views::top_bar::go_to_id()));
    }
    let number_keys = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
    ];
    for (key, (tab, _, _)) in number_keys.into_iter().zip(TABS) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
            actions.push(Action::SwitchTab { tab });
        }
    }
    if !ctx.egui_wants_keyboard_input() {
        reader_keys(ctx, state, catalog, actions);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if views::top_bar::books_open(ctx) {
            views::top_bar::close_books(ctx);
        } else if state.inspector_open {
            actions.push(Action::ToggleInspector);
        } else if state.search_open {
            actions.push(Action::CloseSearch);
        }
    }
}

/// Chapter, book and verse keys, active when no text field has focus.
///
/// `←`/`→` previous/next chapter, `Cmd/Ctrl+↑`/`↓` previous/next book, `J`/`K` next/previous
/// verse, `Home`/`End` first/last verse, and `/` focuses the "Go to" box.
fn reader_keys(ctx: &Context, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
        actions.push(Action::PrevChapter);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
        actions.push(Action::NextChapter);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::ArrowUp)) {
        push_neighbour_book(state, catalog, -1, actions);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::ArrowDown)) {
        push_neighbour_book(state, catalog, 1, actions);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::J)) {
        actions.push(Action::MoveVerse { delta: 1 });
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::K)) {
        actions.push(Action::MoveVerse { delta: -1 });
    }
    let edge = if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Home)) {
        Some(false)
    } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::End)) {
        Some(true)
    } else {
        None
    };
    if let (Some(last), Job::Ready(verses)) = (edge, &state.chapter) {
        let verse = if last { verses.last() } else { verses.first() };
        if let Some(verse) = verse {
            actions.push(Action::OpenVerse {
                passage: Passage::new(
                    &state.passage.version,
                    &state.passage.book,
                    state.passage.chapter,
                    Some(verse.number),
                ),
                verse: verse.number,
            });
        }
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Slash)) {
        ctx.memory_mut(|m| m.request_focus(views::top_bar::go_to_id()));
    }
}

/// Navigates to the first chapter of the book `delta` places away in Orthodox order.
fn push_neighbour_book(state: &State, catalog: &Catalog, delta: i32, actions: &mut Vec<Action>) {
    let order = catalog.book_names();
    if let Some(book) = crate::navigation::neighbour_book(&order, &state.passage.book, delta) {
        actions.push(Action::Navigate {
            passage: Passage::new(&state.passage.version, &book, 1, None),
        });
    }
}

/// The central glass card: the reading column on the Reader tab, the other tabs' content otherwise.
#[allow(clippy::too_many_arguments)]
fn central(
    ui: &mut Ui,
    state: &State,
    catalog: &Catalog,
    voices: &mut VoiceCatalog,
    voice_capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
    telemetry: Option<&metanoia_telemetry::Telemetry>,
    last_error: Option<&str>,
    user_db: &std::path::Path,
    sink: &mut GlassPanels<'_>,
    actions: &mut Vec<Action>,
) {
    CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
        // Every panel sits 8 px inside its edge, so neighbouring panels are 16 px apart.
        let area = ui.max_rect().shrink(space::SM);
        // Professional full-width studio status bar docked along the bottom edge.
        let bar_h = 30.0;
        let bar = Rect::from_min_max(
            egui::pos2(area.min.x, area.max.y - bar_h),
            egui::pos2(area.max.x, area.max.y),
        );
        views::status::show(ui, bar, state, last_error, sink);
        views::context_menu::attach_status_bar_menu(ui, bar, state, actions);
        let rect = Rect::from_min_max(area.min, egui::pos2(area.max.x, area.max.y - bar_h - 10.0));
        glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z3, |ui| {
            views::context_menu::attach_page_context_menu(ui, ui.max_rect(), state, actions);
            match state.active_tab {
                Tab::Reader => views::reader::content(ui, state, actions),
                Tab::Search => views::search::content(ui, state, actions),
                Tab::Study => views::study::content(ui, state, actions, user_db),
                Tab::Notes => views::notes::content(ui, state, actions),
                Tab::Library => views::library::content(ui, state, actions),
                Tab::Voice => views::voice::content(
                    ui,
                    state,
                    voices,
                    voice_capture,
                    audio_sink,
                    telemetry,
                    actions,
                ),
                // Stats and Settings have no scroll area of their own; without one they spill under
                // the status pill on short windows (QA 2026-11-29, 520x360).
                Tab::Stats => scrolling(ui, "stats", |ui| {
                    views::stats::content(ui, state, actions, user_db)
                }),
                Tab::Settings => scrolling(ui, "settings", |ui| {
                    views::settings::content(ui, state, catalog, actions);
                }),
            }
        });
    });
}

/// Vertical scroll area filling the card, for tabs that lay out top-down without their own.
fn scrolling(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, add);
}

/// Delay until the next reading-timer repaint, or `None` when idle (so the app uses 0% CPU).
pub fn next_tick_delay(state: &State, now_ms: i64) -> Option<Duration> {
    if state.reading.recorded || !matches!(state.chapter, Job::Ready(_)) {
        return None;
    }
    match state.reading.started_ms {
        None => Some(TICK),
        Some(start) => {
            let elapsed = now_ms.saturating_sub(start).max(0);
            let remaining = CHAPTER_READ_AFTER_MS.saturating_sub(elapsed).max(10);
            Some(Duration::from_millis(
                u64::try_from(remaining).unwrap_or(10),
            ))
        }
    }
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

impl eframe::App for DesktopApp {
    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.logic();
        #[cfg(unix)]
        self.pump_control(ctx);
    }

    fn on_exit(&mut self) {
        // Quit is the quiet moment to install a staged update.
        if let Some(h) = &self.updater {
            h.apply_on_quit();
        }
    }

    #[cfg(unix)]
    fn raw_input_hook(&mut self, _ctx: &Context, raw_input: &mut egui::RawInput) {
        self.apply_control_input(raw_input);
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.pump_updater(ui.ctx());
        self.show(ui);
        if !self.launch_confirmed {
            self.launch_confirmed = true;
            if let Some(h) = &self.updater {
                self.updated_to = h.confirm_launch();
            }
        }
        // Native macOS lights: centre them on the header pill (AppKit resets them on layout, so
        // every frame). No-op elsewhere.
        frame.set_traffic_lights_position(
            ui.ctx(),
            self.title_bar_y,
            views::top_bar::TRAFFIC_LIGHTS_LEFT,
        );
    }
}
