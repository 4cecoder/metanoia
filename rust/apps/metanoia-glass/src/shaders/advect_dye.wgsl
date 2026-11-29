// Step 8 of 8: dye advection by the projected velocity, with dissipation.
struct SimUniform {
    grid_w: f32, grid_h: f32, dt: f32, vorticity: f32,
    dissipation: f32, ambient: f32, drag: f32, time: f32,
    splat_on: f32, splat_x: f32, splat_y: f32, splat_r: f32,
    splat_vx: f32, splat_vy: f32, splat_dr: f32, splat_dg: f32,
    splat_db: f32, pad0: f32, pad1: f32, pad2: f32,
};

@group(0) @binding(0) var<uniform> u: SimUniform;
@group(0) @binding(1) var vel: texture_2d<f32>;
@group(0) @binding(2) var dye_src: texture_2d<f32>;
@group(0) @binding(3) var dye_dst: texture_storage_2d<rgba16float, write>;

fn wrap_cell(p: vec2<i32>, n: vec2<i32>) -> vec2<i32> {
    return (p % n + n) % n;
}

// Explicit periodic bilinear fetch, matching Fluid::bilerp. Hardware filtering is avoided
// because its 8-bit subtexel weights make GPU and CPU drift apart.
fn bilerp(src: texture_2d<f32>, back: vec2<f32>) -> vec4<f32> {
    let n = vec2<i32>(textureDimensions(src));
    let f0 = floor(back);
    let fr = back - f0;
    let i0 = vec2<i32>(f0);
    let c00 = textureLoad(src, wrap_cell(i0, n), 0);
    let c10 = textureLoad(src, wrap_cell(i0 + vec2<i32>(1, 0), n), 0);
    let c01 = textureLoad(src, wrap_cell(i0 + vec2<i32>(0, 1), n), 0);
    let c11 = textureLoad(src, wrap_cell(i0 + vec2<i32>(1, 1), n), 0);
    return mix(mix(c00, c10, fr.x), mix(c01, c11, fr.x), fr.y);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(dye_src);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let p = vec2<i32>(gid.xy);
    let v = textureLoad(vel, p, 0).xy;
    let back = vec2<f32>(gid.xy) - u.dt * v;
    let c = bilerp(dye_src, back).rgb * u.dissipation;
    textureStore(dye_dst, p, vec4<f32>(c, 1.0));
}
