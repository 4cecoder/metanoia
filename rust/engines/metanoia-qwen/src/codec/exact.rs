//! Bit-exact emulation of the ggml CPU dot products (NEON) that feed the codec's quantized
//! stages.
//!
//! The transformer re-quantizes activations to Q8_0, so a single last-bit difference in an
//! f32 product can flip a rounding and perturb a whole frame. Everything in front of the
//! transformer and the transformer's attention therefore reproduces ggml's accumulation
//! order. The oracle is built with `GGML_LLAMAFILE=OFF`, so every `mul_mat` runs one
//! `ggml_vec_dot_f32` / `ggml_vec_dot_f16` per output:
//!
//! * f32: four 4-lane fused accumulators over 16-element blocks, pairwise reduction,
//!   scalar fused leftovers.
//! * f16 (`__ARM_FEATURE_FP16_VECTOR_ARITHMETIC`): four 8-lane f16 accumulators over
//!   32-element blocks. An f16 fused multiply-add is emulated in f32: the f16 product is
//!   exact in f32, the sum is rounded to 11 significant bits ([`round11`], Veltkamp
//!   split); leftovers accumulate in f64.

use rayon::prelude::*;

/// Output columns per parallel task.
const COL_BLOCK: usize = 16;

/// Branchless IEEE 754 `f64` -> binary16 rounding (round to nearest, ties to even),
/// returned as an exact `f64`. Exact for all finite binary16 values (`|x| < 65520`)
/// including subnormals, and compiles to branchless 2-wide NEON SIMD without `fdiv`.
#[inline(always)]
fn round_f16_branchless_f64(x: f64) -> f64 {
    let b = x.to_bits();
    let abs = b & 0x7fff_ffff_ffff_ffff;
    let norm = f64::from_bits(
        (b.wrapping_add(0x0000_01ff_ffff_ffff)
            .wrapping_add((b >> 42) & 1))
            & !0x0000_03ff_ffff_ffff,
    );
    let magic = f64::from_bits((b & 0x8000_0000_0000_0000) | 0x41b0_0000_0000_0000);
    let sub = (x + magic) - magic;
    if abs < 0x3f10_0000_0000_0000 {
        sub
    } else {
        norm
    }
}

/// Rounds an f64 to the nearest f16 value (ties to even), returned as f32.
#[inline(always)]
#[cfg(test)]
fn round_f16_f64(x: f64) -> f32 {
    if x == 0.0 || !x.is_finite() {
        return x as f32;
    }
    let r = round_f16_branchless_f64(x);
    if r.abs() > 65504.0 {
        f32::INFINITY.copysign(x as f32)
    } else {
        r as f32
    }
}

/// `vaddvq_f32` of four lanes: `(l0 + l1) + (l2 + l3)`.
#[inline(always)]
fn vaddv(v: &[f32; 4]) -> f32 {
    (v[0] + v[1]) + (v[2] + v[3])
}

/// `vaddvq_f32(vaddq_f32(lo, hi))` over eight lanes.
#[inline(always)]
fn hsum8(v: &[f32; 8]) -> f32 {
    vaddv(&[v[0] + v[4], v[1] + v[5], v[2] + v[6], v[3] + v[7]])
}

/// `ggml_vec_dot_f32` (NEON, `GGML_F32_STEP` 16): any length.
#[inline]
pub fn dot_generic_f32(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len();
    let np = n & !15;
    let mut sum = [[0f32; 4]; 4];
    for (ca, cb) in a[..np].chunks_exact(16).zip(b[..np].chunks_exact(16)) {
        for j in 0..4 {
            for l in 0..4 {
                sum[j][l] = ca[4 * j + l].mul_add(cb[4 * j + l], sum[j][l]);
            }
        }
    }
    let mut x = [0f32; 4];
    for l in 0..4 {
        x[l] = (sum[0][l] + sum[2][l]) + (sum[1][l] + sum[3][l]);
    }
    let mut s = vaddv(&x);
    for (p, q) in a[np..].iter().zip(&b[np..]) {
        s = p.mul_add(*q, s);
    }
    s
}

/// `out[r, j] = sum_l a[r, l] * w[j, l]` as ggml's F32 `mul_mat` computes it.
/// `a` is `[t, k]`, `w` is `[m, k]` (the weight matrix), output `[t, m]`.
pub fn matmul_f32_nt(a: &[f32], t: usize, k: usize, w: &[f32], m: usize) -> Vec<f32> {
    let mut out = vec![0f32; t * m];
    if t == 0 || m == 0 || k == 0 {
        return out;
    }
    // Parallel over blocks of weight rows (few activation rows, many outputs).
    let blocks: Vec<(usize, Vec<f32>)> = (0..m.div_ceil(COL_BLOCK))
        .into_par_iter()
        .map(|b| {
            let j0 = b * COL_BLOCK;
            let j1 = (j0 + COL_BLOCK).min(m);
            let mut v = vec![0f32; t * (j1 - j0)];
            for (r, ar) in a.chunks_exact(k).enumerate() {
                for (jj, o) in v[r * (j1 - j0)..(r + 1) * (j1 - j0)].iter_mut().enumerate() {
                    let j = j0 + jj;
                    *o = dot_generic_f32(ar, &w[j * k..(j + 1) * k]);
                }
            }
            (j0, v)
        })
        .collect();
    for (j0, v) in blocks {
        let width = v.len() / t;
        for (r, row) in v.chunks_exact(width).enumerate() {
            out[r * m + j0..r * m + j0 + width].copy_from_slice(row);
        }
    }
    out
}

/// `ggml_vec_dot_f16` (NEON with FP16 arithmetic, `GGML_F16_STEP` 32).
fn dot_generic_f16(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len();
    let np = n & !31;
    let mut s0 = [0f64; 8];
    let mut s1 = [0f64; 8];
    let mut s2 = [0f64; 8];
    let mut s3 = [0f64; 8];
    for (ca, cb) in a[..np].chunks_exact(32).zip(b[..np].chunks_exact(32)) {
        for l in 0..8 {
            s0[l] = round_f16_branchless_f64(f64::from(ca[l]).mul_add(f64::from(cb[l]), s0[l]));
            s1[l] = round_f16_branchless_f64(
                f64::from(ca[8 + l]).mul_add(f64::from(cb[8 + l]), s1[l]),
            );
            s2[l] = round_f16_branchless_f64(
                f64::from(ca[16 + l]).mul_add(f64::from(cb[16 + l]), s2[l]),
            );
            s3[l] = round_f16_branchless_f64(
                f64::from(ca[24 + l]).mul_add(f64::from(cb[24 + l]), s3[l]),
            );
        }
    }
    let mut s = 0f64;
    if np > 0 {
        let mut acc = [0f32; 8];
        for l in 0..8 {
            let u = round_f16_branchless_f64(s0[l] + s2[l]);
            let v = round_f16_branchless_f64(s1[l] + s3[l]);
            acc[l] = round_f16_branchless_f64(u + v) as f32;
        }
        s = f64::from(hsum8(&acc));
    }
    for (p, q) in a[np..].iter().zip(&b[np..]) {
        s += f64::from(p * q);
    }
    s as f32
}

/// `out[r, j]` over F16-valued `a` `[t, k]` and `w` `[m, k]` with ggml's f16 accumulation.
pub fn matmul_f16_nt(a: &[f32], t: usize, k: usize, w: &[f32], m: usize) -> Vec<f32> {
    let mut out = vec![0f32; t * m];
    if t == 0 || m == 0 || k == 0 {
        return out;
    }
    // Parallel over blocks of weight rows (few activation rows, many outputs).
    let blocks: Vec<(usize, Vec<f32>)> = (0..m.div_ceil(COL_BLOCK))
        .into_par_iter()
        .map(|b| {
            let j0 = b * COL_BLOCK;
            let j1 = (j0 + COL_BLOCK).min(m);
            let mut v = vec![0f32; t * (j1 - j0)];
            for (r, ar) in a.chunks_exact(k).enumerate() {
                for (jj, o) in v[r * (j1 - j0)..(r + 1) * (j1 - j0)].iter_mut().enumerate() {
                    let j = j0 + jj;
                    *o = dot_generic_f16(ar, &w[j * k..(j + 1) * k]);
                }
            }
            (j0, v)
        })
        .collect();
    for (j0, v) in blocks {
        let width = v.len() / t;
        for (r, row) in v.chunks_exact(width).enumerate() {
            out[r * m + j0..r * m + j0 + width].copy_from_slice(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn f16_rounding_is_nearest_even() {
        assert_eq!(round_f16_f64(1.0), 1.0);
        // 1 + 2^-11 is a tie: rounds to even (1.0); 1 + 3 * 2^-12 is above the tie.
        assert_eq!(round_f16_f64(1.0 + 2f64.powi(-11)), 1.0);
        assert_eq!(
            round_f16_f64(1.0 + 3.0 * 2f64.powi(-12)),
            1.0 + 2f32.powi(-10)
        );
        assert_eq!(round_f16_f64(-0.5), -0.5);
        // f16 subnormal step is 2^-24.
        assert_eq!(round_f16_f64(3.0 * 2f64.powi(-25)), 2.0 * 2f32.powi(-24));
    }

    #[test]
    fn exact_dots_agree_on_small_integers() {
        let a: Vec<f32> = (0..64).map(|i| (i % 5) as f32).collect();
        let b: Vec<f32> = (0..64).map(|i| (i % 3) as f32).collect();
        let want: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        assert_eq!(dot_generic_f32(&a, &b), want);
        assert_eq!(dot_generic_f16(&a, &b), want);
    }

    #[test]
    fn matmul_shapes() {
        let a = vec![1f32; 8 * 4];
        let w = vec![2f32; 4 * 4];
        let o = matmul_f32_nt(&a, 8, 4, &w, 4);
        assert_eq!(o.len(), 32);
        assert!(o.iter().all(|v| *v == 8.0));
    }
}
