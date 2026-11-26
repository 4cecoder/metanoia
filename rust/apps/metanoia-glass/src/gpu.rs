//! GPU stable-fluids solver: eight compute passes per step, ping-ponged textures and
//! bind groups precomputed for every texture combination.

use std::borrow::Cow;
use std::num::NonZeroU64;

use egui_wgpu::wgpu;

use crate::sim_cpu::{SimParams, Splat};
use crate::GlassError;

/// Most fixed steps encoded in one frame. Extra time is dropped, not replayed.
pub const MAX_STEPS_PER_FRAME: usize = 8;
/// Dynamic-offset stride for the per-step uniform slots.
const UBO_STRIDE: u64 = 256;
const UBO_SIZE: u64 = 80;
const WG: u32 = 8;

/// Uniform block shared by all sim shaders (see `shaders/splat.wgsl`). 20 f32 = 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct SimUniform {
    grid_w: f32,
    grid_h: f32,
    dt: f32,
    vorticity: f32,
    dissipation: f32,
    ambient: f32,
    drag: f32,
    time: f32,
    splat_on: f32,
    splat_x: f32,
    splat_y: f32,
    splat_r: f32,
    splat_vx: f32,
    splat_vy: f32,
    splat_dr: f32,
    splat_dg: f32,
    splat_db: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

/// One fixed step as seen by the GPU: solver parameters, optional pointer impulse and the
/// simulation time at which the step starts (drives the ambient drift).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepDesc {
    /// Solver parameters for this step.
    pub params: SimParams,
    /// Pointer impulse applied before the step, if any.
    pub splat: Option<Splat>,
    /// Simulation time at the start of this step, in seconds.
    pub time: f32,
}

/// A ping-pong texture with its view and handle.
#[derive(Debug)]
pub(crate) struct Tex {
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
}

impl Tex {
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &str,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0].max(1),
                height: size[1].max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view }
    }
}

/// Binding kinds used by this crate's bind group layouts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Entry {
    /// Uniform buffer; `dynamic` allows per-draw offsets.
    Uniform { dynamic: bool },
    /// Filtering sampler.
    Filtering,
    /// Sampled 2-D float texture; `filterable` false for `r32float`.
    Tex { filterable: bool },
    /// Write-only storage texture.
    Store(wgpu::TextureFormat),
    /// Read-only storage buffer.
    StorageRead,
}

/// Builds a bind group layout with the given visibility from `(binding, kind)` pairs.
pub(crate) fn layout(
    device: &wgpu::Device,
    label: &str,
    vis: wgpu::ShaderStages,
    entries: &[(u32, Entry)],
) -> wgpu::BindGroupLayout {
    let entries: Vec<wgpu::BindGroupLayoutEntry> = entries
        .iter()
        .map(|&(binding, kind)| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: match kind {
                Entry::Uniform { dynamic } => wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: dynamic,
                    min_binding_size: None,
                },
                Entry::Filtering => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                Entry::Tex { filterable } => wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                Entry::Store(format) => wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                Entry::StorageRead => wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            },
            count: None,
        })
        .collect();
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

/// Builds a bind group from `(binding, resource)` pairs.
pub(crate) fn bind(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    entries: &[(u32, wgpu::BindingResource<'_>)],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry<'_>> = entries
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// Creates a shader module from embedded WGSL source.
pub(crate) fn shader(
    device: &wgpu::Device,
    label: &str,
    source: &'static str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(source)),
    })
}

/// Creates a compute pipeline with a single bind group layout.
pub(crate) fn compute_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &'static str,
    layout: &wgpu::BindGroupLayout,
) -> wgpu::ComputePipeline {
    let module = shader(device, label, source);
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    })
}

/// Converts an IEEE 754 half-precision bit pattern to f32.
#[must_use]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0_f32 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f32::from(bits & 0x3ff);
    match exp {
        0 => sign * frac * 2.0_f32.powi(-24),
        31 => {
            if frac == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + frac / 1024.0) * 2.0_f32.powi(exp - 15),
    }
}

fn dispatch(
    pass: &mut wgpu::ComputePass<'_>,
    pipe: &wgpu::ComputePipeline,
    bg: &wgpu::BindGroup,
    off: &[u32],
    groups: (u32, u32),
) {
    pass.set_pipeline(pipe);
    pass.set_bind_group(0, bg, off);
    pass.dispatch_workgroups(groups.0, groups.1, 1);
}

/// Ping-pong bind groups for every sim pass, built once for the fixed grid size.
#[derive(Debug)]
struct Binds {
    splat: [wgpu::BindGroup; 4],      // [vc * 2 + dc]
    advect_vel: [wgpu::BindGroup; 2], // [vc]
    curl: [wgpu::BindGroup; 2],
    confine: [wgpu::BindGroup; 2],
    divergence: [wgpu::BindGroup; 2],
    jacobi: [wgpu::BindGroup; 2],     // [pc] reads pressure[pc]
    project: [wgpu::BindGroup; 4],    // [vc * 2 + pc]
    advect_dye: [wgpu::BindGroup; 4], // [vc * 2 + dc]
}

/// GPU stable-fluids state on a fixed `w` x `h` grid.
#[derive(Debug)]
pub struct GpuSim {
    w: u32,
    h: u32,
    vel: [Tex; 2],
    dye: [Tex; 2],
    pressure: [Tex; 2],
    ubo: wgpu::Buffer,
    binds: Binds,
    pipes: Pipes,
    /// Index of the current velocity and dye buffers.
    vc: usize,
    dc: usize,
}

#[derive(Debug)]
struct Pipes {
    splat: wgpu::ComputePipeline,
    advect_vel: wgpu::ComputePipeline,
    curl: wgpu::ComputePipeline,
    confine: wgpu::ComputePipeline,
    divergence: wgpu::ComputePipeline,
    jacobi: wgpu::ComputePipeline,
    project: wgpu::ComputePipeline,
    advect_dye: wgpu::ComputePipeline,
}

impl GpuSim {
    /// Allocates textures, pipelines and bind groups for a `w` x `h` grid.
    pub fn new(device: &wgpu::Device, w: u32, h: u32) -> Result<Self, GlassError> {
        if !(4..=4096).contains(&w) || !(4..=4096).contains(&h) {
            return Err(GlassError::InvalidConfig(
                "sim grid must be 4..=4096 cells per side",
            ));
        }
        let size = [w, h];
        let rgba_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let r_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let rgba = wgpu::TextureFormat::Rgba16Float;
        let r32 = wgpu::TextureFormat::R32Float;
        let vel = [
            Tex::new(device, "glass vel 0", size, rgba, rgba_usage),
            Tex::new(device, "glass vel 1", size, rgba, rgba_usage),
        ];
        let dye = [
            Tex::new(device, "glass dye 0", size, rgba, rgba_usage),
            Tex::new(device, "glass dye 1", size, rgba, rgba_usage),
        ];
        let pressure = [
            Tex::new(device, "glass pressure 0", size, r32, r_usage),
            Tex::new(device, "glass pressure 1", size, r32, r_usage),
        ];
        let divergence = Tex::new(device, "glass divergence", size, r32, r_usage);
        let curl = Tex::new(device, "glass curl", size, r32, r_usage);
        let ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass sim uniforms"),
            size: UBO_STRIDE * MAX_STEPS_PER_FRAME as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let u = Entry::Uniform { dynamic: true };
        // Sim fetches are all textureLoad, so no filtering is needed.
        let tf = Entry::Tex { filterable: false };
        let tu = Entry::Tex { filterable: false };
        let st = Entry::Store(rgba);
        let sr = Entry::Store(r32);
        let vis = wgpu::ShaderStages::COMPUTE;
        let l_splat = layout(
            device,
            "splat",
            vis,
            &[(0, u), (1, tf), (2, tf), (3, st), (4, st)],
        );
        let l_adv_v = layout(device, "advect_vel", vis, &[(0, u), (1, tf), (2, st)]);
        let l_curl = layout(device, "curl", vis, &[(0, u), (1, tf), (2, sr)]);
        let l_conf = layout(device, "confine", vis, &[(0, u), (1, tf), (2, tu), (3, st)]);
        let l_div = layout(device, "divergence", vis, &[(0, u), (1, tf), (2, sr)]);
        let l_jac = layout(device, "jacobi", vis, &[(0, u), (1, tu), (2, tu), (3, sr)]);
        let l_proj = layout(device, "project", vis, &[(0, u), (1, tf), (2, tu), (3, st)]);
        let l_adv_d = layout(
            device,
            "advect_dye",
            vis,
            &[(0, u), (1, tf), (2, tf), (3, st)],
        );

        let pipes = Pipes {
            splat: compute_pipeline(
                device,
                "splat",
                include_str!("shaders/splat.wgsl"),
                &l_splat,
            ),
            advect_vel: compute_pipeline(
                device,
                "advect_vel",
                include_str!("shaders/advect_vel.wgsl"),
                &l_adv_v,
            ),
            curl: compute_pipeline(
                device,
                "curl",
                include_str!("shaders/vorticity_curl.wgsl"),
                &l_curl,
            ),
            confine: compute_pipeline(
                device,
                "confine",
                include_str!("shaders/vorticity_confine.wgsl"),
                &l_conf,
            ),
            divergence: compute_pipeline(
                device,
                "divergence",
                include_str!("shaders/divergence.wgsl"),
                &l_div,
            ),
            jacobi: compute_pipeline(
                device,
                "jacobi",
                include_str!("shaders/jacobi.wgsl"),
                &l_jac,
            ),
            project: compute_pipeline(
                device,
                "project",
                include_str!("shaders/project.wgsl"),
                &l_proj,
            ),
            advect_dye: compute_pipeline(
                device,
                "advect_dye",
                include_str!("shaders/advect_dye.wgsl"),
                &l_adv_d,
            ),
        };

        let ub =
            |label: &str, l: &wgpu::BindGroupLayout, extra: &[(u32, wgpu::BindingResource<'_>)]| {
                let mut e: Vec<(u32, wgpu::BindingResource<'_>)> = vec![(
                    0,
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &ubo,
                        offset: 0,
                        size: NonZeroU64::new(UBO_SIZE),
                    }),
                )];
                e.extend_from_slice(extra);
                bind(device, label, l, &e)
            };
        let v = |i: usize| wgpu::BindingResource::TextureView(&vel[i].view);
        let d = |i: usize| wgpu::BindingResource::TextureView(&dye[i].view);
        let p = |i: usize| wgpu::BindingResource::TextureView(&pressure[i].view);
        let dv = wgpu::BindingResource::TextureView(&divergence.view);
        let cv = wgpu::BindingResource::TextureView(&curl.view);
        let binds = Binds {
            splat: std::array::from_fn(|k| {
                let (vc, dc) = (k / 2, k % 2);
                ub(
                    "splat bg",
                    &l_splat,
                    &[(1, v(vc)), (2, d(dc)), (3, v(1 - vc)), (4, d(1 - dc))],
                )
            }),
            advect_vel: std::array::from_fn(|vc| {
                ub("advect_vel bg", &l_adv_v, &[(1, v(vc)), (2, v(1 - vc))])
            }),
            curl: std::array::from_fn(|vc| ub("curl bg", &l_curl, &[(1, v(vc)), (2, cv.clone())])),
            confine: std::array::from_fn(|vc| {
                ub(
                    "confine bg",
                    &l_conf,
                    &[(1, v(vc)), (2, cv.clone()), (3, v(1 - vc))],
                )
            }),
            divergence: std::array::from_fn(|vc| {
                ub("divergence bg", &l_div, &[(1, v(vc)), (2, dv.clone())])
            }),
            jacobi: std::array::from_fn(|pc| {
                ub(
                    "jacobi bg",
                    &l_jac,
                    &[(1, p(pc)), (2, dv.clone()), (3, p(1 - pc))],
                )
            }),
            project: std::array::from_fn(|k| {
                let (vc, pc) = (k / 2, k % 2);
                ub(
                    "project bg",
                    &l_proj,
                    &[(1, v(vc)), (2, p(pc)), (3, v(1 - vc))],
                )
            }),
            advect_dye: std::array::from_fn(|k| {
                let (vc, dc) = (k / 2, k % 2);
                ub(
                    "advect_dye bg",
                    &l_adv_d,
                    &[(1, v(vc)), (2, d(dc)), (3, d(1 - dc))],
                )
            }),
        };

        Ok(Self {
            w,
            h,
            vel,
            dye,
            pressure,
            ubo,
            binds,
            pipes,
            vc: 0,
            dc: 0,
        })
    }

    /// Grid width in cells.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.w
    }

    /// Grid height in cells.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.h
    }

    /// Velocity texture `i` (0 or 1), for pre-built render bind groups.
    pub(crate) fn velocity_view_at(&self, i: usize) -> &wgpu::TextureView {
        &self.vel[i & 1].view
    }

    /// Dye texture `i` (0 or 1), for pre-built render bind groups.
    pub(crate) fn dye_view_at(&self, i: usize) -> &wgpu::TextureView {
        &self.dye[i & 1].view
    }

    /// Index of the current velocity buffer (0 or 1), for pre-built render bind groups.
    pub(crate) fn velocity_index(&self) -> usize {
        self.vc
    }

    /// Current dye buffer index (0 or 1).
    pub(crate) fn dye_index(&self) -> usize {
        self.dc
    }

    /// Encodes `steps` solver steps. Each step uses its own uniform slot, so one encoder can
    /// carry several steps without uniform overwrites.
    pub fn run(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        steps: &[StepDesc],
    ) -> Result<(), GlassError> {
        if steps.len() > MAX_STEPS_PER_FRAME {
            return Err(GlassError::InvalidConfig("too many sim steps in one frame"));
        }
        for (k, s) in steps.iter().enumerate() {
            let mut u = SimUniform {
                grid_w: self.w as f32,
                grid_h: self.h as f32,
                dt: s.params.dt,
                vorticity: s.params.vorticity,
                dissipation: s.params.dye_dissipation,
                ambient: s.params.ambient,
                drag: s.params.drag,
                time: s.time,
                ..SimUniform::default()
            };
            if let Some(sp) = s.splat {
                u.splat_on = 1.0;
                u.splat_x = sp.pos[0];
                u.splat_y = sp.pos[1];
                u.splat_r = sp.radius;
                u.splat_vx = sp.vel[0];
                u.splat_vy = sp.vel[1];
                u.splat_dr = sp.dye[0];
                u.splat_dg = sp.dye[1];
                u.splat_db = sp.dye[2];
            }
            queue.write_buffer(&self.ubo, k as u64 * UBO_STRIDE, bytemuck::bytes_of(&u));
        }
        for (k, s) in steps.iter().enumerate() {
            self.encode_step(encoder, k, &s.params);
        }
        Ok(())
    }

    fn encode_step(&mut self, encoder: &mut wgpu::CommandEncoder, slot: usize, p: &SimParams) {
        let off = [(slot as u64 * UBO_STRIDE) as u32];
        let groups = (self.w.div_ceil(WG), self.h.div_ceil(WG));
        // Pressure starts at zero every step (matches Fluid::jacobi_pressure). A clearing render
        // pass is used because clear_texture needs an optional wgpu feature.
        for t in &self.pressure {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glass pressure clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.view,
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
        }

        // `v`, `d`, `pc` are the buffers each pass reads from; every pass writes the other one.
        let (mut v, mut d) = (self.vc, self.dc);
        let (b, pi) = (&self.binds, &self.pipes);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("glass sim step"),
            timestamp_writes: None,
        });
        let pass = &mut pass;
        // 1. Splat and forcing: velocity and dye ping-pong together.
        dispatch(pass, &pi.splat, &b.splat[v * 2 + d], &off, groups);
        v = 1 - v;
        d = 1 - d;
        // 2. Semi-Lagrangian velocity advection.
        dispatch(pass, &pi.advect_vel, &b.advect_vel[v], &off, groups);
        v = 1 - v;
        // 3. Vorticity confinement: curl (no ping-pong), then force.
        dispatch(pass, &pi.curl, &b.curl[v], &off, groups);
        dispatch(pass, &pi.confine, &b.confine[v], &off, groups);
        v = 1 - v;
        // 4. Divergence, then Jacobi pressure iterations (pressure ping-pongs).
        dispatch(pass, &pi.divergence, &b.divergence[v], &off, groups);
        let mut pc = 0;
        for _ in 0..p.jacobi_iters {
            dispatch(pass, &pi.jacobi, &b.jacobi[pc], &off, groups);
            pc = 1 - pc;
        }
        // 5. Subtract the pressure gradient.
        dispatch(pass, &pi.project, &b.project[v * 2 + pc], &off, groups);
        v = 1 - v;
        // 6. Dye advection by the projected velocity, with dissipation.
        dispatch(pass, &pi.advect_dye, &b.advect_dye[v * 2 + d], &off, groups);
        d = 1 - d;
        self.vc = v;
        self.dc = d;
    }

    /// Reads the current velocity back as `(u, v)` per cell, row-major. Blocks until done.
    pub fn read_velocity(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Vec<[f32; 2]>, GlassError> {
        let row = self.w * 8;
        let padded = row.div_ceil(256) * 256;
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass vel readback"),
            size: u64::from(padded) * u64::from(self.h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("glass vel readback enc"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.vel[self.vc].texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(self.h),
                },
            },
            wgpu::Extent3d {
                width: self.w,
                height: self.h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(enc.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GlassError::Gpu(format!("poll failed: {e:?}")))?;
        rx.recv()
            .map_err(|_| GlassError::Gpu("map callback dropped".into()))?
            .map_err(|e| GlassError::Gpu(format!("map failed: {e:?}")))?;
        let view = buf
            .slice(..)
            .get_mapped_range()
            .map_err(|e| GlassError::Gpu(format!("mapped range: {e:?}")))?;
        let data: &[u8] = &view;
        let mut out = Vec::with_capacity((self.w * self.h) as usize);
        for y in 0..self.h as usize {
            let base = y * padded as usize;
            for x in 0..self.w as usize {
                let o = base + x * 8;
                let rd = |k: usize| u16::from_le_bytes([data[o + 2 * k], data[o + 2 * k + 1]]);
                out.push([f16_to_f32(rd(0)), f16_to_f32(rd(1))]);
            }
        }
        drop(view);
        buf.unmap();
        Ok(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn f16_conversion_matches_known_values() {
        assert_eq!(f16_to_f32(0x0000), 0.0);
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x7c00), f32::INFINITY);
        assert!(f16_to_f32(0x7e00).is_nan());
        assert!((f16_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-12);
    }

    #[test]
    fn sim_uniform_is_80_bytes() {
        assert_eq!(size_of::<SimUniform>(), 80);
    }
}
