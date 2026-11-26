// Step 6 of 8: subtract the forward-difference pressure gradient.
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
@group(0) @binding(1) var vel_in: texture_2d<f32>;
@group(0) @binding(2) var pressure: texture_2d<f32>;
@group(0) @binding(3) var vel_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(vel_in);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let n = vec2<i32>(dims);
    let p = vec2<i32>(gid.xy);
    let pc = textureLoad(pressure, p, 0).x;
    let px = textureLoad(pressure, wrap_cell(p + vec2<i32>(1, 0), n), 0).x - pc;
    let py = textureLoad(pressure, wrap_cell(p + vec2<i32>(0, 1), n), 0).x - pc;
    let v = textureLoad(vel_in, p, 0).xy - vec2<f32>(px, py);
    textureStore(vel_out, p, vec4<f32>(v, 0.0, 1.0));
}
