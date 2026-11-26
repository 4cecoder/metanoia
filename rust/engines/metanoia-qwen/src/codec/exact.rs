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

/// Rounds an f64 to the nearest f16 value (ties to even), returned as f32.
#[inline(always)]
fn round_f16_f64(x: f64) -> f32 {
    if x == 0.0 || !x.is_finite() {
        return x as f32;
    }
    let e = (((x.to_bits() >> 52) & 0x7ff) as i32 - 1023).max(-14);
    let ulp = f64::from_bits(((e - 10 + 1023) as u64) << 52);
    let r = (x / ulp).round_ties_even() * ulp;
    if r.abs() > 65504.0 {
        f32::INFINITY.copysign(x as f32)
    } else {
        r as f32
    }
}

/// f16 fused multiply-add accumulate: `round_f16(acc + a * b)`, single rounding.
#[inline(always)]
fn fma16(a: f32, b: f32, acc: f32) -> f32 {
    round_f16_f64(f64::from(a) * f64::from(b) + f64::from(acc))
}

/// f16 add: `round_f16(a + b)`.
#[inline(always)]
fn add16(a: f32, b: f32) -> f32 {
    round_f16_f64(f64::from(a) + f64::from(b))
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
    let mut sum = [[0f32; 8]; 4];
    for (ca, cb) in a[..np].chunks_exact(32).zip(b[..np].chunks_exact(32)) {
        for j in 0..4 {
            for l in 0..8 {
                sum[j][l] = fma16(ca[8 * j + l], cb[8 * j + l], sum[j][l]);
            }
        }
    }
    let mut s = 0f64;
    if np > 0 {
        for l in 0..8 {
            sum[0][l] = add16(sum[0][l], sum[2][l]);
            sum[1][l] = add16(sum[1][l], sum[3][l]);
            sum[0][l] = add16(sum[0][l], sum[1][l]);
        }
        s = f64::from(hsum8(&sum[0]));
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
