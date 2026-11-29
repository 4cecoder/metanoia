// Step 1 of 8: pointer splat, then drag and ambient forcing. Mirrors Fluid::add_splat
// followed by the forcing block in Fluid::step.
struct SimUniform {
    grid_w: f32, grid_h: f32, dt: f32, vorticity: f32,
    dissipation: f32, ambient: f32, drag: f32, time: f32,
    splat_on: f32, splat_x: f32, splat_y: f32, splat_r: f32,
    splat_vx: f32, splat_vy: f32, splat_dr: f32, splat_dg: f32,
    splat_db: f32, pad0: f32, pad1: f32, pad2: f32,
};

@group(0) @binding(0) var<uniform> u: SimUniform;
@group(0) @binding(1) var vel_in: texture_2d<f32>;
@group(0) @binding(2) var dye_in: texture_2d<f32>;
@group(0) @binding(3) var vel_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var dye_out: texture_storage_2d<rgba16float, write>;

fn ambient_force(x: f32, y: f32, t: f32, w: f32, h: f32, amp: f32) -> vec2<f32> {
    let tau = 6.283185307179586;
    let kx = tau / w;
    let ky = tau / h;
    let sx = sin(kx * x + t * 0.35);
    let cx = cos(kx * x + t * 0.35);
    let sy = sin(ky * 2.0 * y - t * 0.25);
    let cy = cos(ky * 2.0 * y - t * 0.25);
    let dpsi_dx = kx * cx * cy;
    let dpsi_dy = -2.0 * ky * sx * sy;
    return amp * vec2<f32>(dpsi_dy, -dpsi_dx);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(vel_in);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    let p = vec2<i32>(gid.xy);
    let x = f32(gid.x);
    let y = f32(gid.y);
    var v = textureLoad(vel_in, p, 0).xy;
    var d = textureLoad(dye_in, p, 0).rgb;
    if (u.splat_on > 0.5) {
        let c = vec2<f32>(u.splat_x, u.splat_y);
        let r = max(u.splat_r, 0.5);
        let dd = vec2<f32>(x, y) - c;
        let w = exp(-dot(dd, dd) / (r * r));
        v += vec2<f32>(u.splat_vx, u.splat_vy) * w;
        d += vec3<f32>(u.splat_dr, u.splat_dg, u.splat_db) * w;
    }
    let damp = max(1.0 - u.dt * u.drag, 0.0);
    let f = ambient_force(x, y, u.time, u.grid_w, u.grid_h, u.ambient);
    v = v * damp + u.dt * f;
    textureStore(vel_out, p, vec4<f32>(v, 0.0, 1.0));
    textureStore(dye_out, p, vec4<f32>(d, 1.0));
}
