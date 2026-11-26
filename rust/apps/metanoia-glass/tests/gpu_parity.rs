#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! GPU vs CPU: 10 solver steps on a 32x32 grid must agree within 1e-2. Ignored by default
//! because it needs a GPU adapter: `cargo test -p metanoia-glass -- --ignored`.
//!
//! The CPU reference runs with `with_f16_storage()` because the GPU stores velocity and dye
//! in `rgba16float`. Without that rounding the solver drifts about 1e-2 over 10 steps; with
//! it, the remaining difference is f32 arithmetic order (about 1e-5).

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use egui_wgpu::wgpu;
use metanoia_glass::gpu::{GpuSim, StepDesc};
use metanoia_glass::sim_cpu::{Fluid, SimParams, Splat};

/// Polls a future to completion on the current thread. wgpu's native adapter and device
/// requests resolve without an external reactor.
fn block_on<F: Future>(fut: F) -> F::Output {
    let mut fut = pin!(fut);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

fn gpu_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .ok()?;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

#[test]
#[ignore = "needs a GPU adapter"]
fn gpu_matches_cpu_after_ten_steps() {
    let Some((device, queue)) = gpu_device() else {
        eprintln!("gpu_parity: no GPU adapter available, skipping");
        return;
    };
    let params = SimParams {
        ambient: 12.0,
        ..SimParams::default()
    };
    let splat = Splat {
        pos: [16.0, 16.0],
        radius: 3.0,
        vel: [2.0, 0.0],
        dye: [0.2, 0.3, 0.4],
    };

    // CPU reference, with rgba16float storage rounding.
    let mut cpu = Fluid::new(32, 32).unwrap().with_f16_storage();
    cpu.add_splat(&splat);
    for _ in 0..10 {
        cpu.step(&params);
    }

    // GPU: same inputs. The splat goes into step 0 only. Batches respect the per-frame cap,
    // and each batch is submitted before the next writes its uniforms.
    let mut gpu = GpuSim::new(&device, 32, 32).unwrap();
    let steps: Vec<StepDesc> = (0..10)
        .map(|k| StepDesc {
            params,
            splat: (k == 0).then_some(splat),
            time: k as f32 * params.dt,
        })
        .collect();
    for batch in steps.chunks(5) {
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("parity"),
        });
        gpu.run(&queue, &mut enc, batch).unwrap();
        queue.submit(Some(enc.finish()));
    }
    let got = gpu.read_velocity(&device, &queue).unwrap();

    let want = cpu.velocity();
    assert_eq!(got.len(), want.len());
    let mut worst = 0.0_f32;
    for (g, c) in got.iter().zip(want) {
        worst = worst.max((g[0] - c[0]).abs()).max((g[1] - c[1]).abs());
    }
    let peak = want
        .iter()
        .fold(0.0_f32, |m, v| m.max(v[0].abs()).max(v[1].abs()));
    eprintln!("gpu_parity: max |gpu - cpu| = {worst:e} (peak |v| = {peak:e})");
    assert!(worst < 1e-2, "max |gpu - cpu| = {worst}");
    // The field must actually have moved, or the comparison proves nothing.
    assert!(cpu.kinetic_energy() > 1e-3);
}
