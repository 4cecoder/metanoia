//! CPU reference for the stable-fluids solver.
//!
//! Every method here has a compute-shader twin in `src/shaders/`; the GPU parity test
//! checks that both produce the same field. The domain is periodic (torus), which keeps
//! the discrete operators exact: the backward divergence and forward gradient compose to
//! the 5-point Laplacian, so Jacobi projection drives the divergence to zero.

use crate::GlassError;

/// Scalar or small-vector texel that can be bilinearly blended.
trait Texel: Copy {
    fn blend(a: Self, b: Self, c: Self, d: Self, fx: f32, fy: f32) -> Self;
}

impl Texel for f32 {
    fn blend(a: Self, b: Self, c: Self, d: Self, fx: f32, fy: f32) -> Self {
        let top = a + (b - a) * fx;
        let bottom = c + (d - c) * fx;
        top + (bottom - top) * fy
    }
}

impl<const N: usize> Texel for [f32; N] {
    fn blend(a: Self, b: Self, c: Self, d: Self, fx: f32, fy: f32) -> Self {
        std::array::from_fn(|k| f32::blend(a[k], b[k], c[k], d[k], fx, fy))
    }
}

/// Weight of the Jacobi update. Plain Jacobi (weight 1) leaves the checkerboard mode
/// undamped (eigenvalue -1 for the 5-point stencil), so the pressure solve would never
/// converge on random divergence. 0.8 damps it to -0.6 and matches shaders/jacobi.wgsl.
pub const JACOBI_WEIGHT: f32 = 0.8;

/// Per-step solver parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimParams {
    /// Fixed timestep in seconds.
    pub dt: f32,
    /// Vorticity confinement strength (epsilon).
    pub vorticity: f32,
    /// Jacobi iterations for the pressure solve.
    pub jacobi_iters: u32,
    /// Per-step dye retention, e.g. 0.995.
    pub dye_dissipation: f32,
    /// Amplitude of the slow ambient curl-noise drift (0 disables it).
    pub ambient: f32,
    /// Linear velocity drag in 1/s; bounds the ambient drift (0 disables it).
    pub drag: f32,
}

impl Default for SimParams {
    fn default() -> Self {
        Self {
            dt: 1.0 / 60.0,
            vorticity: 0.3,
            jacobi_iters: 20,
            dye_dissipation: 0.995,
            ambient: 0.0,
            drag: 1.0,
        }
    }
}

/// A pointer impulse in grid-cell coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Splat {
    /// Centre in cells.
    pub pos: [f32; 2],
    /// Gaussian radius in cells.
    pub radius: f32,
    /// Velocity added at the centre, in cells per second.
    pub vel: [f32; 2],
    /// Dye colour added at the centre.
    pub dye: [f32; 3],
}

/// Converts `x` to half precision the way the `rgba16float` store does on the GPUs this was
/// measured on: truncation toward zero. Round-to-nearest differs by up to one half-ulp per
/// store and shows up as about 1e-2 velocity error after 10 steps. The result is an f32 that
/// lies exactly on the half-precision grid.
#[must_use]
pub fn truncate_f16(x: f32) -> f32 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let a = x.abs();
    if a >= 65520.0 {
        return f32::INFINITY.copysign(x);
    }
    // Exponent of `a`, corrected for log2 rounding at powers of two. Half-precision
    // subnormals share the exponent floor of -14.
    let mut e = a.log2().floor();
    if 2.0_f32.powf(e) > a {
        e -= 1.0;
    } else if 2.0_f32.powf(e + 1.0) <= a {
        e += 1.0;
    }
    let e = e.max(-14.0);
    let ulp = 2.0_f32.powf(e - 10.0);
    ((a / ulp).floor() * ulp).copysign(x)
}

/// Ambient drift force at cell `(x, y)` for simulation time `t`: the curl of a periodic
/// stream function, so the drift stays divergence-free and wraps seamlessly.
#[must_use]
pub fn ambient_force(x: f32, y: f32, t: f32, w: usize, h: usize, amp: f32) -> [f32; 2] {
    let tau = std::f32::consts::TAU;
    let kx = tau / w.max(1) as f32;
    let ky = tau / h.max(1) as f32;
    let (sx, cx) = (kx * x + t * 0.35).sin_cos();
    let (sy, cy) = (ky * 2.0 * y - t * 0.25).sin_cos();
    // psi = sin(X) * cos(2Y) with X = kx*x + ..., Y = ky*y.
    let dpsi_dx = kx * cx * cy;
    let dpsi_dy = -2.0 * ky * sx * sy;
    [amp * dpsi_dy, -amp * dpsi_dx]
}

/// Stable-fluids state on a periodic `w` x `h` grid.
#[derive(Clone, Debug)]
pub struct Fluid {
    w: usize,
    h: usize,
    vel: Vec<[f32; 2]>,
    dye: Vec<[f32; 3]>,
    pressure: Vec<f32>,
    divergence: Vec<f32>,
    curl: Vec<f32>,
    scratch_vel: Vec<[f32; 2]>,
    scratch_dye: Vec<[f32; 3]>,
    scratch_p: Vec<f32>,
    time: f32,
    /// When set, velocity and dye are rounded to half precision after every write, as the
    /// `rgba16float` GPU textures do. Use it to compare against the GPU solver.
    f16_storage: bool,
}

impl Fluid {
    /// Creates a zeroed field. Both dimensions must be in `4..=4096`.
    pub fn new(w: usize, h: usize) -> Result<Self, GlassError> {
        if !(4..=4096).contains(&w) || !(4..=4096).contains(&h) {
            return Err(GlassError::InvalidConfig(
                "grid must be 4..=4096 cells per side",
            ));
        }
        let n = w * h;
        Ok(Self {
            w,
            h,
            vel: vec![[0.0; 2]; n],
            dye: vec![[0.0; 3]; n],
            pressure: vec![0.0; n],
            divergence: vec![0.0; n],
            curl: vec![0.0; n],
            scratch_vel: vec![[0.0; 2]; n],
            scratch_dye: vec![[0.0; 3]; n],
            scratch_p: vec![0.0; n],
            time: 0.0,
            f16_storage: false,
        })
    }

    /// Enables half-precision storage rounding (see the `f16_storage` field).
    #[must_use]
    pub fn with_f16_storage(mut self) -> Self {
        self.f16_storage = true;
        self
    }

    fn quantize(&mut self) {
        if self.f16_storage {
            for v in &mut self.vel {
                *v = v.map(truncate_f16);
            }
            for c in &mut self.dye {
                *c = c.map(truncate_f16);
            }
        }
    }

    /// Grid width in cells.
    #[must_use]
    pub fn width(&self) -> usize {
        self.w
    }

    /// Grid height in cells.
    #[must_use]
    pub fn height(&self) -> usize {
        self.h
    }

    /// Velocity field, row-major, `(u, v)` per cell.
    #[must_use]
    pub fn velocity(&self) -> &[[f32; 2]] {
        &self.vel
    }

    /// Dye field, row-major, RGB per cell.
    #[must_use]
    pub fn dye(&self) -> &[[f32; 3]] {
        &self.dye
    }

    /// Simulation time in seconds, advanced by `step`.
    #[must_use]
    pub fn time(&self) -> f32 {
        self.time
    }

    #[inline]
    fn idx(&self, x: i64, y: i64) -> usize {
        let xi = x.rem_euclid(self.w as i64) as usize;
        let yi = y.rem_euclid(self.h as i64) as usize;
        yi * self.w + xi
    }

    /// Bilinear sample of a periodic field at continuous cell coordinates. Cell `i` is
    /// centred on `i`, matching GPU texel centres at `(i + 0.5) / N`.
    fn bilerp<T: Texel>(&self, field: &[T], x: f32, y: f32) -> T {
        let x0 = x.floor();
        let y0 = y.floor();
        let (ix, iy) = (x0 as i64, y0 as i64);
        T::blend(
            field[self.idx(ix, iy)],
            field[self.idx(ix + 1, iy)],
            field[self.idx(ix, iy + 1)],
            field[self.idx(ix + 1, iy + 1)],
            x - x0,
            y - y0,
        )
    }

    /// Adds a Gaussian velocity and dye impulse. Momentum goes in the splat direction.
    pub fn add_splat(&mut self, s: &Splat) {
        let r = s.radius.max(0.5);
        let reach = (3.0 * r).ceil() as i64;
        let cx = s.pos[0].floor() as i64;
        let cy = s.pos[1].floor() as i64;
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let x = cx + dx;
                let y = cy + dy;
                let ddx = x as f32 - s.pos[0];
                let ddy = y as f32 - s.pos[1];
                let weight = (-(ddx * ddx + ddy * ddy) / (r * r)).exp();
                let i = self.idx(x, y);
                self.vel[i][0] += s.vel[0] * weight;
                self.vel[i][1] += s.vel[1] * weight;
                for (c, d) in self.dye[i].iter_mut().zip(s.dye) {
                    *c += d * weight;
                }
            }
        }
        // No velocity rounding here: the GPU's splat pass rounds (v + splat) once, together
        // with the forcing. Rounding earlier would add a store the GPU does not make.
        if self.f16_storage {
            for c in &mut self.dye {
                *c = c.map(truncate_f16);
            }
        }
    }

    /// Semi-Lagrangian advection of velocity by its own field.
    pub fn advect_velocity(&mut self, dt: f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                let [u, v] = self.vel[i];
                let back = (x as f32 - dt * u, y as f32 - dt * v);
                self.scratch_vel[i] = self.bilerp(&self.vel, back.0, back.1);
            }
        }
        std::mem::swap(&mut self.vel, &mut self.scratch_vel);
        self.quantize();
    }

    /// Vorticity confinement: re-injects the small swirls that advection dissipates.
    pub fn vorticity_confinement(&mut self, epsilon: f32, dt: f32) {
        if epsilon == 0.0 {
            return;
        }
        // Curl: w = dv/dx - du/dy (central differences).
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let r = self.vel[self.idx(x + 1, y)];
                let l = self.vel[self.idx(x - 1, y)];
                let t = self.vel[self.idx(x, y + 1)];
                let b = self.vel[self.idx(x, y - 1)];
                let i = self.idx(x, y);
                self.curl[i] = 0.5 * (r[1] - l[1]) - 0.5 * (t[0] - b[0]);
            }
        }
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let i = self.idx(x, y);
                let wr = self.curl[self.idx(x + 1, y)];
                let wl = self.curl[self.idx(x - 1, y)];
                let wt = self.curl[self.idx(x, y + 1)];
                let wb = self.curl[self.idx(x, y - 1)];
                let gx = 0.5 * (wr.abs() - wl.abs());
                let gy = 0.5 * (wt.abs() - wb.abs());
                let len = (gx * gx + gy * gy).sqrt() + 1e-6;
                let (nx, ny) = (gx / len, gy / len);
                let w = self.curl[i];
                self.vel[i][0] += dt * epsilon * ny * w;
                self.vel[i][1] -= dt * epsilon * nx * w;
            }
        }
        self.quantize();
    }

    /// Backward-difference divergence of the velocity field.
    pub fn compute_divergence(&mut self) {
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let c = self.vel[self.idx(x, y)];
                let l = self.vel[self.idx(x - 1, y)];
                let b = self.vel[self.idx(x, y - 1)];
                let i = self.idx(x, y);
                self.divergence[i] = (c[0] - l[0]) + (c[1] - b[1]);
            }
        }
    }

    /// Weighted Jacobi iterations for `Lap p = divergence`, starting from zero.
    pub fn jacobi_pressure(&mut self, iters: u32) {
        self.pressure.iter_mut().for_each(|p| *p = 0.0);
        for _ in 0..iters {
            for y in 0..self.h as i64 {
                for x in 0..self.w as i64 {
                    let sum = self.pressure[self.idx(x - 1, y)]
                        + self.pressure[self.idx(x + 1, y)]
                        + self.pressure[self.idx(x, y - 1)]
                        + self.pressure[self.idx(x, y + 1)];
                    let i = self.idx(x, y);
                    let target = 0.25 * (sum - self.divergence[i]);
                    let centre = self.pressure[i];
                    self.scratch_p[i] = centre + JACOBI_WEIGHT * (target - centre);
                }
            }
            std::mem::swap(&mut self.pressure, &mut self.scratch_p);
        }
    }

    /// Subtracts the forward-difference pressure gradient, making the field divergence-free.
    pub fn subtract_gradient(&mut self) {
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let i = self.idx(x, y);
                let p = self.pressure[i];
                let px = self.pressure[self.idx(x + 1, y)] - p;
                let py = self.pressure[self.idx(x, y + 1)] - p;
                self.vel[i][0] -= px;
                self.vel[i][1] -= py;
            }
        }
        self.quantize();
    }

    /// Divergence, pressure solve and gradient subtraction in one call.
    pub fn project(&mut self, iters: u32) {
        self.compute_divergence();
        self.jacobi_pressure(iters);
        self.subtract_gradient();
    }

    /// Semi-Lagrangian dye advection with per-step dissipation.
    pub fn advect_dye(&mut self, dt: f32, dissipation: f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                let [u, v] = self.vel[i];
                let back = (x as f32 - dt * u, y as f32 - dt * v);
                self.scratch_dye[i] = self
                    .bilerp(&self.dye, back.0, back.1)
                    .map(|c| c * dissipation);
            }
        }
        std::mem::swap(&mut self.dye, &mut self.scratch_dye);
        self.quantize();
    }

    /// One full solver step, in the same order as the GPU passes:
    /// forcing (drag + ambient), velocity advection, vorticity, projection, dye advection.
    pub fn step(&mut self, p: &SimParams) {
        let dt = p.dt;
        // Forcing pass: drag, then ambient drift. Same order as shaders/splat.wgsl.
        let damp = (1.0 - dt * p.drag).max(0.0);
        for y in 0..self.h {
            for x in 0..self.w {
                let f = ambient_force(x as f32, y as f32, self.time, self.w, self.h, p.ambient);
                let i = y * self.w + x;
                self.vel[i][0] = self.vel[i][0] * damp + dt * f[0];
                self.vel[i][1] = self.vel[i][1] * damp + dt * f[1];
            }
        }
        self.quantize();
        self.advect_velocity(dt);
        self.vorticity_confinement(p.vorticity, dt);
        self.project(p.jacobi_iters);
        self.advect_dye(dt, p.dye_dissipation);
        self.time += dt;
    }

    /// Largest absolute backward-difference divergence over the grid.
    #[must_use]
    pub fn max_abs_divergence(&self) -> f32 {
        let mut m = 0.0_f32;
        for y in 0..self.h as i64 {
            for x in 0..self.w as i64 {
                let c = self.vel[self.idx(x, y)];
                let l = self.vel[self.idx(x - 1, y)];
                let b = self.vel[self.idx(x, y - 1)];
                m = m.max(((c[0] - l[0]) + (c[1] - b[1])).abs());
            }
        }
        m
    }

    /// Sum of squared velocity magnitudes.
    #[must_use]
    pub fn kinetic_energy(&self) -> f32 {
        self.vel.iter().map(|v| v[0] * v[0] + v[1] * v[1]).sum()
    }

    /// Overwrites the velocity field (used by tests and the GPU parity harness).
    pub fn set_velocity(&mut self, data: &[[f32; 2]]) -> Result<(), GlassError> {
        if data.len() != self.vel.len() {
            return Err(GlassError::InvalidConfig("velocity length must match grid"));
        }
        self.vel.copy_from_slice(data);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// Fixed-seed linear congruential generator; values in [-1, 1).
    struct Lcg(u64);

    impl Lcg {
        fn next_f32(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let bits = (self.0 >> 40) as u32;
            bits as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        }
    }

    fn random_field(f: &mut Fluid, seed: u64) {
        let mut rng = Lcg(seed);
        let data: Vec<[f32; 2]> = (0..f.width() * f.height())
            .map(|_| [rng.next_f32(), rng.next_f32()])
            .collect();
        f.set_velocity(&data).unwrap();
    }

    #[test]
    fn rejects_bad_grid_sizes() {
        assert!(Fluid::new(2, 8).is_err());
        assert!(Fluid::new(8, 5000).is_err());
        assert!(Fluid::new(32, 32).is_ok());
    }

    #[test]
    fn projection_removes_divergence_on_random_field() {
        let mut f = Fluid::new(32, 32).unwrap();
        random_field(&mut f, 0x5EED);
        assert!(
            f.max_abs_divergence() > 0.1,
            "random field should start divergent"
        );
        // Jacobi converges slowly on a 32x32 torus; 2000 sweeps is far more than the
        // per-frame budget of 20, but this test checks the operator, not the budget.
        f.project(2000);
        let d = f.max_abs_divergence();
        assert!(d < 1e-3, "max |div| after projection = {d}");
    }

    #[test]
    fn kinetic_energy_non_increasing_without_forcing() {
        let mut f = Fluid::new(32, 32).unwrap();
        random_field(&mut f, 42);
        f.project(400);
        let params = SimParams {
            vorticity: 0.0,
            jacobi_iters: 400,
            ambient: 0.0,
            drag: 0.0,
            ..SimParams::default()
        };
        let mut prev = f.kinetic_energy();
        for step in 0..50 {
            f.step(&params);
            let e = f.kinetic_energy();
            assert!(
                e <= prev * (1.0 + 1e-5),
                "energy rose at step {step}: {prev} -> {e}"
            );
            prev = e;
        }
    }

    #[test]
    fn advecting_constant_velocity_is_identity() {
        let mut f = Fluid::new(16, 12).unwrap();
        let c = [0.3_f32, -0.2];
        f.set_velocity(&vec![c; 16 * 12]).unwrap();
        // Constant field: any backtrace lands inside the field, so bilinear sampling
        // returns the same value everywhere.
        f.advect_velocity(1.0 / 60.0);
        for v in f.velocity() {
            assert!(
                (v[0] - c[0]).abs() < 1e-6 && (v[1] - c[1]).abs() < 1e-6,
                "{v:?}"
            );
        }
    }

    #[test]
    fn f16_truncation_lands_on_half_precision_grid() {
        // 0.1 truncates to 0x2E66 in binary16.
        assert_eq!(truncate_f16(0.1), 0.099_975_586);
        // 1 + 1.5 half-ulps truncates to 1 + 1 half-ulp (ulp near 1 is 2^-10).
        assert_eq!(
            truncate_f16(1.0 + 3.0 * 2.0_f32.powi(-11)),
            1.0 + 2.0_f32.powi(-10)
        );
        assert_eq!(
            truncate_f16(-1.0 - 3.0 * 2.0_f32.powi(-11)),
            -(1.0 + 2.0_f32.powi(-10))
        );
        assert_eq!(truncate_f16(-2.5), -2.5);
        assert_eq!(truncate_f16(70000.0), f32::INFINITY);
        assert_eq!(truncate_f16(2.0_f32.powi(-24)), 2.0_f32.powi(-24));
    }

    #[test]
    fn splat_adds_momentum_in_pointer_direction() {
        let mut f = Fluid::new(32, 32).unwrap();
        f.add_splat(&Splat {
            pos: [16.0, 16.0],
            radius: 3.0,
            vel: [2.0, 0.0],
            dye: [1.0, 0.5, 0.25],
        });
        let (mut sx, mut sy) = (0.0_f32, 0.0_f32);
        for v in f.velocity() {
            sx += v[0];
            sy += v[1];
        }
        assert!(sx > 0.0, "momentum x = {sx}");
        assert!(sy.abs() < 1e-4, "momentum y = {sy}");
        let centre = f.velocity()[16 * 32 + 16];
        assert!(
            centre[0] > 1.5,
            "centre should carry most of the impulse: {centre:?}"
        );
        assert!(f.dye()[16 * 32 + 16][0] > 0.9);
    }

    #[test]
    fn ambient_force_is_divergence_free() {
        // Finite-difference divergence of the analytic drift stays near zero.
        let (w, h) = (64, 48);
        let eps = 1e-2_f32;
        let mut worst = 0.0_f32;
        for y in 0..h {
            for x in 0..w {
                let (xf, yf) = (x as f32, y as f32);
                let fxp = ambient_force(xf + eps, yf, 0.7, w, h, 1.0)[0];
                let fxm = ambient_force(xf - eps, yf, 0.7, w, h, 1.0)[0];
                let fyp = ambient_force(xf, yf + eps, 0.7, w, h, 1.0)[1];
                let fym = ambient_force(xf, yf - eps, 0.7, w, h, 1.0)[1];
                let div = (fxp - fxm + fyp - fym) / (2.0 * eps);
                worst = worst.max(div.abs());
            }
        }
        assert!(worst < 1e-3, "ambient divergence {worst}");
    }
}
