// Step 3b of 8: vorticity confinement force eps * (N x w), N = grad|w| / |grad|w||.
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
@group(0) @binding(2) var curl: texture_2d<f32>;
@group(0) @binding(3) var vel_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(vel_in);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let n = vec2<i32>(dims);
    let p = vec2<i32>(gid.xy);
    let wr = abs(textureLoad(curl, wrap_cell(p + vec2<i32>(1, 0), n), 0).x);
    let wl = abs(textureLoad(curl, wrap_cell(p - vec2<i32>(1, 0), n), 0).x);
    let wt = abs(textureLoad(curl, wrap_cell(p + vec2<i32>(0, 1), n), 0).x);
    let wb = abs(textureLoad(curl, wrap_cell(p - vec2<i32>(0, 1), n), 0).x);
    let gx = 0.5 * (wr - wl);
    let gy = 0.5 * (wt - wb);
    let len = sqrt(gx * gx + gy * gy) + 1e-6;
    let nx = gx / len;
    let ny = gy / len;
    let w = textureLoad(curl, p, 0).x;
    var v = textureLoad(vel_in, p, 0).xy;
    v.x += u.dt * u.vorticity * ny * w;
    v.y -= u.dt * u.vorticity * nx * w;
    textureStore(vel_out, p, vec4<f32>(v, 0.0, 1.0));
}
