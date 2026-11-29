//! Physically based glass optics: the CPU reference for `shaders/glass.wgsl`.
//!
//! Model (the maths behind Apple-style "liquid glass"):
//!
//! 1. **Shape**: a rounded-rect signed distance field; `inside` is the distance from the edge
//!    inward, in pixels.
//! 2. **Surface height**: flat in the core, a convex squircle bevel of width `B` at the rim:
//!    `h(x) = (1 - (1 - x)^4)^(1/4)` with `x = inside / B` in `[0, 1]`. The core never distorts;
//!    the rim magnifies and pinches.
//! 3. **Normal**: from the height slope. With `n` the outward 2-D edge normal and
//!    `s = h'(x) * T / B` (T = glass thickness in px), the 3-D surface normal is
//!    `normalize(n * s, 1)`.
//! 4. **Snell's law**: a straight-down view ray `I = (0, 0, -1)` refracts through the surface
//!    (`eta = 1 / ior`). The backdrop is sampled where the refracted ray meets the plane under the
//!    glass: `offset = t.xy / -t.z * depth`, `depth = T * h(x) + base`. The ray bends away from the
//!    outward normal, so the rim samples content from further inside (a magnifying lens edge).
//! 5. **Dispersion**: per-channel IOR (R < G < B) gives a faint spectral fringe at the rim only.
//! 6. **Fresnel**: Schlick, `F = F0 + (1 - F0)(1 - cos theta)^5`, `F0 = 0.04` for glass; drives the
//!    rim highlight together with a Blinn-Phong specular from a key light.
//!
//! Keep the constants and formulas here and in `glass.wgsl` in sync; `tests` pins the behaviour.

/// Index of refraction for the green channel (crown glass).
pub const IOR_G: f32 = 1.50;
/// Red bends least, blue most (normal dispersion). Exaggerated slightly so it reads at 1x.
pub const IOR_R: f32 = 1.48;
pub const IOR_B: f32 = 1.53;
/// Schlick F0 for an air/glass interface: ((1 - 1.5) / (1 + 1.5))^2.
pub const F0: f32 = 0.04;

/// Squircle bevel height in `[0, 1]` for `x = inside / bevel`, clamped.
pub fn height(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    (1.0 - (1.0 - x).powi(4)).max(0.0).powf(0.25)
}

/// `dh/dx`. Infinite at the very edge, so it is capped (a vertical wall would refract to
/// nowhere; real glass has a tiny chamfer).
pub fn slope(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let u = 1.0 - x;
    let inner = (1.0 - u.powi(4)).max(1e-4);
    (u.powi(3) * inner.powf(-0.75)).min(8.0)
}

/// Refracts `i` through a surface with unit normal `n` (pointing toward the viewer), ratio `eta`.
/// Same contract as WGSL/GLSL `refract`. Returns zero on total internal reflection.
pub fn refract(i: [f32; 3], n: [f32; 3], eta: f32) -> [f32; 3] {
    let d = dot(n, i);
    let k = 1.0 - eta * eta * (1.0 - d * d);
    if k < 0.0 {
        return [0.0; 3];
    }
    let a = eta * d + k.sqrt();
    [
        eta * i[0] - a * n[0],
        eta * i[1] - a * n[1],
        eta * i[2] - a * n[2],
    ]
}

/// Backdrop sample offset in pixels for one channel.
///
/// `edge_n` is the outward 2-D unit normal of the shape, `inside` the distance from the edge (px),
/// `bevel` the bevel width (px), `thickness` the glass thickness (px), `ior` the channel's index.
pub fn displacement(
    edge_n: [f32; 2],
    inside: f32,
    bevel: f32,
    thickness: f32,
    ior: f32,
) -> [f32; 2] {
    let bevel = bevel.max(1.0);
    let x = inside / bevel;
    if x >= 1.0 {
        return [0.0, 0.0];
    }
    let s = slope(x) * thickness / bevel;
    let n = normalize([edge_n[0] * s, edge_n[1] * s, 1.0]);
    let t = refract([0.0, 0.0, -1.0], n, 1.0 / ior);
    if t[2] >= -1e-4 {
        return [0.0, 0.0];
    }
    let depth = thickness * height(x) + 0.25 * thickness;
    [t[0] / -t[2] * depth, t[1] / -t[2] * depth]
}

/// Schlick's Fresnel reflectance for `cos_theta = dot(normal, view)`.
pub fn fresnel(cos_theta: f32) -> f32 {
    F0 + (1.0 - F0) * (1.0 - cos_theta.clamp(0.0, 1.0)).powi(5)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = dot(v, v).sqrt().max(1e-12);
    [v[0] / l, v[1] / l, v[2] / l]
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: f32 = 20.0;
    const T: f32 = 16.0;
    const RIGHT: [f32; 2] = [1.0, 0.0];

    fn mag(v: [f32; 2]) -> f32 {
        (v[0] * v[0] + v[1] * v[1]).sqrt()
    }

    #[test]
    fn height_is_flat_core_and_zero_at_edge() {
        assert!(height(0.0).abs() < 1e-6);
        assert!((height(1.0) - 1.0).abs() < 1e-6);
        assert!((height(5.0) - 1.0).abs() < 1e-6, "clamped beyond the bevel");
        // Monotonic rise.
        let mut prev = -1.0;
        for i in 0..=20 {
            let h = height(i as f32 / 20.0);
            assert!(h >= prev);
            prev = h;
        }
    }

    #[test]
    fn core_is_undistorted() {
        assert_eq!(displacement(RIGHT, B, B, T, IOR_G), [0.0, 0.0]);
        assert_eq!(displacement(RIGHT, 200.0, B, T, IOR_G), [0.0, 0.0]);
    }

    #[test]
    fn rim_samples_from_further_inside() {
        // Outward normal points +x, so "further inside" is -x.
        let d = displacement(RIGHT, 4.0, B, T, IOR_G);
        assert!(d[0] < -0.5, "expected an inward pull, got {d:?}");
        assert!(d[1].abs() < 1e-6);
    }

    #[test]
    fn distortion_grows_toward_the_edge() {
        let near = mag(displacement(RIGHT, 2.0, B, T, IOR_G));
        let mid = mag(displacement(RIGHT, 10.0, B, T, IOR_G));
        let far = mag(displacement(RIGHT, 18.0, B, T, IOR_G));
        assert!(near > mid && mid > far, "{near} {mid} {far}");
        assert!(near < 3.0 * T, "bounded: {near}");
    }

    #[test]
    fn blue_bends_more_than_red() {
        let r = mag(displacement(RIGHT, 5.0, B, T, IOR_R));
        let g = mag(displacement(RIGHT, 5.0, B, T, IOR_G));
        let b = mag(displacement(RIGHT, 5.0, B, T, IOR_B));
        assert!(r < g && g < b, "{r} {g} {b}");
    }

    #[test]
    fn no_glass_no_bend() {
        assert_eq!(displacement(RIGHT, 4.0, B, T, 1.0), [0.0, 0.0]);
    }

    #[test]
    fn refract_matches_snell() {
        // 30 degree incidence into ior 1.5: sin(theta_t) = sin(30)/1.5.
        let s = 30f32.to_radians().sin();
        let c = 30f32.to_radians().cos();
        let t = refract([s, 0.0, -c], [0.0, 0.0, 1.0], 1.0 / 1.5);
        assert!((t[0] - s / 1.5).abs() < 1e-5, "{t:?}");
    }

    #[test]
    fn fresnel_rises_at_grazing_angles() {
        assert!((fresnel(1.0) - F0).abs() < 1e-6);
        assert!((fresnel(0.0) - 1.0).abs() < 1e-6);
        assert!(fresnel(0.3) > fresnel(0.8));
    }
}
