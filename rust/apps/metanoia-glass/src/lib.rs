//! `metanoia-glass`: a real-time liquid-glass background for the egui desktop app.
//!
//! A GPU stable-fluids solver (Stam, WGSL compute at 1/4 resolution) drives a navy background
//! with dye-tinted aurora. Glass panels sample that background through refraction, a dual
//! Kawase blur, edge chromatic aberration and a Fresnel rim.
//!
//! Integration, per frame:
//! ```text
//! glass.begin_frame(ctx);          // input, fixed-step accumulator, repaint policy
//! glass.paint_background(ctx);    // background callback (sim + composite + glass draw)
//! glass.panel(left_rail, 12.0);   // register panels; they are drawn in the paint pass
//! ```
//! Construct once with [`Glass::new`] from `frame.wgpu_render_state()`. Only one `Glass` per
//! render state is supported: it occupies the renderer's callback resources.
//!
//! The solver is described by [`sim_cpu`] (CPU reference, used by tests) and [`gpu`].

pub mod gpu;
pub mod optics;
pub mod sim_cpu;

mod render;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use egui::{LayerId, Rect};
use egui_wgpu::wgpu;
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};

use crate::render::GlassGpu;
use crate::sim_cpu::SimParams;

/// Fixed simulation timestep (1/60 s).
pub const STEP_SECS: f64 = 1.0 / 60.0;
/// Seconds without pointer motion after which non-animating glass stops repainting.
pub const IDLE_SECS: f64 = 2.0;
/// Frame interval for the idle ambient drift: slow motion looks the same at 20 fps, and the
/// whole UI no longer re-renders at the display rate (a full core on 120 Hz screens).
pub const AMBIENT_FRAME: std::time::Duration = std::time::Duration::from_millis(50);

/// When the next frame should be drawn for the glass to animate: right away while the user
/// interacts, at [`AMBIENT_FRAME`] for idle Fluid drift, and never when the window is in the
/// background or the tier is static and untouched. `None` means no repaint needed.
pub fn repaint_policy(
    quality: Quality,
    reduce_motion: bool,
    recent_input: bool,
    window_active: bool,
) -> Option<std::time::Duration> {
    if !window_active {
        return None;
    }
    match quality {
        Quality::Off => None,
        Quality::Static => recent_input.then_some(std::time::Duration::ZERO),
        Quality::Fluid if recent_input => Some(std::time::Duration::ZERO),
        Quality::Fluid if reduce_motion => None,
        Quality::Fluid => Some(AMBIENT_FRAME),
    }
}
/// Ambient drift amplitude, cells per second squared (drag keeps it bounded).
const AMBIENT_AMP: f32 = 12.0;
/// Vorticity confinement strength.
const VORTICITY: f32 = 0.3;
/// Per-step dye retention.
const DYE_DISSIPATION: f32 = 0.995;
/// Upper bound on steps per frame; excess time is dropped rather than replayed.
const MAX_STEPS: u32 = gpu::MAX_STEPS_PER_FRAME as u32;

/// Background rendering tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    /// Flat navy background, panels drawn as tinted fills with no blur.
    Off,
    /// Frosted blur and aurora, no fluid simulation.
    Static,
    /// Full fluid simulation driving refraction and dye aurora.
    #[default]
    Fluid,
}

/// Configuration fixed at [`Glass::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassConfig {
    /// Rendering tier.
    pub quality: Quality,
    /// When true, ambient drift is off and the sim pauses after [`IDLE_SECS`] without input.
    pub reduce_motion: bool,
    /// Sim grid size as a fraction of the window in each dimension (0, 1].
    pub sim_scale: f32,
    /// Pressure Jacobi iterations per step (1..=200).
    pub jacobi_iters: u32,
    /// Scale of velocity-driven and lens refraction (>= 0).
    pub refraction: f32,
    /// Blur strength in pixels of kernel offset (>= 0).
    pub blur_radius: f32,
}

impl Default for GlassConfig {
    fn default() -> Self {
        Self {
            quality: Quality::Fluid,
            reduce_motion: false,
            sim_scale: 0.25,
            jacobi_iters: 20,
            refraction: 1.0,
            blur_radius: 6.0,
        }
    }
}

impl GlassConfig {
    /// Checks ranges. Returns [`GlassError::InvalidConfig`] on the first violation.
    pub fn validate(&self) -> Result<(), GlassError> {
        if !(self.sim_scale.is_finite() && self.sim_scale > 0.0 && self.sim_scale <= 1.0) {
            return Err(GlassError::InvalidConfig("sim_scale must be in (0, 1]"));
        }
        if !(1..=200).contains(&self.jacobi_iters) {
            return Err(GlassError::InvalidConfig("jacobi_iters must be in 1..=200"));
        }
        if !(self.refraction.is_finite() && self.refraction >= 0.0) {
            return Err(GlassError::InvalidConfig(
                "refraction must be finite and >= 0",
            ));
        }
        if !(self.blur_radius.is_finite() && self.blur_radius >= 0.0) {
            return Err(GlassError::InvalidConfig(
                "blur_radius must be finite and >= 0",
            ));
        }
        Ok(())
    }
}

/// A glass panel registered for the current frame. Rects are in egui points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPanel {
    /// Panel rectangle in points.
    pub rect: Rect,
    /// Corner radius in points.
    pub radius: f32,
    /// Refraction and lens strength multiplier (1.0 is the default).
    pub strength: f32,
    /// Depth level: 0 (z1) to 3 (z4). Deeper panels tint a little more and cast longer shadows.
    pub depth: u8,
}

/// Errors from configuration and GPU setup.
#[derive(Debug, thiserror::Error)]
pub enum GlassError {
    /// A config value or size was out of range.
    #[error("invalid glass config: {0}")]
    InvalidConfig(&'static str),
    /// A GPU operation failed, with the reason.
    #[error("glass gpu error: {0}")]
    Gpu(String),
}

/// Runtime counters, read with [`Glass::stats`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GlassStats {
    /// Fixed steps encoded in the most recent frame.
    pub steps_run: u32,
    /// Fixed steps encoded since creation.
    pub total_steps: u64,
    /// True while the background needs repaints.
    pub animating: bool,
    /// Exponential moving average of CPU time spent encoding the background, in ms. This is
    /// an estimate; GPU timestamps are not used.
    pub gpu_ms: f32,
    /// Quality tier in effect.
    pub quality: Quality,
    /// Last GPU encoding error, if any.
    pub last_error: Option<String>,
}

/// Pointer sample for the splat, in points and points per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointerSample {
    pub(crate) pos: egui::Pos2,
    pub(crate) vel: egui::Vec2,
}

/// Everything the background callback needs for one frame.
#[derive(Debug, Clone)]
pub(crate) struct FrameSpec {
    pub(crate) quality: Quality,
    pub(crate) steps: u32,
    pub(crate) time: f32,
    pub(crate) params: SimParams,
    pub(crate) pointer: Option<PointerSample>,
    pub(crate) screen: Rect,
    pub(crate) refraction: f32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// egui paint callback: prepare runs the sim and blur; paint draws blit and panels.
#[derive(Debug)]
struct GlassCallback {
    spec: FrameSpec,
    panels: Arc<Mutex<Vec<GlassPanel>>>,
    stats: Arc<Mutex<GlassStats>>,
}

impl CallbackTrait for GlassCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let started = Instant::now();
        let panels = lock(&self.panels).clone();
        let result = match resources.get_mut::<GlassGpu>() {
            Some(gpu) => gpu.prepare(device, queue, encoder, screen, &self.spec, &panels),
            None => Err(GlassError::Gpu(
                "GlassGpu not registered; call Glass::new".into(),
            )),
        };
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        let mut st = lock(&self.stats);
        st.gpu_ms = if st.gpu_ms == 0.0 {
            ms
        } else {
            st.gpu_ms * 0.9 + ms * 0.1
        };
        match result {
            Ok(_) => {
                st.steps_run = self.spec.steps;
                st.total_steps += u64::from(self.spec.steps);
                st.last_error = None;
            }
            Err(e) => st.last_error = Some(e.to_string()),
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let Some(gpu) = resources.get::<GlassGpu>() {
            gpu.paint(render_pass);
        }
    }
}

/// The liquid-glass background and panel registry.
#[derive(Debug)]
pub struct Glass {
    cfg: GlassConfig,
    panels: Arc<Mutex<Vec<GlassPanel>>>,
    stats: Arc<Mutex<GlassStats>>,
    accumulator: f64,
    steps_this_frame: u32,
    sim_time: f64,
    animating: bool,
    last_motion: Option<f64>,
    pointer: Option<PointerSample>,
    /// Slot at the bottom of the background layer, reserved in `begin_frame`.
    background_slot: Option<egui::layers::ShapeIdx>,
}

/// Reserves the first slot of the background layer. The UI draws on that same layer, so a
/// shape added later would paint over every widget; the slot keeps its place at the bottom.
pub fn reserve_background_slot(ctx: &egui::Context) -> egui::layers::ShapeIdx {
    ctx.layer_painter(LayerId::background())
        .add(egui::Shape::Noop)
}

/// Puts `shape` into a slot from [`reserve_background_slot`].
pub fn fill_background_slot(ctx: &egui::Context, slot: egui::layers::ShapeIdx, shape: egui::Shape) {
    ctx.layer_painter(LayerId::background()).set(slot, shape);
}

impl Glass {
    /// Creates the GPU resources and registers them in `render_state`'s callback resources.
    pub fn new(render_state: &RenderState, cfg: GlassConfig) -> Result<Self, GlassError> {
        cfg.validate()?;
        let gpu = GlassGpu::new(&render_state.device, render_state.target_format, cfg)?;
        render_state.renderer.write().callback_resources.insert(gpu);
        Ok(Self {
            cfg,
            panels: Arc::new(Mutex::new(Vec::new())),
            stats: Arc::new(Mutex::new(GlassStats {
                quality: cfg.quality,
                ..GlassStats::default()
            })),
            accumulator: 0.0,
            steps_this_frame: 0,
            sim_time: 0.0,
            animating: false,
            last_motion: None,
            pointer: None,
            background_slot: None,
        })
    }

    /// Reads input, advances the fixed-step accumulator and decides whether to repaint.
    /// Call once per frame before building the UI.
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        let (dt, now, pos, delta, window_active) = ctx.input(|i| {
            let vp = i.viewport();
            (
                f64::from(i.stable_dt),
                i.time,
                i.pointer.latest_pos(),
                i.pointer.delta(),
                vp.focused.unwrap_or(true) && !vp.minimized.unwrap_or(false),
            )
        });
        let moved = delta.length() > 0.5;
        if moved {
            self.last_motion = Some(now);
        }
        let recent = self.last_motion.is_some_and(|t| now - t < IDLE_SECS);
        let repaint = repaint_policy(
            self.cfg.quality,
            self.cfg.reduce_motion,
            recent,
            window_active,
        );
        self.animating = repaint.is_some();
        self.pointer = match (moved, pos) {
            (true, Some(p)) if dt > 0.0 => Some(PointerSample {
                pos: p,
                vel: delta / dt.max(1e-3) as f32,
            }),
            _ => None,
        };
        self.steps_this_frame = 0;
        if self.cfg.quality == Quality::Fluid && self.animating {
            self.accumulator += dt.min(0.1);
            let mut n = 0;
            while self.accumulator >= STEP_SECS && n < MAX_STEPS {
                self.accumulator -= STEP_SECS;
                n += 1;
            }
            // Whatever is left over beyond the cap is dropped, not replayed.
            if self.accumulator >= STEP_SECS {
                self.accumulator = 0.0;
            }
            self.steps_this_frame = n;
            self.sim_time += f64::from(n) * STEP_SECS;
        } else {
            self.accumulator = 0.0;
        }
        lock(&self.panels).clear();
        self.background_slot = Some(reserve_background_slot(ctx));
        match repaint {
            Some(d) if d.is_zero() => ctx.request_repaint(),
            Some(d) => ctx.request_repaint_after(d),
            None => {}
        }
    }

    /// Registers a glass panel for this frame with the default strength of 1.0 at depth z2.
    pub fn panel(&mut self, rect: Rect, radius: f32) {
        self.panel_with_strength(rect, radius, 1.0);
    }

    /// Registers a glass panel with an explicit refraction strength at depth z2.
    pub fn panel_with_strength(&mut self, rect: Rect, radius: f32, strength: f32) {
        self.panel_depth(rect, radius, strength, 1);
    }

    /// Registers a glass panel at depth level `depth` (0 = z1 to 3 = z4), with refraction `strength`.
    pub fn panel_depth(&mut self, rect: Rect, radius: f32, strength: f32, depth: u8) {
        lock(&self.panels).push(GlassPanel {
            rect,
            radius,
            strength,
            depth: depth.min(3),
        });
    }

    /// Adds the background paint callback to the background layer, covering the screen.
    /// Sim steps and composite run in prepare; the blit and panels run in paint.
    pub fn paint_background(&mut self, ctx: &egui::Context) {
        let screen = ctx.content_rect();
        let spec = FrameSpec {
            quality: self.cfg.quality,
            steps: self.steps_this_frame,
            time: self.sim_time as f32,
            params: SimParams {
                dt: STEP_SECS as f32,
                vorticity: VORTICITY,
                jacobi_iters: self.cfg.jacobi_iters,
                dye_dissipation: DYE_DISSIPATION,
                ambient: if self.cfg.reduce_motion {
                    0.0
                } else {
                    AMBIENT_AMP
                },
                drag: 1.0,
            },
            pointer: self.pointer,
            screen,
            refraction: self.cfg.refraction,
        };
        let callback = GlassCallback {
            spec,
            panels: Arc::clone(&self.panels),
            stats: Arc::clone(&self.stats),
        };
        let cb = egui_wgpu::Callback::new_paint_callback(screen, callback);
        let shape = egui::Shape::Callback(cb);
        match self.background_slot.take() {
            Some(slot) => fill_background_slot(ctx, slot, shape),
            None => {
                ctx.layer_painter(LayerId::background()).add(shape);
            }
        }
    }

    /// Current counters. `animating` and `quality` reflect this instance's state.
    #[must_use]
    pub fn stats(&self) -> GlassStats {
        let mut s = lock(&self.stats).clone();
        s.animating = self.animating;
        s.quality = self.cfg.quality;
        s
    }
}
