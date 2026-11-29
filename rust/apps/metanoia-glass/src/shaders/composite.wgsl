// Background composite, rendered into the offscreen scene texture (blit.wgsl copies it).
// Colours are the DESIGN_SYSTEM.md tokens: bg.deep #0b0d1a, bg.base #11131f,
// accent #7dcfff, accent.teal #4fd6be, accent.blue #82aaff.

struct RenderUniform {
    screen: vec2<f32>,
    sim_size: vec2<f32>,
    time: f32,
    mode: f32,          // 0 = off (flat), 1 = static aurora, 2 = fluid dye aurora
    refraction: f32,
    blur_mix: f32,
    edge: vec4<f32>,    // glass.edge
    fill: vec4<f32>,    // glass.fill
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> ru: RenderUniform;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var dye_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Fullscreen triangle; uv runs 0..1 with v = 0 at the top row.
@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn blob(uv: vec2<f32>, c: vec2<f32>, aspect: f32, r: f32) -> f32 {
    let d = (uv - c) * vec2<f32>(aspect, 1.0);
    return exp(-dot(d, d) / (r * r));
}

@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    let deep = vec3<f32>(11.0, 13.0, 26.0) / 255.0;
    let base = vec3<f32>(17.0, 19.0, 31.0) / 255.0;
    let teal = vec3<f32>(79.0, 214.0, 190.0) / 255.0;
    let cyan = vec3<f32>(125.0, 207.0, 255.0) / 255.0;
    let blue = vec3<f32>(130.0, 170.0, 255.0) / 255.0;
    let uv = in.uv;
    var col = mix(deep, base, clamp(uv.y * 0.8 + uv.x * 0.2, 0.0, 1.0));
    if (ru.mode < 0.5) {
        return vec4<f32>(col, 1.0);
    }
    let aspect = ru.screen.x / max(ru.screen.y, 1.0);
    let t = ru.time;
    let c1 = vec2<f32>(0.25 + 0.08 * sin(t * 0.07), 0.30 + 0.05 * cos(t * 0.05));
    let c2 = vec2<f32>(0.78 + 0.07 * cos(t * 0.06), 0.70 + 0.06 * sin(t * 0.08));
    let c3 = vec2<f32>(0.55 + 0.05 * sin(t * 0.04), 0.15 + 0.03 * cos(t * 0.09));
    col += teal * blob(uv, c1, aspect, 0.35) * 0.10;
    col += blue * blob(uv, c2, aspect, 0.40) * 0.10;
    col += cyan * blob(uv, c3, aspect, 0.25) * 0.06;
    if (ru.mode > 1.5) {
        // Fluid mode: dye tints the field. Dye is sampled at sim resolution. The ambient
        // contribution is capped at 18% so the fluid never competes with the text.
        let dye = textureSampleLevel(dye_tex, samp, uv, 0.0).rgb;
        col += min(dye * 0.9, vec3<f32>(0.18));
    }
    // 3% film grain against banding.
    let grain = fract(sin(dot(in.pos.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5;
    col += grain * 0.03;
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
