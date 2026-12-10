//! Google Tensor G4 TPU AOT LiteRT delegate entrypoint (`tpu-litert` feature).
//!
//! Tensor G4's TPU executes Ahead-of-Time compiled INT4/INT8 `.tflite` subgraphs via Android's
//! LiteRT / EdgeTPU delegate (`liblitert_tensor_delegate.so` or `/dev/edgetpu*`).
//! This module provides:
//! - Zero-crash hardware probing on Pixel 9 / Tensor G4 devices
//! - Clean [`TpuSubgraphRunner`] entrypoint for plugging compiled Talker/UNet `.tflite` blocks
//!   directly into `metanoia-qwen`, while automatically falling back to `WgpuVulkan` -> `CpuNeon`
//!   when the delegate or `.tflite` artifact is not present.

use std::path::{Path, PathBuf};

use super::{AcceleratorKind, AcceleratorStatus};

/// Runtime handle for an AOT-compiled `.tflite` subgraph targeting the Tensor G4 TPU.
#[derive(Debug)]
pub struct TpuSubgraphRunner {
    model_path: PathBuf,
    delegate_path: Option<PathBuf>,
}

impl TpuSubgraphRunner {
    /// Validates the `.tflite` artifact and Tensor G4 TPU delegate presence.
    pub fn open(model_path: impl AsRef<Path>) -> Result<Self, String> {
        let path = model_path.as_ref().to_path_buf();
        if !path.is_file() {
            return Err(format!(
                "AOT LiteRT subgraph not found at {} (falling back to GPU/CPU)",
                path.display()
            ));
        }
        let delegate = detect_tpu_delegate_lib();
        if !cfg!(feature = "tpu-litert") {
            return Err(
                "cargo feature `tpu-litert` not enabled (falling back to GPU/CPU)".to_string(),
            );
        }
        if delegate.is_none() && !has_edgetpu_device() {
            return Err(
                "Google Tensor G4 TPU delegate/device not present on this host".to_string(),
            );
        }
        Ok(Self {
            model_path: path,
            delegate_path: delegate,
        })
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    pub fn delegate_path(&self) -> Option<&Path> {
        self.delegate_path.as_deref()
    }
}

fn has_edgetpu_device() -> bool {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        Path::new("/dev/edgetpu").exists()
            || Path::new("/dev/edgetpu-soc").exists()
            || Path::new("/dev/abrolhos").exists()
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    {
        false
    }
}

fn detect_tpu_delegate_lib() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let candidates = [
            "/vendor/lib64/liblitert_tensor_delegate.so",
            "/vendor/lib64/libedgetpu_dba.google.so",
            "/vendor/lib64/libedgetpu_client.google.so",
            "/system/lib64/liblitert_tensor_delegate.so",
        ];
        candidates.iter().map(PathBuf::from).find(|p| p.is_file())
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// Probes whether Google Tensor G4 TPU hardware & LiteRT delegate are present on this device.
pub fn probe() -> AcceleratorStatus {
    let compiled_in = cfg!(feature = "tpu-litert");
    let dev = has_edgetpu_device();
    let lib = detect_tpu_delegate_lib();
    let available = compiled_in && (dev || lib.is_some());

    let device_name = if dev || lib.is_some() {
        "Google Tensor G4 TPU".to_string()
    } else {
        "none".to_string()
    };

    let detail = if available {
        format!(
            "Tensor TPU ready (delegate: {})",
            lib.map_or_else(|| "/dev/edgetpu".to_string(), |p| p.display().to_string())
        )
    } else if !compiled_in {
        "enable cargo feature `tpu-litert` + ship AOT .tflite subgraphs for Pixel Tensor G4 TPU"
            .to_string()
    } else {
        "no /dev/edgetpu or LiteRT Tensor delegate found; using WgpuVulkan / CpuNeon fallback"
            .to_string()
    };

    AcceleratorStatus {
        kind: AcceleratorKind::TensorG4Tpu,
        compiled_in,
        available,
        device_name,
        detail,
    }
}
