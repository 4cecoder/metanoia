// Step 5 of 8: one weighted Jacobi sweep (omega = 0.8, see sim_cpu::JACOBI_WEIGHT) for
// Lap p = div. Dispatched N times, ping-ponging pressure.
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
@group(0) @binding(1) var p_in: texture_2d<f32>;
@group(0) @binding(2) var div: texture_2d<f32>;
@group(0) @binding(3) var p_out: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(p_in);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let n = vec2<i32>(dims);
    let p = vec2<i32>(gid.xy);
    let sum = textureLoad(p_in, wrap_cell(p - vec2<i32>(1, 0), n), 0).x
        + textureLoad(p_in, wrap_cell(p + vec2<i32>(1, 0), n), 0).x
        + textureLoad(p_in, wrap_cell(p - vec2<i32>(0, 1), n), 0).x
        + textureLoad(p_in, wrap_cell(p + vec2<i32>(0, 1), n), 0).x;
    let d = textureLoad(div, p, 0).x;
    let centre = textureLoad(p_in, p, 0).x;
    let tgt = 0.25 * (sum - d);
    let out_p = centre + 0.8 * (tgt - centre);
    textureStore(p_out, p, vec4<f32>(out_p, 0.0, 0.0, 1.0));
}
