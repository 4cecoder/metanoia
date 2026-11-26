// Glass panels: one instance per rounded rect, "Panels v2" in docs/DESIGN_SYSTEM.md.
// Clear core: a light frosted blur with a vertical tint gradient, undistorted in the centre.
// Bevel only (a 14 px rim band): lens bulge, fluid refraction and +-1 px chromatic split.
// Edges: 1 px specular top edge, hairline rim, 1 px inner glow 12 px inset, Fresnel rim.
// Outside the rect: layered shadow (0 12 32 and 0 1 2), longer at deeper depth levels.

struct RenderUniform {
    screen: vec2<f32>,
    sim_size: vec2<f32>,
    time: f32,
    mode: f32,
    refraction: f32,
    blur_mix: f32,
    edge: vec4<f32>,    // glass.edge: rim and specular colour
    fill: vec4<f32>,    // tint at the top of the card
    extra: vec4<f32>,   // tint at the bottom of the card
};

struct Panel {
    rect: vec4<f32>,     // min.xy, max.xy in physical pixels
    radius: f32,
    strength: f32,
    depth: f32,          // z1..z4 as 0..3
    pad: f32,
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

// Room for the outer shadow around each panel (0 12 32 at z4 reaches about 40 px).
const MARGIN: f32 = 48.0;
// Refraction and chromatic split are confined to this rim band (points in physical px).
const BEVEL: f32 = 14.0;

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

// Outer shadow only: returns premultiplied black with the layered 0 12 32 and 0 1 2 alpha.
fn shadow(local: vec2<f32>, hs: vec2<f32>, r: f32, lift: f32) -> vec4<f32> {
    let soft_sd = sd_round_box(local - vec2<f32>(0.0, 12.0 * lift), hs, r);
    let soft = 0.45 * (1.0 - smoothstep(-6.0, 32.0 * lift, soft_sd));
    let contact_sd = sd_round_box(local - vec2<f32>(0.0, 1.0), hs, r);
    let contact = 0.6 * (1.0 - smoothstep(-1.0, 2.0, contact_sd));
    let a = 1.0 - (1.0 - soft) * (1.0 - contact);
    return vec4<f32>(0.0, 0.0, 0.0, a);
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
    let lift = 1.0 + 0.35 * pnl.depth;
    if (aa <= 0.0) {
        return shadow(local, hs, r, lift);
    }

    // Outward unit normal from the SDF gradient.
    let gx = sd_round_box(local + vec2<f32>(1.0, 0.0), hs, r) - sd_round_box(local - vec2<f32>(1.0, 0.0), hs, r);
    let gy = sd_round_box(local + vec2<f32>(0.0, 1.0), hs, r) - sd_round_box(local - vec2<f32>(0.0, 1.0), hs, r);
    let n = normalize(vec2<f32>(gx, gy) + vec2<f32>(1e-6, 0.0));

    let inside = clamp(-sd, 0.0, 40.0);
    // Bevel mask: 1 at the rim, 0 from BEVEL px inward. The centre is never distorted.
    let bevel = 1.0 - smoothstep(BEVEL - 4.0, BEVEL, inside);

    // Edge lens: the rim is pulled toward the centre.
    let bulge = pow(1.0 - clamp(inside / BEVEL, 0.0, 1.0), 2.0);
    var offset = -n * bulge * 10.0 * pnl.strength * ru.refraction;
    // Fluid refraction at the bevel only: velocity (cells/s) scaled to pixels, clamped.
    let uv0 = in.px / ru.screen;
    let vel = textureSampleLevel(vel_tex, samp, uv0, 0.0).xy;
    let cell_px = ru.screen / ru.sim_size;
    offset += bevel * clamp(vel * cell_px * 0.05, vec2<f32>(-24.0), vec2<f32>(24.0)) * ru.refraction * pnl.strength;

    let suv = (in.px + offset) / ru.screen;
    let sharp = textureSampleLevel(scene, samp, suv, 0.0).rgb;
    // Chromatic aberration: a 1 px channel split, bevel only.
    let ca = bevel / ru.screen;
    let dir = n * ca;
    let br = textureSampleLevel(blur_tex, samp, suv + dir, 0.0).r;
    let bg = textureSampleLevel(blur_tex, samp, suv, 0.0).g;
    let bb = textureSampleLevel(blur_tex, samp, suv - dir, 0.0).b;
    let frosted = vec3<f32>(br, bg, bb);
    var col = mix(sharp, frosted, ru.blur_mix);

    // Clear core: a vertical tint gradient (top to bottom), each depth level adds 4% opacity.
    let t = clamp((in.px.y - pnl.rect.y) / max(pnl.rect.w - pnl.rect.y, 1.0), 0.0, 1.0);
    let tint = mix(ru.fill, ru.extra, t);
    let tint_a = clamp(tint.a + 0.04 * pnl.depth, 0.0, 1.0);
    col = mix(col, tint.rgb, tint_a);

    // Fresnel rim light (glass.edge), brightest at the bevel.
    let rim = exp(-inside / 2.5);
    let light = max(dot(n, normalize(vec2<f32>(-0.4, -1.0))), 0.0);
    col += ru.edge.rgb * ru.edge.a * rim * (0.6 + 0.8 * light) * 1.5;

    // 1 px specular top edge: accent at the left, transparent at 60% of the width.
    let top_facing = clamp(-n.y, 0.0, 1.0);
    let across = clamp(1.0 - (in.px.x - pnl.rect.x) / max(0.6 * (pnl.rect.z - pnl.rect.x), 1.0), 0.0, 1.0);
    let spec = (1.0 - smoothstep(0.0, 1.2, inside)) * pow(top_facing, 4.0) * across * 0.55;
    col = mix(col, ru.edge.rgb, spec);

    // Hairline rim (rgba(200,215,255,0.10)) and the 1 px inner glow 12 px inset (accent, 0.08).
    let hair = (1.0 - smoothstep(0.0, 1.0, inside)) * 0.10;
    col = mix(col, vec3<f32>(200.0, 215.0, 255.0) / 255.0, hair);
    let glow = (1.0 - smoothstep(0.0, 1.0, abs(inside - 12.0))) * 0.08;
    col = mix(col, ru.edge.rgb, glow);

    // Inner shadow.
    col *= 1.0 - (1.0 - smoothstep(0.0, 10.0, inside)) * 0.12;
    // Premultiplied output for PREMULTIPLIED_ALPHA_BLENDING.
    return vec4<f32>(col * aa, aa);
}
