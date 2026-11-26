// Glass panels: one instance per rounded rect. Refraction from the fluid velocity plus an
// edge lens bulge, frosted blur from the Kawase chain, +-1 px chromatic aberration at the
// edge, Fresnel rim (glass.edge) and inner shadow.

struct RenderUniform {
    screen: vec2<f32>,
    sim_size: vec2<f32>,
    time: f32,
    mode: f32,
    refraction: f32,
    blur_mix: f32,
    edge: vec4<f32>,
    fill: vec4<f32>,
    extra: vec4<f32>,
};

struct Panel {
    rect: vec4<f32>,     // min.xy, max.xy in physical pixels
    radius: f32,
    strength: f32,
    pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> ru: RenderUniform;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var blur_tex: texture_2d<f32>;
@group(0) @binding(4) var vel_tex: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> panels: array<Panel>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) @interpolate(flat) inst: u32,
};

const MARGIN: f32 = 16.0;

@vertex
fn vs_panel(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let p = panels[ii];
    let lo = p.rect.xy - vec2<f32>(MARGIN);
    let hi = p.rect.zw + vec2<f32>(MARGIN);
    let px = mix(lo, hi, corners[vi]);
    var out: VsOut;
    out.pos = vec4<f32>(px.x / ru.screen.x * 2.0 - 1.0, 1.0 - px.y / ru.screen.y * 2.0, 0.0, 1.0);
    out.px = px;
    out.inst = ii;
    return out;
}

fn sd_round_box(p: vec2<f32>, hs: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - hs + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_panel(in: VsOut) -> @location(0) vec4<f32> {
    let pnl = panels[in.inst];
    let center = (pnl.rect.xy + pnl.rect.zw) * 0.5;
    let hs = (pnl.rect.zw - pnl.rect.xy) * 0.5;
    let r = min(pnl.radius, min(hs.x, hs.y));
    let local = in.px - center;
    let sd = sd_round_box(local, hs, r);
    let aa = clamp(0.5 - sd, 0.0, 1.0);
    if (aa <= 0.0) {
        discard;
    }
    // Outward unit normal from the SDF gradient.
    let gx = sd_round_box(local + vec2<f32>(1.0, 0.0), hs, r) - sd_round_box(local - vec2<f32>(1.0, 0.0), hs, r);
    let gy = sd_round_box(local + vec2<f32>(0.0, 1.0), hs, r) - sd_round_box(local - vec2<f32>(0.0, 1.0), hs, r);
    let n = normalize(vec2<f32>(gx, gy) + vec2<f32>(1e-6, 0.0));

    let inside = clamp(-sd, 0.0, 40.0);
    // Edge lens: pixels near the rim are pulled toward the centre.
    let bulge = pow(1.0 - clamp(inside / 18.0, 0.0, 1.0), 2.0);
    var offset = -n * bulge * 10.0 * pnl.strength * ru.refraction;
    // Fluid refraction: velocity (cells/s) scaled to pixels, clamped.
    let uv0 = in.px / ru.screen;
    let vel = textureSampleLevel(vel_tex, samp, uv0, 0.0).xy;
    let cell_px = ru.screen / ru.sim_size;
    offset += clamp(vel * cell_px * 0.05, vec2<f32>(-24.0), vec2<f32>(24.0)) * ru.refraction * pnl.strength;

    let suv = (in.px + offset) / ru.screen;
    let sharp = textureSampleLevel(scene, samp, suv, 0.0).rgb;
    // Chromatic aberration: 1 px channel split, only near the edge.
    let ca = (1.0 - smoothstep(0.0, 6.0, inside)) / ru.screen;
    let dir = n * ca;
    let br = textureSampleLevel(blur_tex, samp, suv + dir, 0.0).r;
    let bg = textureSampleLevel(blur_tex, samp, suv, 0.0).g;
    let bb = textureSampleLevel(blur_tex, samp, suv - dir, 0.0).b;
    let frosted = vec3<f32>(br, bg, bb);
    var col = mix(sharp, frosted, ru.blur_mix);
    // Tint (glass.fill).
    col = mix(col, ru.fill.rgb, ru.fill.a);
    // Fresnel-style rim light (glass.edge), brightest at the edge, lit from top-left.
    let rim = exp(-inside / 2.5);
    let light = max(dot(n, normalize(vec2<f32>(-0.4, -1.0))), 0.0);
    col += ru.edge.rgb * ru.edge.a * rim * (0.6 + 0.8 * light) * 2.0;
    // Inner shadow.
    col *= 1.0 - (1.0 - smoothstep(0.0, 10.0, inside)) * 0.12;
    // Premultiplied output for PREMULTIPLIED_ALPHA_BLENDING.
    return vec4<f32>(col * aa, aa);
}
