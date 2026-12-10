//! Pure-Rust GPU compute entrypoint via `wgpu` (Vulkan on Android Mali-G715 / Linux / Windows,
//! Metal on macOS).
//!
//! Enable with `--features wgpu-vulkan`. Compiles WGSL compute shaders directly into Vulkan
//! SPIR-V or Metal MSL at runtime with zero C/C++ build dependencies.

#[cfg(not(feature = "wgpu-vulkan"))]
use super::{AcceleratorKind, AcceleratorStatus};

#[cfg(feature = "wgpu-vulkan")]
mod imp {
    use std::fmt;

    use wgpu::util::DeviceExt;

    use crate::accel::{AcceleratorKind, AcceleratorStatus, ComputeAccelerator};

    /// WGSL compute shader for row-major `y = W * x` (`f32`).
    /// One thread per output row; designed to scale cleanly on Mali-G715 / Apple Metal / desktop Vulkan.
    const MATVEC_F32_WGSL: &str = r#"
struct Dims {
    rows: u32,
    cols: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> weights: array<f32>;
@group(0) @binding(2) var<storage, read> x_vec: array<f32>;
@group(0) @binding(3) var<storage, read_write> y_out: array<f32>;

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let row = gid.x;
    if (row >= dims.rows) {
        return;
    }
    let base = row * dims.cols;
    var acc: f32 = 0.0;
    var col: u32 = 0u;
    loop {
        if (col >= dims.cols) {
            break;
        }
        acc = acc + weights[base + col] * x_vec[col];
        col = col + 1u;
    }
    y_out[row] = acc;
}
"#;

    /// WGSL compute shader for `Q8_0` quantized matvec (32 int8 weights packed as 8 `u32` words
    /// per block + per-block `f32` scale). Targets Mali-G715 Vulkan & Apple Metal.
    const MATVEC_Q8_WGSL: &str = r#"
struct Dims {
    rows: u32,
    blocks_per_row: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> q_words: array<u32>;
@group(0) @binding(2) var<storage, read> scales: array<f32>;
@group(0) @binding(3) var<storage, read> x_vec: array<f32>;
@group(0) @binding(4) var<storage, read_write> y_out: array<f32>;

fn unpack_i8(word: u32, lane: u32) -> f32 {
    let shifted = (word >> (lane * 8u)) & 0xFFu;
    let signed_val = select(i32(shifted), i32(shifted) - 256, shifted >= 128u);
    return f32(signed_val);
}

@compute @workgroup_size(64, 1, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let row = gid.x;
    if (row >= dims.rows) {
        return;
    }
    var total: f32 = 0.0;
    let block_base = row * dims.blocks_per_row;
    for (var b: u32 = 0u; b < dims.blocks_per_row; b = b + 1u) {
        let block_idx = block_base + b;
        let scale = scales[block_idx];
        let word_base = block_idx * 8u;
        let x_base = b * 32u;
        var block_sum: f32 = 0.0;
        for (var w: u32 = 0u; w < 8u; w = w + 1u) {
            let word = q_words[word_base + w];
            let xb = x_base + w * 4u;
            block_sum = block_sum
                + unpack_i8(word, 0u) * x_vec[xb]
                + unpack_i8(word, 1u) * x_vec[xb + 1u]
                + unpack_i8(word, 2u) * x_vec[xb + 2u]
                + unpack_i8(word, 3u) * x_vec[xb + 3u];
        }
        total = total + block_sum * scale;
    }
    y_out[row] = total;
}
"#;

    /// Active `wgpu` compute accelerator (Vulkan on Mali/Linux/Windows, Metal on macOS).
    pub struct WgpuVulkanAccelerator {
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        backend_name: String,
        f32_pipeline: wgpu::ComputePipeline,
        q8_pipeline: wgpu::ComputePipeline,
    }

    impl fmt::Debug for WgpuVulkanAccelerator {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("WgpuVulkanAccelerator")
                .field("adapter_name", &self.adapter_name)
                .field("backend_name", &self.backend_name)
                .finish()
        }
    }

    fn create_instance() -> wgpu::Instance {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN | wgpu::Backends::METAL;
        wgpu::Instance::new(desc)
    }

    pub fn probe() -> AcceleratorStatus {
        let instance = create_instance();
        let adapter_res =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            }));
        match adapter_res {
            Ok(adapter) => {
                let info = adapter.get_info();
                AcceleratorStatus {
                    kind: AcceleratorKind::WgpuVulkan,
                    compiled_in: true,
                    available: true,
                    device_name: info.name,
                    detail: format!("wgpu {:?} ({:?})", info.backend, info.device_type),
                }
            }
            Err(err) => AcceleratorStatus {
                kind: AcceleratorKind::WgpuVulkan,
                compiled_in: true,
                available: false,
                device_name: "none".to_string(),
                detail: format!("no Vulkan/Metal compute adapter: {err}"),
            },
        }
    }

    impl WgpuVulkanAccelerator {
        /// Acquires the highest-performance Vulkan (Mali-G715 / desktop) or Metal GPU adapter
        /// and compiles the WGSL matvec compute pipelines.
        pub fn new() -> Result<Self, String> {
            let instance = create_instance();
            let adapter =
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                }))
                .map_err(|e| format!("wgpu adapter request failed: {e}"))?;

            let info = adapter.get_info();
            let (device, queue) =
                pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                    label: Some("metanoia-qwen-wgpu"),
                    ..Default::default()
                }))
                .map_err(|e| format!("wgpu device creation failed: {e}"))?;

            let f32_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("matvec_f32"),
                source: wgpu::ShaderSource::Wgsl(MATVEC_F32_WGSL.into()),
            });
            let f32_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("matvec_f32_pipeline"),
                layout: None,
                module: &f32_shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });

            let q8_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("matvec_q8"),
                source: wgpu::ShaderSource::Wgsl(MATVEC_Q8_WGSL.into()),
            });
            let q8_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("matvec_q8_pipeline"),
                layout: None,
                module: &q8_shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });

            Ok(Self {
                device,
                queue,
                adapter_name: info.name,
                backend_name: format!("{:?}", info.backend),
                f32_pipeline,
                q8_pipeline,
            })
        }

        pub fn backend_name(&self) -> &str {
            &self.backend_name
        }

        /// Runs `Q8_0` block-32 quantized matvec directly on the GPU via Vulkan/Metal WGSL.
        /// `q_bytes` has `rows * blocks_per_row * 32` signed `i8` weights; `scales` has
        /// `rows * blocks_per_row` per-block `f32` scales; `x` has `blocks_per_row * 32` floats.
        pub fn matvec_q8_block32(
            &self,
            q_bytes: &[i8],
            scales: &[f32],
            rows: usize,
            blocks_per_row: usize,
            x: &[f32],
            out: &mut [f32],
        ) -> Result<(), String> {
            let cols = blocks_per_row * 32;
            if q_bytes.len() != rows * cols
                || scales.len() != rows * blocks_per_row
                || x.len() != cols
                || out.len() != rows
            {
                return Err("matvec_q8_block32 dimension mismatch".to_string());
            }
            let raw_u8: Vec<u8> = q_bytes.iter().map(|&v| v as u8).collect();
            let dims: [u32; 4] = [rows as u32, blocks_per_row as u32, 0, 0];
            let dims_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("q8_dims"),
                    contents: bytemuck::cast_slice(&dims),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let q_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("q8_words"),
                    contents: &raw_u8,
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let s_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("q8_scales"),
                    contents: bytemuck::cast_slice(scales),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let x_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("q8_x"),
                    contents: bytemuck::cast_slice(x),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let out_bytes = (rows * size_of::<f32>()) as u64;
            let y_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("q8_y"),
                size: out_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("q8_staging"),
                size: out_bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("q8_bg"),
                layout: &self.q8_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: dims_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: q_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: s_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: x_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: y_buf.as_entire_binding(),
                    },
                ],
            });

            self.dispatch_and_readback(&self.q8_pipeline, &bind_group, &y_buf, &staging, rows, out)
        }

        fn dispatch_and_readback(
            &self,
            pipeline: &wgpu::ComputePipeline,
            bind_group: &wgpu::BindGroup,
            y_buf: &wgpu::Buffer,
            staging: &wgpu::Buffer,
            rows: usize,
            out: &mut [f32],
        ) -> Result<(), String> {
            let out_bytes = (rows * size_of::<f32>()) as u64;
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("matvec_enc"),
                });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("matvec_pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind_group, &[]);
                let workgroups = (rows as u32).div_ceil(64);
                pass.dispatch_workgroups(workgroups, 1, 1);
            }
            encoder.copy_buffer_to_buffer(y_buf, 0, staging, 0, out_bytes);
            self.queue.submit(Some(encoder.finish()));

            let slice = staging.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv()
                .map_err(|e| format!("gpu map channel failed: {e}"))?
                .map_err(|e| format!("gpu map failed: {e:?}"))?;

            {
                let view = slice
                    .get_mapped_range()
                    .map_err(|e| format!("gpu mapped range failed: {e}"))?;
                let floats: &[f32] = bytemuck::cast_slice(&view);
                out.copy_from_slice(&floats[..rows]);
            }
            staging.unmap();
            Ok(())
        }
    }

    impl ComputeAccelerator for WgpuVulkanAccelerator {
        fn kind(&self) -> AcceleratorKind {
            AcceleratorKind::WgpuVulkan
        }

        fn device_name(&self) -> &str {
            &self.adapter_name
        }

        fn matvec_f32(
            &self,
            weights: &[f32],
            rows: usize,
            cols: usize,
            x: &[f32],
            out: &mut [f32],
        ) -> Result<(), String> {
            if weights.len() != rows * cols || x.len() != cols || out.len() != rows {
                return Err("matvec_f32 dimension mismatch".to_string());
            }
            let dims: [u32; 4] = [rows as u32, cols as u32, 0, 0];
            let dims_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("f32_dims"),
                    contents: bytemuck::cast_slice(&dims),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let w_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("f32_w"),
                    contents: bytemuck::cast_slice(weights),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let x_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("f32_x"),
                    contents: bytemuck::cast_slice(x),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let out_bytes = (rows * size_of::<f32>()) as u64;
            let y_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("f32_y"),
                size: out_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("f32_staging"),
                size: out_bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });

            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("f32_bg"),
                layout: &self.f32_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: dims_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: w_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: x_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: y_buf.as_entire_binding(),
                    },
                ],
            });

            self.dispatch_and_readback(&self.f32_pipeline, &bind_group, &y_buf, &staging, rows, out)
        }
    }
}

#[cfg(feature = "wgpu-vulkan")]
pub use imp::{probe, WgpuVulkanAccelerator};

#[cfg(not(feature = "wgpu-vulkan"))]
pub fn probe() -> AcceleratorStatus {
    AcceleratorStatus {
        kind: AcceleratorKind::WgpuVulkan,
        compiled_in: false,
        available: false,
        device_name: "disabled".to_string(),
        detail: "enable cargo feature `wgpu-vulkan` for Mali-G715 Vulkan / Metal GPU compute"
            .to_string(),
    }
}

#[cfg(all(test, feature = "wgpu-vulkan"))]
mod tests {
    use super::*;
    use crate::accel::ComputeAccelerator;

    #[test]
    fn wgpu_vulkan_f32_and_q8_matvec_match_cpu() -> Result<(), String> {
        let gpu = WgpuVulkanAccelerator::new()?;
        let rows = 64usize;
        let blocks_per_row = 4usize;
        let cols = blocks_per_row * 32;

        // 1. Dense f32 parity test
        let weights: Vec<f32> = (0..rows * cols)
            .map(|i| ((i % 17) as f32 - 8.0) * 0.05)
            .collect();
        let x: Vec<f32> = (0..cols).map(|i| ((i % 13) as f32 - 6.0) * 0.1).collect();
        let mut gpu_out = vec![0.0f32; rows];
        gpu.matvec_f32(&weights, rows, cols, &x, &mut gpu_out)?;

        for r in 0..rows {
            let expected: f32 = (0..cols).map(|c| weights[r * cols + c] * x[c]).sum();
            let diff = (gpu_out[r] - expected).abs();
            assert!(
                diff < 1e-4,
                "f32 row {r} mismatch: gpu={} expected={} diff={diff}",
                gpu_out[r],
                expected
            );
        }

        // 2. Quantized Q8_0 block-32 parity test
        let q_bytes: Vec<i8> = (0..rows * cols).map(|i| ((i % 127) as i8) - 63).collect();
        let scales: Vec<f32> = (0..rows * blocks_per_row)
            .map(|i| 0.01 + (i % 7) as f32 * 0.003)
            .collect();
        let mut q8_out = vec![0.0f32; rows];
        gpu.matvec_q8_block32(&q_bytes, &scales, rows, blocks_per_row, &x, &mut q8_out)?;

        for r in 0..rows {
            let mut expected = 0.0f32;
            for b in 0..blocks_per_row {
                let s = scales[r * blocks_per_row + b];
                let mut acc = 0.0f32;
                for k in 0..32 {
                    acc += q_bytes[r * cols + b * 32 + k] as f32 * x[b * 32 + k];
                }
                expected += acc * s;
            }
            let diff = (q8_out[r] - expected).abs();
            assert!(
                diff < 1e-3,
                "q8 row {r} mismatch: gpu={} expected={} diff={diff}",
                q8_out[r],
                expected
            );
        }
        Ok(())
    }
}
