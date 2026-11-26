//! Screen-sized render resources: offscreen scene, dual-Kawase blur chain, the composite and
//! glass pipelines, and the per-frame uniforms. Lives in egui's callback resources.

use std::mem::size_of;

use egui_wgpu::wgpu;
use egui_wgpu::ScreenDescriptor;

use crate::gpu::{bind, layout, shader, Entry, GpuSim, StepDesc, Tex};
use crate::sim_cpu::Splat;
use crate::{FrameSpec, GlassConfig, GlassError, GlassPanel, Quality};

/// Most glass panels drawn in one frame. Extra panels are dropped.
pub(crate) const MAX_PANELS: usize = 64;
/// Pointer velocity (points/s) to sim velocity (cells/s) gain for splats.
const SPLAT_GAIN: f32 = 0.5;
/// Gaussian splat radius, in sim cells.
const SPLAT_RADIUS_CELLS: f32 = 3.0;
/// Dye colour injected by the pointer (accent cyan at low intensity).
const SPLAT_DYE: [f32; 3] = [0.20, 0.34, 0.45];

/// Render-side uniform. Mirrors `RenderUniform` in composite.wgsl and glass.wgsl (80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct RenderUniform {
    screen: [f32; 2],
    sim_size: [f32; 2],
    time: f32,
    mode: f32,
    refraction: f32,
    blur_mix: f32,
    edge: [f32; 4],
    fill: [f32; 4],
    extra: [f32; 4],
}

/// Kawase pass uniform. Mirrors `KawaseUniform` in kawase.wgsl (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct KawaseUniform {
    texel: [f32; 2],
    offset: f32,
    pad: f32,
}

/// Glass panel as stored for the vertex shader. Mirrors `Panel` in glass.wgsl (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct PanelGpu {
    rect: [f32; 4],
    radius: f32,
    strength: f32,
    depth: f32,
    pad: f32,
}

#[derive(Debug)]
struct Pipes {
    composite: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    kawase_down: wgpu::RenderPipeline,
    kawase_up: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
}

#[derive(Debug)]
struct Layouts {
    composite: wgpu::BindGroupLayout,
    blit: wgpu::BindGroupLayout,
    kawase: wgpu::BindGroupLayout,
    glass: wgpu::BindGroupLayout,
}

/// Textures and bind groups that depend on the screen size and the sim grid.
#[derive(Debug)]
struct Targets {
    size: [u32; 2],
    sim_size: [u32; 2],
    scene: Tex,
    /// Kawase chain: [1/2 down, 1/4 down, 1/8 down, 1/4 up, 1/2 up (final blur)].
    blur: Vec<Tex>,
    composite: [wgpu::BindGroup; 2],
    blit: wgpu::BindGroup,
    kawase: Vec<wgpu::BindGroup>,
    glass: [wgpu::BindGroup; 2],
}

/// Render-side GPU state for the whole background (sim + composite + blur + glass).
#[derive(Debug)]
pub(crate) struct GlassGpu {
    format: wgpu::TextureFormat,
    cfg: GlassConfig,
    pipes: Pipes,
    layouts: Layouts,
    sampler: wgpu::Sampler,
    render_ubo: wgpu::Buffer,
    panel_buf: wgpu::Buffer,
    sim: Option<GpuSim>,
    targets: Option<Targets>,
    /// Panels drawn by the next paint.
    panel_count: u32,
    /// Velocity buffer index the glass pass samples, set during prepare.
    glass_vel: usize,
}

impl GlassGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        cfg: GlassConfig,
    ) -> Result<Self, GlassError> {
        let vis_f = wgpu::ShaderStages::FRAGMENT;
        let vis_v = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let u = Entry::Uniform { dynamic: false };
        let tf = Entry::Tex { filterable: true };
        let layouts = Layouts {
            composite: layout(
                device,
                "composite",
                vis_f,
                &[(0, u), (1, Entry::Filtering), (2, tf)],
            ),
            blit: layout(device, "blit", vis_f, &[(0, Entry::Filtering), (1, tf)]),
            kawase: layout(
                device,
                "kawase",
                vis_f,
                &[(0, u), (1, Entry::Filtering), (2, tf)],
            ),
            glass: layout(
                device,
                "glass",
                vis_v,
                &[
                    (0, u),
                    (1, Entry::Filtering),
                    (2, tf),
                    (3, tf),
                    (4, tf),
                    (5, Entry::StorageRead),
                ],
            ),
        };
        let pipes = Pipes {
            composite: fullscreen_pipeline(
                device,
                "composite",
                include_str!("shaders/composite.wgsl"),
                "vs_full",
                "fs_composite",
                &layouts.composite,
                format,
                None,
            ),
            blit: fullscreen_pipeline(
                device,
                "blit",
                include_str!("shaders/blit.wgsl"),
                "vs_full",
                "fs_blit",
                &layouts.blit,
                format,
                None,
            ),
            kawase_down: fullscreen_pipeline(
                device,
                "kawase down",
                include_str!("shaders/kawase.wgsl"),
                "vs_full",
                "fs_down",
                &layouts.kawase,
                format,
                None,
            ),
            kawase_up: fullscreen_pipeline(
                device,
                "kawase up",
                include_str!("shaders/kawase.wgsl"),
                "vs_full",
                "fs_up",
                &layouts.kawase,
                format,
                None,
            ),
            glass: glass_pipeline(device, format, &layouts.glass),
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let render_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass render uniforms"),
            size: size_of::<RenderUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let panel_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass panels"),
            size: (MAX_PANELS * size_of::<PanelGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            format,
            cfg,
            pipes,
            layouts,
            sampler,
            render_ubo,
            panel_buf,
            sim: None,
            targets: None,
            panel_count: 0,
            glass_vel: 0,
        })
    }

    /// Reallocates sim and screen targets when the window or sim size changes.
    fn ensure_targets(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
    ) -> Result<(), GlassError> {
        let sim_size = sim_dims(size, self.cfg.sim_scale);
        let sim_ok = self
            .sim
            .as_ref()
            .is_some_and(|s| [s.width(), s.height()] == sim_size);
        if !sim_ok {
            self.sim = Some(GpuSim::new(device, sim_size[0], sim_size[1])?);
        }
        let targets_ok = self
            .targets
            .as_ref()
            .is_some_and(|t| t.size == size && t.sim_size == sim_size);
        if targets_ok {
            return Ok(());
        }
        let sim = self
            .sim
            .as_ref()
            .ok_or(GlassError::Gpu("sim missing after allocation".into()))?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let scene = Tex::new(device, "glass scene", size, self.format, usage);
        let half = [size[0].div_ceil(2), size[1].div_ceil(2)];
        let quarter = [size[0].div_ceil(4), size[1].div_ceil(4)];
        let eighth = [size[0].div_ceil(8), size[1].div_ceil(8)];
        // Sizes of the 5 blur targets, and the source size of each pass.
        let sizes = [half, quarter, eighth, quarter, half];
        let src_sizes = [size, half, quarter, eighth, quarter];
        let blur: Vec<Tex> = sizes
            .iter()
            .enumerate()
            .map(|(i, s)| Tex::new(device, &format!("glass blur {i}"), *s, self.format, usage))
            .collect();
        let offset = 1.0 + self.cfg.blur_radius * 0.15;
        let kawase_ubo: Vec<wgpu::Buffer> = src_sizes
            .iter()
            .map(|s| {
                let u = KawaseUniform {
                    texel: [1.0 / s[0].max(1) as f32, 1.0 / s[1].max(1) as f32],
                    offset,
                    pad: 0.0,
                };
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("glass kawase uniform"),
                    size: size_of::<KawaseUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&buf, 0, bytemuck::bytes_of(&u));
                buf
            })
            .collect();
        // Blur sources: scene, then each previous blur target.
        let sources: [&wgpu::TextureView; 5] = [
            &scene.view,
            &blur[0].view,
            &blur[1].view,
            &blur[2].view,
            &blur[3].view,
        ];
        let kawase: Vec<wgpu::BindGroup> = (0..5)
            .map(|i| {
                bind(
                    device,
                    "kawase bg",
                    &self.layouts.kawase,
                    &[
                        (
                            0,
                            wgpu::BindingResource::Buffer(kawase_ubo[i].as_entire_buffer_binding()),
                        ),
                        (1, wgpu::BindingResource::Sampler(&self.sampler)),
                        (2, wgpu::BindingResource::TextureView(sources[i])),
                    ],
                )
            })
            .collect();
        let blit = bind(
            device,
            "blit bg",
            &self.layouts.blit,
            &[
                (0, wgpu::BindingResource::Sampler(&self.sampler)),
                (1, wgpu::BindingResource::TextureView(&scene.view)),
            ],
        );
        let composite: [wgpu::BindGroup; 2] = std::array::from_fn(|i| {
            bind(
                device,
                "composite bg",
                &self.layouts.composite,
                &[
                    (
                        0,
                        wgpu::BindingResource::Buffer(self.render_ubo.as_entire_buffer_binding()),
                    ),
                    (1, wgpu::BindingResource::Sampler(&self.sampler)),
                    (2, wgpu::BindingResource::TextureView(sim.dye_view_at(i))),
                ],
            )
        });
        let final_blur = &blur[4].view;
        let glass: [wgpu::BindGroup; 2] = std::array::from_fn(|i| {
            bind(
                device,
                "glass bg",
                &self.layouts.glass,
                &[
                    (
                        0,
                        wgpu::BindingResource::Buffer(self.render_ubo.as_entire_buffer_binding()),
                    ),
                    (1, wgpu::BindingResource::Sampler(&self.sampler)),
                    (2, wgpu::BindingResource::TextureView(&scene.view)),
                    (3, wgpu::BindingResource::TextureView(final_blur)),
                    (
                        4,
                        wgpu::BindingResource::TextureView(sim.velocity_view_at(i)),
                    ),
                    (
                        5,
                        wgpu::BindingResource::Buffer(self.panel_buf.as_entire_buffer_binding()),
                    ),
                ],
            )
        });
        self.targets = Some(Targets {
            size,
            sim_size,
            scene,
            blur,
            composite,
            blit,
            kawase,
            glass,
        });
        Ok(())
    }

    /// Encodes the sim steps, background composite and blur chain for this frame, and
    /// uploads the glass panels for the paint pass.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        screen: &ScreenDescriptor,
        spec: &FrameSpec,
        panels: &[GlassPanel],
    ) -> Result<u32, GlassError> {
        let size = screen.size_in_pixels;
        if size[0] == 0 || size[1] == 0 {
            return Ok(0);
        }
        let ppp = screen.pixels_per_point.max(0.1);
        self.ensure_targets(device, queue, size)?;
        let sim = self
            .sim
            .as_mut()
            .ok_or(GlassError::Gpu("sim missing".into()))?;

        // Fluid steps (only in Fluid quality). The pointer splat goes into the first step.
        let mut steps: Vec<StepDesc> = Vec::new();
        if spec.quality == Quality::Fluid {
            let (sw, sh) = (sim.width() as f32, sim.height() as f32);
            let screen_pts = [size[0] as f32 / ppp, size[1] as f32 / ppp];
            let to_cells = |p: [f32; 2]| [p[0] * sw / screen_pts[0], p[1] * sh / screen_pts[1]];
            let min = [spec.screen.min.x, spec.screen.min.y];
            for k in 0..spec.steps as usize {
                let splat = match (k, spec.pointer) {
                    (0, Some(ptr)) => {
                        let rel = [ptr.pos.x - min[0], ptr.pos.y - min[1]];
                        let vel_pts = [ptr.vel.x, ptr.vel.y];
                        let v = to_cells(vel_pts);
                        Some(Splat {
                            pos: to_cells(rel),
                            radius: SPLAT_RADIUS_CELLS,
                            vel: [v[0] * SPLAT_GAIN, v[1] * SPLAT_GAIN],
                            dye: SPLAT_DYE,
                        })
                    }
                    _ => None,
                };
                steps.push(StepDesc {
                    params: spec.params,
                    splat,
                    time: spec.time + k as f32 * spec.params.dt,
                });
            }
        }
        sim.run(queue, encoder, &steps)?;
        let vel_idx = sim.velocity_index();
        let dye_idx = sim.dye_index();
        let sim_dims = [sim.width() as f32, sim.height() as f32];
        self.glass_vel = vel_idx;

        // Uniforms and panels.
        let mode = match spec.quality {
            Quality::Off => 0.0,
            Quality::Static => 1.0,
            Quality::Fluid => 2.0,
        };
        let ru = RenderUniform {
            screen: [size[0] as f32, size[1] as f32],
            sim_size: sim_dims,
            time: spec.time,
            mode,
            refraction: spec.refraction,
            // Clear core: a light blur, so text sits on crisp glass.
            blur_mix: if spec.quality == Quality::Off {
                0.0
            } else {
                0.5
            },
            edge: [125.0 / 255.0, 207.0 / 255.0, 1.0, 0.28],
            // Card tint: rgba(40,46,72,0.62) at the top, rgba(18,20,34,0.70) at the bottom.
            fill: [40.0 / 255.0, 46.0 / 255.0, 72.0 / 255.0, 0.62],
            extra: [18.0 / 255.0, 20.0 / 255.0, 34.0 / 255.0, 0.70],
        };
        queue.write_buffer(&self.render_ubo, 0, bytemuck::bytes_of(&ru));
        let gpu_panels: Vec<PanelGpu> = panels
            .iter()
            .take(MAX_PANELS)
            .map(|p| PanelGpu {
                rect: [
                    p.rect.min.x * ppp,
                    p.rect.min.y * ppp,
                    p.rect.max.x * ppp,
                    p.rect.max.y * ppp,
                ],
                radius: p.radius * ppp,
                strength: p.strength,
                depth: f32::from(p.depth),
                pad: 0.0,
            })
            .collect();
        self.panel_count = gpu_panels.len() as u32;
        if !gpu_panels.is_empty() {
            queue.write_buffer(&self.panel_buf, 0, bytemuck::cast_slice(&gpu_panels));
        }

        let Some(t) = self.targets.as_ref() else {
            return Err(GlassError::Gpu("targets missing".into()));
        };
        // Composite the navy gradient and aurora into the scene texture.
        render_pass(encoder, "glass composite", &t.scene.view, |pass| {
            pass.set_pipeline(&self.pipes.composite);
            pass.set_bind_group(0, &t.composite[dye_idx], &[]);
            pass.draw(0..3, 0..1);
        });
        // Dual Kawase: three downsamples, two upsamples.
        for i in 0..5 {
            let pipe = if i < 3 {
                &self.pipes.kawase_down
            } else {
                &self.pipes.kawase_up
            };
            render_pass(encoder, "glass kawase", &t.blur[i].view, |pass| {
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &t.kawase[i], &[]);
                pass.draw(0..3, 0..1);
            });
        }
        Ok(self.panel_count)
    }

    /// Paint-pass commands: blit the scene to the screen, then draw the glass panels.
    pub(crate) fn paint(&self, pass: &mut wgpu::RenderPass<'static>) {
        let Some(t) = self.targets.as_ref() else {
            return;
        };
        pass.set_pipeline(&self.pipes.blit);
        pass.set_bind_group(0, &t.blit, &[]);
        pass.draw(0..3, 0..1);
        if self.panel_count > 0 {
            pass.set_pipeline(&self.pipes.glass);
            pass.set_bind_group(0, &t.glass[self.glass_vel], &[]);
            pass.draw(0..6, 0..self.panel_count);
        }
    }
}

/// Sim grid size for a screen: `scale` of each side, clamped to 16..=384 x 16..=240.
#[must_use]
pub(crate) fn sim_dims(size: [u32; 2], scale: f32) -> [u32; 2] {
    let w = (size[0] as f32 * scale).round().clamp(16.0, 384.0) as u32;
    let h = (size[1] as f32 * scale).round().clamp(16.0, 240.0) as u32;
    [w, h]
}

fn render_pass<F>(encoder: &mut wgpu::CommandEncoder, label: &str, target: &wgpu::TextureView, f: F)
where
    F: FnOnce(&mut wgpu::RenderPass<'_>),
{
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    f(&mut pass);
}

#[allow(clippy::too_many_arguments)]
fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &'static str,
    vs: &str,
    fs: &str,
    bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let module = shader(device, label, source);
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some(vs),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some(fs),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn glass_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    bgl: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let label = "glass panels";
    let module = shader(device, label, include_str!("shaders/glass.wgsl"));
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_panel"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_panel"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}
