#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Public configuration and sizing rules that need no GPU.

use metanoia_glass::sim_cpu::{ambient_force, Fluid, SimParams};
use metanoia_glass::{GlassConfig, GlassError, Quality};

#[test]
fn default_config_matches_spec() {
    let c = GlassConfig::default();
    assert_eq!(c.quality, Quality::Fluid);
    assert!(!c.reduce_motion);
    assert_eq!(c.sim_scale, 0.25);
    assert_eq!(c.jacobi_iters, 20);
    assert!(c.validate().is_ok());
}

#[test]
fn config_rejects_out_of_range_values() {
    let base = GlassConfig::default();
    let bad = [
        GlassConfig {
            sim_scale: 0.0,
            ..base
        },
        GlassConfig {
            sim_scale: 1.5,
            ..base
        },
        GlassConfig {
            jacobi_iters: 0,
            ..base
        },
        GlassConfig {
            jacobi_iters: 500,
            ..base
        },
        GlassConfig {
            refraction: -1.0,
            ..base
        },
        GlassConfig {
            blur_radius: f32::NAN,
            ..base
        },
    ];
    for c in bad {
        match c.validate() {
            Err(GlassError::InvalidConfig(_)) => {}
            other => panic!("{c:?} should be rejected, got {other:?}"),
        }
    }
}

#[test]
fn fluid_rejects_tiny_or_huge_grids() {
    assert!(matches!(
        Fluid::new(3, 16),
        Err(GlassError::InvalidConfig(_))
    ));
    assert!(matches!(
        Fluid::new(16, 5000),
        Err(GlassError::InvalidConfig(_))
    ));
}

#[test]
fn default_sim_params_are_the_spec_values() {
    let p = SimParams::default();
    assert!((p.dt - 1.0 / 60.0).abs() < 1e-7);
    assert_eq!(p.vorticity, 0.3);
    assert_eq!(p.jacobi_iters, 20);
    assert_eq!(p.dye_dissipation, 0.995);
}

#[test]
fn ambient_force_is_zero_at_zero_amplitude() {
    assert_eq!(ambient_force(3.0, 4.0, 1.0, 32, 32, 0.0), [0.0, 0.0]);
}

#[test]
fn glass_repaints_only_as_often_as_it_needs() {
    use metanoia_glass::{repaint_policy, Quality, AMBIENT_FRAME};
    use std::time::Duration;
    // Interacting: full rate.
    assert_eq!(
        repaint_policy(Quality::Fluid, false, true, true),
        Some(Duration::ZERO)
    );
    // Idle fluid drift: throttled, not the display rate (was a full core while idle).
    assert_eq!(
        repaint_policy(Quality::Fluid, false, false, true),
        Some(AMBIENT_FRAME)
    );
    // Reduce motion, idle: stops.
    assert_eq!(repaint_policy(Quality::Fluid, true, false, true), None);
    // Background window: never animates.
    assert_eq!(repaint_policy(Quality::Fluid, false, true, false), None);
    // Static only animates while touched; Off never.
    assert_eq!(repaint_policy(Quality::Static, false, false, true), None);
    assert_eq!(
        repaint_policy(Quality::Static, false, true, true),
        Some(Duration::ZERO)
    );
    assert_eq!(repaint_policy(Quality::Off, false, true, true), None);
}
