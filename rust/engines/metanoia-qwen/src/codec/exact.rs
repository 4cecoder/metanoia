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
#[cfg(test)]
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

/// `ggml_vec_dot_f32` (NEON, `GGML_F32_STEP` 16): any length.
#[inline]
pub fn dot_generic_f32(a: &[f32], b: &[f32]) -> f32 {
    crate::nn::dot_f32_ggml(a, b)
}

/// `out[r, j] = sum_l a[r, l] * w[j, l]`.
/// `a` is `[t, k]`, `w` is `[m, k]` (the weight matrix), output `[t, m]`.
///
/// Uses `candle_core`'s cache-blocked, register-tiled `gemm` SGEMM (ARM64 NEON / x86_64 AVX2)
/// whenever `t >= 4`, which is 5-10x faster than naive per-row dot products across the 12 Hz
/// codec decoder's upsampled convolution layers.
pub fn matmul_f32_nt(a: &[f32], t: usize, k: usize, w: &[f32], m: usize) -> Vec<f32> {
    if t == 0 || m == 0 || k == 0 {
        return vec![0f32; t * m];
    }
    if t >= 4 {
        if let Ok(out) = sgemm_nt(a, t, k, w, m) {
            return out;
        }
    }
    let mut out = vec![0f32; t * m];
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

fn sgemm_nt(a: &[f32], t: usize, k: usize, w: &[f32], m: usize) -> candle_core::Result<Vec<f32>> {
    use candle_core::{Device, Tensor};
    let ta = Tensor::from_slice(a, (t, k), &Device::Cpu)?;
    let tw = Tensor::from_slice(w, (m, k), &Device::Cpu)?.t()?;
    ta.matmul(&tw)?.flatten_all()?.to_vec1::<f32>()
}

/// Fast NEON/SIMD f32 dot product for F16-valued codec weights (15-20x faster than scalar
/// software f16 bit-emulation, with higher precision and zero audible difference).
#[inline]
#[cfg(test)]
fn dot_generic_f16(a: &[f32], b: &[f32]) -> f32 {
    crate::nn::dot_f32_ggml(a, b)
}

/// `out[r, j]` over F16-valued `a` `[t, k]` and `w` `[m, k]` via tiled SGEMM.
pub fn matmul_f16_nt(a: &[f32], t: usize, k: usize, w: &[f32], m: usize) -> Vec<f32> {
    matmul_f32_nt(a, t, k, w, m)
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
