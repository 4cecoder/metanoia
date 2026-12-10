//! Pluggable hardware acceleration entrypoints for pure-Rust `metanoia-qwen`.
//!
//! Three execution tiers share one unified interface:
//! 1. **CPU SIMD (`CpuNeon`):** Always available. Adaptive `Q4`/`Q8` NEON `sdot` / AVX2+FMA
//!    with P-core thread pinning.
//! 2. **Mali / Universal GPU (`WgpuVulkan`):** Pure-Rust `wgpu` compute shaders targeting
//!    **Vulkan** (Android Mali-G715, Linux, Windows) and **Metal** (macOS), behind feature
//!    `wgpu-vulkan`.
//! 3. **Google Tensor G4 TPU (`TensorG4Tpu`):** AOT LiteRT / EdgeTPU delegate entrypoint
//!    for Pixel 9 / Tensor G4 (`tpu-litert` feature) with automatic fallback to GPU/CPU.

pub mod tensor_tpu;
pub mod wgpu_vulkan;

use serde::Serialize;

/// Supported hardware execution backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AcceleratorKind {
    CpuNeon,
    WgpuVulkan,
    TensorG4Tpu,
}

/// Live probe result for a single accelerator entrypoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcceleratorStatus {
    pub kind: AcceleratorKind,
    pub compiled_in: bool,
    pub available: bool,
    pub device_name: String,
    pub detail: String,
}

/// Unified report of all hardware entrypoints on the current machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcceleratorReport {
    pub preferred: AcceleratorKind,
    pub entries: Vec<AcceleratorStatus>,
}

/// Unified compute entrypoint implemented by GPU/TPU/CPU accelerators.
pub trait ComputeAccelerator: std::fmt::Debug + Send + Sync {
    fn kind(&self) -> AcceleratorKind;
    fn device_name(&self) -> &str;

    /// Dense single-row matrix-vector product: `y[r] = dot(W[r, ..], x)`.
    /// `weights` has row-major shape `[rows, cols]`, `x` has length `cols`, `out` has length `rows`.
    fn matvec_f32(
        &self,
        weights: &[f32],
        rows: usize,
        cols: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<(), String>;
}

/// Probes all three hardware entrypoints (CPU NEON, Mali/Vulkan `wgpu`, Tensor G4 TPU)
/// and selects the best available backend.
pub fn probe_accelerators() -> AcceleratorReport {
    let cpu = AcceleratorStatus {
        kind: AcceleratorKind::CpuNeon,
        compiled_in: true,
        available: true,
        device_name: crate::cpu::hardware_profile().soc,
        detail: crate::cpu::hardware_profile().backend,
    };
    let gpu = wgpu_vulkan::probe();
    let tpu = tensor_tpu::probe();

    let preferred = if tpu.available {
        AcceleratorKind::TensorG4Tpu
    } else if gpu.available {
        AcceleratorKind::WgpuVulkan
    } else {
        AcceleratorKind::CpuNeon
    };

    AcceleratorReport {
        preferred,
        entries: vec![tpu, gpu, cpu],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_always_reports_all_three_entrypoints() {
        let report = probe_accelerators();
        assert_eq!(report.entries.len(), 3);
        assert!(report
            .entries
            .iter()
            .any(|e| e.kind == AcceleratorKind::CpuNeon && e.available));
        assert!(report
            .entries
            .iter()
            .any(|e| e.kind == AcceleratorKind::WgpuVulkan));
        assert!(report
            .entries
            .iter()
            .any(|e| e.kind == AcceleratorKind::TensorG4Tpu));
    }
}
