#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Every embedded WGSL module must parse and validate with the naga version wgpu uses.

use egui_wgpu::wgpu::naga;

fn validate(name: &str, source: &str) {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(m) => m,
        Err(e) => panic!("{name}: WGSL parse error:\n{}", e.emit_to_string(source)),
    };
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    if let Err(e) = validator.validate(&module) {
        panic!(
            "{name}: WGSL validation error:\n{}",
            e.emit_to_string(source)
        );
    }
}

#[test]
fn compute_shaders_validate() {
    validate("splat.wgsl", include_str!("../src/shaders/splat.wgsl"));
    validate(
        "advect_vel.wgsl",
        include_str!("../src/shaders/advect_vel.wgsl"),
    );
    validate(
        "advect_dye.wgsl",
        include_str!("../src/shaders/advect_dye.wgsl"),
    );
    validate(
        "vorticity_curl.wgsl",
        include_str!("../src/shaders/vorticity_curl.wgsl"),
    );
    validate(
        "vorticity_confine.wgsl",
        include_str!("../src/shaders/vorticity_confine.wgsl"),
    );
    validate(
        "divergence.wgsl",
        include_str!("../src/shaders/divergence.wgsl"),
    );
    validate("jacobi.wgsl", include_str!("../src/shaders/jacobi.wgsl"));
    validate("project.wgsl", include_str!("../src/shaders/project.wgsl"));
}

#[test]
fn render_shaders_validate() {
    validate(
        "composite.wgsl",
        include_str!("../src/shaders/composite.wgsl"),
    );
    validate("blit.wgsl", include_str!("../src/shaders/blit.wgsl"));
    validate("kawase.wgsl", include_str!("../src/shaders/kawase.wgsl"));
    validate("glass.wgsl", include_str!("../src/shaders/glass.wgsl"));
}
