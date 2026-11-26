// Step 3 of 8: scalar curl w = dv/dx - du/dy (central differences, periodic).
struct SimUniform {
    grid_w: f32, grid_h: f32, dt: f32, vorticity: f32,
    dissipation: f32, ambient: f32, drag: f32, time: f32,
    splat_on: f32, splat_x: f32, splat_y: f32, splat_r: f32,
    splat_vx: f32, splat_vy: f32, splat_dr: f32, splat_dg: f32,
    splat_db: f32, pad0: f32, pad1: f32, pad2: f32,
};

fn wrap_cell(p: vec2<i32>, n: vec2<i32>) -> vec2<i32> {
    return (p % n + n) % n;
}

@group(0) @binding(0) var<uniform> u: SimUniform;
@group(0) @binding(1) var vel: texture_2d<f32>;
@group(0) @binding(2) var curl_out: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(vel);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let n = vec2<i32>(dims);
    let p = vec2<i32>(gid.xy);
    let r = textureLoad(vel, wrap_cell(p + vec2<i32>(1, 0), n), 0).xy;
    let l = textureLoad(vel, wrap_cell(p - vec2<i32>(1, 0), n), 0).xy;
    let t = textureLoad(vel, wrap_cell(p + vec2<i32>(0, 1), n), 0).xy;
    let b = textureLoad(vel, wrap_cell(p - vec2<i32>(0, 1), n), 0).xy;
    let w = 0.5 * (r.y - l.y) - 0.5 * (t.x - b.x);
    textureStore(curl_out, p, vec4<f32>(w, 0.0, 0.0, 1.0));
}
