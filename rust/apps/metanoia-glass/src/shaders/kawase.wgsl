// Dual Kawase blur: fs_down halves (5 taps), fs_up doubles (8 taps). Mirrors the classic
// Marius Bjorge (ARM) formulation.

struct KawaseUniform {
    texel: vec2<f32>,   // 1 / source size
    offset: f32,
    pad: f32,
};

@group(0) @binding(0) var<uniform> ku: KawaseUniform;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var src: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn s(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(src, samp, uv, 0.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4<f32> {
    let h = ku.texel * ku.offset;
    var c = s(in.uv) * 4.0;
    c += s(in.uv + vec2<f32>(-h.x, -h.y));
    c += s(in.uv + vec2<f32>(h.x, -h.y));
    c += s(in.uv + vec2<f32>(-h.x, h.y));
    c += s(in.uv + vec2<f32>(h.x, h.y));
    return c / 8.0;
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4<f32> {
    let h = ku.texel * ku.offset;
    var c = s(in.uv + vec2<f32>(-2.0 * h.x, 0.0));
    c += s(in.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    c += s(in.uv + vec2<f32>(0.0, 2.0 * h.y));
    c += s(in.uv + vec2<f32>(h.x, h.y)) * 2.0;
    c += s(in.uv + vec2<f32>(2.0 * h.x, 0.0));
    c += s(in.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    c += s(in.uv + vec2<f32>(0.0, -2.0 * h.y));
    c += s(in.uv + vec2<f32>(-h.x, -h.y)) * 2.0;
    return c / 12.0;
}
