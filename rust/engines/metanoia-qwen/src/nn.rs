//! Neural-net primitives on candle tensors: RMSNorm, SwiGLU, softmax and linear
//! layers.
//!
//! Q8_0 linears use [`q8_matmul`], a pure-Rust reproduction of the ggml CPU path
//! the qwentts.cpp oracle runs on Apple Silicon: activations are quantized per
//! 32-block with `quantize_row_q8_0` (NEON: `d = amax/127` in f32, `id = 1/d`,
//! `qs = round_ties_even(x * id)`, `d` stored as fp16), and each dot product is
//! `ggml_vec_dot_q8_0_q8_0` (NEON dotprod branch: four int lanes per block,
//! lanes accumulated in f32 with `vmlaq_n_f32`, even and odd blocks in separate
//! accumulators, final `vaddvq` reduction). Other dtypes use candle's `QMatMul`.

use candle_core::quantized::{GgmlDType, QMatMul, QTensor};
use candle_core::{Device, Module, Tensor};
use rayon::prelude::*;

use crate::gguf::GgufFile;
use crate::{Error, Result};

/// Values per ggml quantization block.
pub const QK8_0: usize = 32;
/// Bytes per stored Q8_0 block: fp16 scale + 32 int8.
const Q8_0_BLOCK_BYTES: usize = 34;

/// Exact fp16 bits to f32.
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1f);
    let mant = u32::from(h & 0x3ff);
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            // Subnormal: mant * 2^-24, exact in f32.
            let v = mant as f32 * (1.0 / 16_777_216.0);
            return if sign != 0 { -v } else { v };
        }
    } else if exp == 31 {
        sign | 0x7f80_0000 | (mant << 13)
    } else {
        sign | ((exp + 112) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

/// f32 to fp16 bits, round to nearest, ties to even (matches the ARM `FCVT` used by ggml).
pub fn f32_to_f16(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32;
    let mant = b & 0x007f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    if exp == 0 {
        // f32 zero or subnormal: far below the fp16 subnormal range.
        return sign;
    }
    let e = exp - 112; // biased fp16 exponent when the result is normal
    if e <= 0 {
        // fp16 subnormal: q = full * 2^(exp - 126), rounded to nearest even.
        let shift = 126 - exp;
        if shift > 25 {
            return sign;
        }
        let full = mant | 0x0080_0000;
        let shift = shift as u32;
        let mut q = full >> shift;
        let rem = full & ((1u32 << shift) - 1);
        let half = 1u32 << (shift - 1);
        if rem > half || (rem == half && q & 1 == 1) {
            q += 1;
        }
        return sign | q as u16;
    }
    let mut m = mant >> 13;
    let rem = mant & 0x1fff;
    let mut e = e as u32;
    if rem > 0x1000 || (rem == 0x1000 && m & 1 == 1) {
        m += 1;
        if m == 0x400 {
            m = 0;
            e += 1;
        }
    }
    if e >= 31 {
        return sign | 0x7c00;
    }
    sign | ((e as u16) << 10) | m as u16
}

/// One quantized activation block: scale (already rounded to fp16) and 32 int8 values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Q8Block {
    /// The fp16 scale, stored as its exact f32 value.
    pub d: f32,
    pub qs: [i8; QK8_0],
}

/// `quantize_row_q8_0` (ARM NEON path of ggml-cpu/arch/arm/quants.c). `x.len()` must be a multiple of 32.
pub fn quantize_row_q8_0(x: &[f32]) -> Result<Vec<Q8Block>> {
    if x.len() % QK8_0 != 0 {
        return Err(Error::Config(format!(
            "q8_0 row length {} is not a multiple of {QK8_0}",
            x.len()
        )));
    }
    Ok(x.chunks_exact(QK8_0)
        .map(|blk| {
            let amax = blk.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let d = amax / 127.0;
            let id = if d != 0.0 { 1.0 / d } else { 0.0 };
            let mut qs = [0i8; QK8_0];
            for (q, v) in qs.iter_mut().zip(blk) {
                *q = (v * id).round_ties_even() as i8;
            }
            Q8Block {
                d: f16_to_f32(f32_to_f16(d)),
                qs,
            }
        })
        .collect())
}

/// Pre-unpacked Q8_0 weight matrix `[out, in]` for fast CPU inference:
/// scales are decoded from fp16 to f32 once at load time, and int8 blocks are stored
/// contiguously as `[i8; 32]` so the inner dot loop has zero unaligned reads, zero
/// fp16 conversions, and zero bounds checks.
struct Q8Matrix {
    out: usize,
    inn: usize,
    nb: usize,
    scales: Vec<f32>,
    qs: Vec<[i8; QK8_0]>,
}

impl Q8Matrix {
    fn from_qtensor(w: &QTensor) -> Result<Self> {
        if w.dtype() != GgmlDType::Q8_0 {
            return Err(Error::Config(format!(
                "q8_matmul needs Q8_0, got {:?}",
                w.dtype()
            )));
        }
        let (out, inn) = w.shape().dims2()?;
        if inn % QK8_0 != 0 {
            return Err(Error::Config(format!(
                "q8_0 width {inn} is not a multiple of {QK8_0}"
            )));
        }
        let nb = inn / QK8_0;
        let data = w.data()?;
        let total_blocks = out * nb;
        let mut scales = Vec::with_capacity(total_blocks);
        let mut qs = Vec::with_capacity(total_blocks);
        for blk in data.chunks_exact(Q8_0_BLOCK_BYTES).take(total_blocks) {
            scales.push(f16_to_f32(u16::from_le_bytes([blk[0], blk[1]])));
            let mut q = [0i8; QK8_0];
            for (dst, &src) in q.iter_mut().zip(&blk[2..2 + QK8_0]) {
                *dst = src as i8;
            }
            qs.push(q);
        }
        Ok(Self {
            out,
            inn,
            nb,
            scales,
            qs,
        })
    }

    /// Computes `y = x W^T` from pre-quantized activation rows `xq` (`[rows][nb]`).
    /// Returns `[rows * out]` row-major.
    fn matmul_quantized(&self, xq: &[Vec<Q8Block>]) -> Vec<f32> {
        let rows = xq.len();
        let out = self.out;
        let nb = self.nb;
        if rows == 0 || out == 0 {
            return Vec::new();
        }
        let scales = &self.scales;
        let qs = &self.qs;
        if rows == 1 {
            // Decode fast path: one contiguous task per thread (fewer handoffs than many small
            // chunks), and within it 4-row tiles that share each activation block load.
            let x0 = &xq[0];
            let mut y = vec![0f32; out];
            let threads = rayon::current_num_threads().max(1);
            let chunk = out.div_ceil(threads).next_multiple_of(4).max(64);
            let row_dot = |r: usize| {
                let base = r * nb;
                vec_dot_q8_0_unpacked(&scales[base..base + nb], &qs[base..base + nb], x0)
            };
            let fill = |r0: usize, y_chunk: &mut [f32]| {
                #[cfg_attr(not(target_arch = "aarch64"), allow(unused_mut))]
                let mut ri = 0;
                #[cfg(target_arch = "aarch64")]
                if neon_dotprod::available() {
                    while ri + 4 <= y_chunk.len() {
                        let b = |k: usize| (r0 + ri + k) * nb;
                        let d = neon_dotprod::vec_dot4(
                            [
                                &scales[b(0)..b(0) + nb],
                                &scales[b(1)..b(1) + nb],
                                &scales[b(2)..b(2) + nb],
                                &scales[b(3)..b(3) + nb],
                            ],
                            [
                                &qs[b(0)..b(0) + nb],
                                &qs[b(1)..b(1) + nb],
                                &qs[b(2)..b(2) + nb],
                                &qs[b(3)..b(3) + nb],
                            ],
                            x0,
                        );
                        y_chunk[ri..ri + 4].copy_from_slice(&d);
                        ri += 4;
                    }
                }
                for (k, dst) in y_chunk.iter_mut().enumerate().skip(ri) {
                    *dst = row_dot(r0 + k);
                }
            };
            if out <= chunk {
                fill(0, &mut y);
            } else {
                y.par_chunks_mut(chunk)
                    .enumerate()
                    .for_each(|(ci, y_chunk)| fill(ci * chunk, y_chunk));
            }
            return y;
        }
        // Multi-row path (prefill / codec batches): read each weight row once across all rows.
        let mut yt = vec![0f32; out * rows];
        let chunk_rows = out
            .div_ceil(rayon::current_num_threads().max(1) * 2)
            .max(16);
        yt.par_chunks_mut(chunk_rows * rows)
            .enumerate()
            .for_each(|(ci, chunk)| {
                let r0 = ci * chunk_rows;
                for (ri, row_out) in chunk.chunks_mut(rows).enumerate() {
                    let base = (r0 + ri) * nb;
                    let ws = &scales[base..base + nb];
                    let wq = &qs[base..base + nb];
                    for (c, dst) in row_out.iter_mut().enumerate() {
                        *dst = vec_dot_q8_0_unpacked(ws, wq, &xq[c]);
                    }
                }
            });
        let mut y = vec![0f32; rows * out];
        for r in 0..out {
            for c in 0..rows {
                y[c * out + r] = yt[r * rows + c];
            }
        }
        y
    }
}

/// Quantizes `[rows, inn]` row-major f32 activations into Q8_0 blocks.
pub fn quantize_rows_q8_0(x: &[f32], inn: usize) -> Result<Vec<Vec<Q8Block>>> {
    if inn == 0 || x.len() % inn != 0 {
        return Err(Error::Config(format!(
            "quantize_rows_q8_0: len {} not divisible by {inn}",
            x.len()
        )));
    }
    x.chunks_exact(inn).map(quantize_row_q8_0).collect()
}

/// Four-lane int8 dot product for one 32-element Q8_0 block (exact NEON dotprod lane layout).
#[inline(always)]
fn lane_sums_i8(wq: &[i8; QK8_0], xq: &[i8; QK8_0]) -> [i32; 4] {
    #[cfg(target_arch = "aarch64")]
    if neon_dotprod::available() {
        return neon_dotprod::lane_sums(wq, xq);
    }
    lane_sums_i8_scalar(wq, xq)
}

/// Portable reference for [`lane_sums_i8`]: lane `j` sums bytes `4j..4j+4` and `16+4j..16+4j+4`,
/// the lanes two `vdotq_s32` calls over the 32-byte block produce.
fn lane_sums_i8_scalar(wq: &[i8; QK8_0], xq: &[i8; QK8_0]) -> [i32; 4] {
    let mut p = [0i32; 4];
    for (j, pj) in p.iter_mut().enumerate() {
        let a = 4 * j;
        let b = 16 + 4 * j;
        *pj = i32::from(wq[a]) * i32::from(xq[a])
            + i32::from(wq[a + 1]) * i32::from(xq[a + 1])
            + i32::from(wq[a + 2]) * i32::from(xq[a + 2])
            + i32::from(wq[a + 3]) * i32::from(xq[a + 3])
            + i32::from(wq[b]) * i32::from(xq[b])
            + i32::from(wq[b + 1]) * i32::from(xq[b + 1])
            + i32::from(wq[b + 2]) * i32::from(xq[b + 2])
            + i32::from(wq[b + 3]) * i32::from(xq[b + 3]);
    }
    p
}

/// ARM `sdot` (FEAT_DotProd: every Apple Silicon Mac, Pixel Tensor, recent Snapdragons): 16
/// int8 multiply-adds per instruction. Integer sums are exact, so results equal the scalar
/// path bit for bit (and match ggml's NEON dotprod branch, which uses the same two calls).
#[cfg(target_arch = "aarch64")]
#[allow(unsafe_code)]
// vdotq_s32 is stable since Rust 1.98; the workspace builds with the toolchain pinned in
// rust-toolchain.toml (1.100), so the crate keeps its declared MSRV for everything else.
#[allow(clippy::incompatible_msrv)]
mod neon_dotprod {
    use super::QK8_0;
    use std::arch::aarch64::{vdupq_n_s32, vld1q_s8, vst1q_s32};
    use std::sync::OnceLock;

    pub fn available() -> bool {
        static HAS: OnceLock<bool> = OnceLock::new();
        *HAS.get_or_init(|| std::arch::is_aarch64_feature_detected!("dotprod"))
    }

    /// The whole Q8_0 row dot product in NEON registers: per block two `sdot`s, an int->f32
    /// convert and a fused multiply-add per lane (`vfmaq`), exactly the scalar path's
    /// `(lane as f32).mul_add(scale, acc)`; even/odd blocks accumulate separately and reduce
    /// as `(a0 + a1) + (a2 + a3)`, so the result is bit-identical. Keeping the loop inside one
    /// `target_feature` function avoids a call plus store/reload per 32-byte block.
    pub fn vec_dot(w_scales: &[f32], w_qs: &[[i8; QK8_0]], x: &[super::Q8Block]) -> f32 {
        // SAFETY: callers check `available()` first, so the CPU supports FEAT_DotProd.
        unsafe { vec_dot_dotprod(w_scales, w_qs, x) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn vec_dot_dotprod(w_scales: &[f32], w_qs: &[[i8; QK8_0]], x: &[super::Q8Block]) -> f32 {
        use std::arch::aarch64::{
            vcvtq_f32_s32, vdotq_s32, vdupq_n_f32, vfmaq_f32, vgetq_lane_f32,
        };
        let nb = x.len().min(w_scales.len()).min(w_qs.len());
        let pairs = nb / 2;
        // SAFETY: every block is exactly 32 bytes, so the loads at offsets 0 and 16 are in
        // bounds; indices stay below `nb`, which is bounded by all three slice lengths.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mut even = vdupq_n_f32(0.0);
            let mut odd = vdupq_n_f32(0.0);
            // Iterate pairs by zip (no bounds checks in the hot loop).
            let pairs_iter = w_scales[..2 * pairs]
                .chunks_exact(2)
                .zip(w_qs[..2 * pairs].chunks_exact(2))
                .zip(x[..2 * pairs].chunks_exact(2));
            for ((ws, wq), xb) in pairs_iter {
                let (w0, x0) = (wq[0].as_ptr(), xb[0].qs.as_ptr());
                let l0 = vdotq_s32(
                    vdotq_s32(zero, vld1q_s8(w0), vld1q_s8(x0)),
                    vld1q_s8(w0.add(16)),
                    vld1q_s8(x0.add(16)),
                );
                even = vfmaq_f32(even, vcvtq_f32_s32(l0), vdupq_n_f32(ws[0] * xb[0].d));
                let (w1, x1) = (wq[1].as_ptr(), xb[1].qs.as_ptr());
                let l1 = vdotq_s32(
                    vdotq_s32(zero, vld1q_s8(w1), vld1q_s8(x1)),
                    vld1q_s8(w1.add(16)),
                    vld1q_s8(x1.add(16)),
                );
                odd = vfmaq_f32(odd, vcvtq_f32_s32(l1), vdupq_n_f32(ws[1] * xb[1].d));
            }
            let hsum = |v| {
                (vgetq_lane_f32::<0>(v) + vgetq_lane_f32::<1>(v))
                    + (vgetq_lane_f32::<2>(v) + vgetq_lane_f32::<3>(v))
            };
            let mut sumf = hsum(even) + hsum(odd);
            if nb & 1 == 1 {
                let ib = nb - 1;
                let mut isum = 0i32;
                for k in 0..QK8_0 {
                    isum += i32::from(w_qs[ib][k]) * i32::from(x[ib].qs[k]);
                }
                sumf = (isum as f32).mul_add(w_scales[ib] * x[ib].d, sumf);
            }
            sumf
        }
    }

    /// Four weight rows against one activation row, sharing each activation block load.
    /// Every row keeps its own even/odd accumulators in the same order as [`vec_dot`], so each
    /// result is bit-identical to calling [`vec_dot`] on that row.
    pub fn vec_dot4(
        scales: [&[f32]; 4],
        qs: [&[[i8; QK8_0]]; 4],
        x: &[super::Q8Block],
    ) -> [f32; 4] {
        // SAFETY: callers check `available()` first, so the CPU supports FEAT_DotProd.
        unsafe { vec_dot4_dotprod(scales, qs, x) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn vec_dot4_dotprod(
        scales: [&[f32]; 4],
        qs: [&[[i8; QK8_0]]; 4],
        x: &[super::Q8Block],
    ) -> [f32; 4] {
        use std::arch::aarch64::{
            float32x4_t, int8x16_t, vcvtq_f32_s32, vdotq_s32, vdupq_n_f32, vfmaq_f32,
            vgetq_lane_f32,
        };
        let nb = x.len();
        if scales.iter().any(|s| s.len() < nb) || qs.iter().any(|q| q.len() < nb) {
            return [0.0; 4];
        }
        let pairs = nb / 2;
        // SAFETY: lengths checked above; each block is exactly 32 bytes, so loads at 0 and 16
        // stay in bounds; `get_unchecked` indices are below `nb`.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mut even: [float32x4_t; 4] = [vdupq_n_f32(0.0); 4];
            let mut odd: [float32x4_t; 4] = [vdupq_n_f32(0.0); 4];
            for p in 0..pairs {
                let i0 = 2 * p;
                let i1 = i0 + 1;
                let xb0 = x.get_unchecked(i0);
                let xb1 = x.get_unchecked(i1);
                let (xa0, xa1): (int8x16_t, int8x16_t) =
                    (vld1q_s8(xb0.qs.as_ptr()), vld1q_s8(xb0.qs.as_ptr().add(16)));
                let (xc0, xc1): (int8x16_t, int8x16_t) =
                    (vld1q_s8(xb1.qs.as_ptr()), vld1q_s8(xb1.qs.as_ptr().add(16)));
                for r in 0..4 {
                    let w0 = qs[r].get_unchecked(i0).as_ptr();
                    let l0 = vdotq_s32(
                        vdotq_s32(zero, vld1q_s8(w0), xa0),
                        vld1q_s8(w0.add(16)),
                        xa1,
                    );
                    even[r] = vfmaq_f32(
                        even[r],
                        vcvtq_f32_s32(l0),
                        vdupq_n_f32(*scales[r].get_unchecked(i0) * xb0.d),
                    );
                    let w1 = qs[r].get_unchecked(i1).as_ptr();
                    let l1 = vdotq_s32(
                        vdotq_s32(zero, vld1q_s8(w1), xc0),
                        vld1q_s8(w1.add(16)),
                        xc1,
                    );
                    odd[r] = vfmaq_f32(
                        odd[r],
                        vcvtq_f32_s32(l1),
                        vdupq_n_f32(*scales[r].get_unchecked(i1) * xb1.d),
                    );
                }
            }
            let hsum = |v| {
                (vgetq_lane_f32::<0>(v) + vgetq_lane_f32::<1>(v))
                    + (vgetq_lane_f32::<2>(v) + vgetq_lane_f32::<3>(v))
            };
            let mut out = [0f32; 4];
            for r in 0..4 {
                let mut sumf = hsum(even[r]) + hsum(odd[r]);
                if nb & 1 == 1 {
                    let ib = nb - 1;
                    let mut isum = 0i32;
                    for k in 0..QK8_0 {
                        isum += i32::from(qs[r][ib][k]) * i32::from(x[ib].qs[k]);
                    }
                    sumf = (isum as f32).mul_add(scales[r][ib] * x[ib].d, sumf);
                }
                out[r] = sumf;
            }
            out
        }
    }

    pub fn lane_sums(wq: &[i8; QK8_0], xq: &[i8; QK8_0]) -> [i32; 4] {
        // SAFETY: callers check `available()` first, so the CPU supports FEAT_DotProd.
        unsafe { lane_sums_dotprod(wq, xq) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn lane_sums_dotprod(wq: &[i8; QK8_0], xq: &[i8; QK8_0]) -> [i32; 4] {
        // SAFETY: both arrays are exactly 32 bytes, so the two 16-byte loads at offsets 0 and 16
        // stay in bounds, and `out` is a 4-lane i32 buffer for the store.
        unsafe {
            let w0 = vld1q_s8(wq.as_ptr());
            let w1 = vld1q_s8(wq.as_ptr().add(16));
            let x0 = vld1q_s8(xq.as_ptr());
            let x1 = vld1q_s8(xq.as_ptr().add(16));
            let acc = std::arch::aarch64::vdotq_s32(vdupq_n_s32(0), w0, x0);
            let acc = std::arch::aarch64::vdotq_s32(acc, w1, x1);
            let mut out = [0i32; 4];
            vst1q_s32(out.as_mut_ptr(), acc);
            out
        }
    }
}

/// Bit-exact `ggml_vec_dot_q8_0_q8_0` (NEON dotprod branch) on pre-unpacked weight blocks.
#[inline]
fn vec_dot_q8_0_unpacked(w_scales: &[f32], w_qs: &[[i8; QK8_0]], x: &[Q8Block]) -> f32 {
    #[cfg(target_arch = "aarch64")]
    if neon_dotprod::available() {
        return neon_dotprod::vec_dot(w_scales, w_qs, x);
    }
    vec_dot_q8_0_unpacked_portable(w_scales, w_qs, x)
}

/// Portable reference for [`vec_dot_q8_0_unpacked`] (also the non-dotprod fallback).
fn vec_dot_q8_0_unpacked_portable(w_scales: &[f32], w_qs: &[[i8; QK8_0]], x: &[Q8Block]) -> f32 {
    let nb = x.len();
    let pairs = nb / 2;
    let mut sum_even = [0f32; 4];
    let mut sum_odd = [0f32; 4];
    for p in 0..pairs {
        let i0 = 2 * p;
        let i1 = i0 + 1;
        let s0 = w_scales[i0] * x[i0].d;
        let l0 = lane_sums_i8(&w_qs[i0], &x[i0].qs);
        sum_even[0] = (l0[0] as f32).mul_add(s0, sum_even[0]);
        sum_even[1] = (l0[1] as f32).mul_add(s0, sum_even[1]);
        sum_even[2] = (l0[2] as f32).mul_add(s0, sum_even[2]);
        sum_even[3] = (l0[3] as f32).mul_add(s0, sum_even[3]);

        let s1 = w_scales[i1] * x[i1].d;
        let l1 = lane_sums_i8(&w_qs[i1], &x[i1].qs);
        sum_odd[0] = (l1[0] as f32).mul_add(s1, sum_odd[0]);
        sum_odd[1] = (l1[1] as f32).mul_add(s1, sum_odd[1]);
        sum_odd[2] = (l1[2] as f32).mul_add(s1, sum_odd[2]);
        sum_odd[3] = (l1[3] as f32).mul_add(s1, sum_odd[3]);
    }
    let hsum = |v: [f32; 4]| (v[0] + v[1]) + (v[2] + v[3]);
    let mut sumf = hsum(sum_even) + hsum(sum_odd);
    if nb & 1 == 1 {
        let ib = nb - 1;
        let wq = &w_qs[ib];
        let xq = &x[ib].qs;
        let mut isum = 0i32;
        for k in 0..QK8_0 {
            isum += i32::from(wq[k]) * i32::from(xq[k]);
        }
        sumf = (isum as f32).mul_add(w_scales[ib] * x[ib].d, sumf);
    }
    sumf
}

/// Dot product of one stored weight row (34-byte blocks) with one quantized
/// activation row, in the exact accumulation order of `ggml_vec_dot_q8_0_q8_0`
/// (NEON dotprod branch).
#[cfg(test)]
fn vec_dot_q8_0(w_row: &[u8], x: &[Q8Block]) -> f32 {
    let nb = x.len();
    let mut scales = Vec::with_capacity(nb);
    let mut qs = Vec::with_capacity(nb);
    for blk in w_row.chunks_exact(Q8_0_BLOCK_BYTES).take(nb) {
        scales.push(f16_to_f32(u16::from_le_bytes([blk[0], blk[1]])));
        let mut q = [0i8; QK8_0];
        for (dst, &src) in q.iter_mut().zip(&blk[2..2 + QK8_0]) {
            *dst = src as i8;
        }
        qs.push(q);
    }
    vec_dot_q8_0_unpacked(&scales, &qs, x)
}

/// `y = x W^T` for a Q8_0 weight `[out, in]` and activations `x` `[rows, in]`, both
/// quantized as ggml does. Returns `[rows, out]` F32 on `x`'s device.
pub fn q8_matmul(w: &QTensor, x: &Tensor) -> Result<Tensor> {
    let mat = Q8Matrix::from_qtensor(w)?;
    let (rows, xin) = x.dims2()?;
    if xin != mat.inn {
        return Err(Error::Config(format!(
            "q8_matmul shape mismatch: weight [{}, {}] vs activations [{rows}, {xin}]",
            mat.out, mat.inn
        )));
    }
    let xv = host_f32(x)?;
    let xq = quantize_rows_q8_0(&xv, mat.inn)?;
    let y = mat.matmul_quantized(&xq);
    Ok(Tensor::from_vec(y, (rows, mat.out), &Device::Cpu)?.to_device(x.device())?)
}

enum Weight {
    /// Pre-unpacked CPU Q8_0 storage, computed with [`Q8Matrix::matmul_quantized`].
    Q8(Box<Q8Matrix>),
    /// Any other storage type (or GPU/Metal Q8_0), computed by candle's quantized matmul.
    Other(QMatMul),
}

/// `y = x W^T + b` with `W` kept in its storage type.
pub struct Linear {
    weight: Weight,
    bias: Option<Tensor>,
    bias_f32: Option<Vec<f32>>,
}

impl std::fmt::Debug for Linear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match &self.weight {
            Weight::Q8(q) => format!("Q8_0 [{}, {}]", q.out, q.inn),
            Weight::Other(_) => "other".to_string(),
        };
        f.debug_struct("Linear")
            .field("weight", &kind)
            .field("bias", &self.bias.is_some())
            .finish()
    }
}

impl Linear {
    pub fn new(weight: QTensor, bias: Option<Tensor>) -> Result<Self> {
        let bias_f32 = match &bias {
            Some(b) if b.device().is_cpu() => Some(host_f32(b)?),
            _ => None,
        };
        let weight = if weight.dtype() == GgmlDType::Q8_0 && weight.device().is_cpu() {
            Weight::Q8(Box::new(Q8Matrix::from_qtensor(&weight)?))
        } else {
            Weight::Other(QMatMul::from_qtensor(weight)?)
        };
        Ok(Self {
            weight,
            bias,
            bias_f32,
        })
    }

    /// True when this linear uses the pre-unpacked CPU Q8_0 path.
    pub fn is_cpu_q8(&self) -> bool {
        matches!(self.weight, Weight::Q8(_))
    }

    /// `x` is `[rows, in]`; the result is `[rows, out]`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = match &self.weight {
            Weight::Q8(m) => {
                let (rows, xin) = x.dims2()?;
                if xin != m.inn {
                    return Err(Error::Config(format!(
                        "q8_matmul shape mismatch: weight [{}, {}] vs activations [{rows}, {xin}]",
                        m.out, m.inn
                    )));
                }
                let xv = host_f32(x)?;
                let xq = quantize_rows_q8_0(&xv, m.inn)?;
                let mut yv = m.matmul_quantized(&xq);
                if let Some(bf) = &self.bias_f32 {
                    for row in yv.chunks_exact_mut(m.out) {
                        for (v, b) in row.iter_mut().zip(bf) {
                            *v += b;
                        }
                    }
                    return Ok(
                        Tensor::from_vec(yv, (rows, m.out), &Device::Cpu)?.to_device(x.device())?
                    );
                }
                Tensor::from_vec(yv, (rows, m.out), &Device::Cpu)?.to_device(x.device())?
            }
            Weight::Other(m) => m.forward(x)?,
        };
        match &self.bias {
            Some(b) => Ok(y.broadcast_add(b)?),
            None => Ok(y),
        }
    }

    /// Forward reusing pre-quantized Q8_0 activation rows `xq` (avoids re-quantizing
    /// shared inputs across `q/k/v` or `gate/up`). Falls back to `self.forward(x)` for
    /// non-Q8 or non-CPU weights.
    pub fn forward_q8(&self, xq: &[Vec<Q8Block>], x: &Tensor) -> Result<Tensor> {
        match &self.weight {
            Weight::Q8(m) => {
                let rows = xq.len();
                let mut yv = m.matmul_quantized(xq);
                if let Some(bf) = &self.bias_f32 {
                    for row in yv.chunks_exact_mut(m.out) {
                        for (v, b) in row.iter_mut().zip(bf) {
                            *v += b;
                        }
                    }
                    return Ok(
                        Tensor::from_vec(yv, (rows, m.out), &Device::Cpu)?.to_device(x.device())?
                    );
                }
                let y = Tensor::from_vec(yv, (rows, m.out), &Device::Cpu)?.to_device(x.device())?;
                match &self.bias {
                    Some(b) => Ok(y.broadcast_add(b)?),
                    None => Ok(y),
                }
            }
            Weight::Other(_) => self.forward(x),
        }
    }

    /// Direct host-slice forward for `[rows, in]` f32 input (avoids `Tensor` round-trips
    /// on CPU Q8_0 weights).
    pub fn forward_slice(&self, x: &[f32], rows: usize) -> Result<Vec<f32>> {
        if rows == 0 || x.len() % rows != 0 {
            return Err(Error::Config(format!(
                "linear input of length {} is not [{rows}, _]",
                x.len()
            )));
        }
        let in_dim = x.len() / rows;
        match &self.weight {
            Weight::Q8(m) => {
                if in_dim != m.inn {
                    return Err(Error::Config(format!(
                        "q8_matmul shape mismatch: weight [{}, {}] vs activations [{rows}, {in_dim}]",
                        m.out, m.inn
                    )));
                }
                let xq = quantize_rows_q8_0(x, m.inn)?;
                let mut yv = m.matmul_quantized(&xq);
                if let Some(bf) = &self.bias_f32 {
                    for row in yv.chunks_exact_mut(m.out) {
                        for (v, b) in row.iter_mut().zip(bf) {
                            *v += b;
                        }
                    }
                }
                Ok(yv)
            }
            Weight::Other(_) => {
                let xt = Tensor::from_slice(x, (rows, in_dim), &Device::Cpu)?;
                Ok(self.forward(&xt)?.flatten_all()?.to_vec1::<f32>()?)
            }
        }
    }

    /// Direct host-slice forward reusing pre-quantized Q8_0 activation rows.
    pub fn forward_q8_slice(
        &self,
        xq: &[Vec<Q8Block>],
        x_fallback: &[f32],
        rows: usize,
    ) -> Result<Vec<f32>> {
        match &self.weight {
            Weight::Q8(m) => {
                let mut yv = m.matmul_quantized(xq);
                if let Some(bf) = &self.bias_f32 {
                    for row in yv.chunks_exact_mut(m.out) {
                        for (v, b) in row.iter_mut().zip(bf) {
                            *v += b;
                        }
                    }
                }
                Ok(yv)
            }
            Weight::Other(_) => self.forward_slice(x_fallback, rows),
        }
    }
}

/// Loads a linear layer: weight `name` (quantized storage kept) and optional bias.
pub fn load_linear(
    gguf: &GgufFile,
    name: &str,
    bias: Option<&str>,
    device: &Device,
) -> Result<Linear> {
    let weight = gguf.load_qtensor(name, device)?;
    let bias = match bias {
        Some(b) => Some(load_dense(gguf, b, device)?),
        None => None,
    };
    Linear::new(weight, bias)
}

/// Loads a tensor as dense F32 on `device` (norm gains, biases, small tables).
pub fn load_dense(gguf: &GgufFile, name: &str, device: &Device) -> Result<Tensor> {
    Ok(gguf.load_qtensor(name, device)?.dequantize(device)?)
}

/// RMSNorm over the last axis of a host `f32` slice with pre-extracted gain slice `wv`.
pub fn rms_norm_with_gain(x: &Tensor, wv: &[f32], eps: f32) -> Result<Tensor> {
    let dims = x.dims().to_vec();
    let n = *dims
        .last()
        .ok_or_else(|| Error::Config("rms_norm on a scalar".into()))?;
    if wv.len() != n || n == 0 {
        return Err(Error::Config(format!(
            "rms_norm gain {} vs width {n}",
            wv.len()
        )));
    }
    let xv = host_f32(x)?;
    let mut out = Vec::with_capacity(xv.len());
    for row in xv.chunks_exact(n) {
        let sum: f64 = row.iter().map(|v| f64::from(v * v)).sum();
        let mean = (sum / n as f64) as f32;
        let scale = 1.0f32 / (mean + eps).sqrt();
        out.extend(row.iter().zip(wv).map(|(v, w)| (v * scale) * w));
    }
    Ok(Tensor::from_vec(out, dims, &Device::Cpu)?.to_device(x.device())?)
}

/// RMSNorm over the last axis, same arithmetic as ggml `rms_norm` followed by `mul`:
/// `sum` of `x*x` (each product in f32, accumulated in f64 like `ggml_float`),
/// `mean = (f32)(sum / n)`, `scale = 1 / sqrtf(mean + eps)` in f32, then
/// `(x * scale) * weight` in f32.
pub fn rms_norm(x: &Tensor, weight: &Tensor, eps: f32) -> Result<Tensor> {
    let wv = host_f32(weight)?;
    rms_norm_with_gain(x, &wv, eps)
}

/// ggml's `ggml_v_expf` constants, as exact f32 bit patterns of the C literals.
const LOG2E: f32 = f32::from_bits(0x3fb8_aa3b); // 0x1.715476p+0
const LN2_HI: f32 = f32::from_bits(0x3f31_7200); // 0x1.62e4p-1
const LN2_LO: f32 = f32::from_bits(0x35bf_be8e); // 0x1.7f7d1cp-20
const P_A: f32 = f32::from_bits(0x3f7f_fff6); // 0x1.ffffecp-1
const P_B: f32 = f32::from_bits(0x3eff_fedb); // 0x1.fffdb6p-2
const P_C: f32 = f32::from_bits(0x3e2a_af33); // 0x1.555e66p-3
const P_D: f32 = f32::from_bits(0x3d2b_9f17); // 0x1.573e2ep-5
const P_E: f32 = f32::from_bits(0x3c07_2010); // 0x1.0e4020p-7

/// `ggml_v_expf` (ggml-cpu/vec.h, NEON): ggml's exp polynomial. ggml's softmax and
/// SiLU call it on arm64, so the oracle's values come from this function, not libm.
/// Each NEON select becomes the per-element branch with the same condition.
pub fn ggml_expf(x: f32) -> f32 {
    let r = f32::from_bits(0x4b40_0000); // 0x1.8p23
    let z = x.mul_add(LOG2E, r); // fma(x, log2(e), r)
    let n = z - r;
    let b = (-n).mul_add(LN2_LO, (-n).mul_add(LN2_HI, x));
    let e = z.to_bits() << 23;
    let k = f32::from_bits(e.wrapping_add(0x3f80_0000));
    let c = n.abs() > 126.0;
    let u = b * b;
    let p1 = P_C.mul_add(b, P_B);
    let p2 = P_E.mul_add(b, P_D);
    let p3 = p2.mul_add(u, p1);
    let j = p3.mul_add(u, P_A * b);
    if !c {
        return j.mul_add(k, k);
    }
    let d: u32 = if n <= 0.0 { 0x8200_0000 } else { 0 };
    let s1 = f32::from_bits(d.wrapping_add(0x7f00_0000));
    let s2 = f32::from_bits(e.wrapping_sub(d));
    if n.abs() > 192.0 {
        s1 * s1
    } else {
        s2.mul_add(j, s2) * s1
    }
}

/// `x / (1 + ggml_expf(-x))`, as ggml's NEON `ggml_v_silu`.
pub fn ggml_silu(x: f32) -> f32 {
    x / (1.0 + ggml_expf(-x))
}

/// SiLU over a tensor, computed on the host with [`ggml_silu`].
pub fn silu(x: &Tensor) -> Result<Tensor> {
    let dims = x.dims().to_vec();
    let v = host_f32(x)?;
    let out: Vec<f32> = v.into_iter().map(ggml_silu).collect();
    Ok(Tensor::from_vec(out, dims, x.device())?)
}

/// SwiGLU: `silu(gate) * up` (ggml `swiglu_split`), computed on the host.
pub fn swiglu(gate: &Tensor, up: &Tensor) -> Result<Tensor> {
    let dims = gate.dims().to_vec();
    let g = host_f32(gate)?;
    let u = host_f32(up)?;
    let out: Vec<f32> = g
        .into_iter()
        .zip(u)
        .map(|(a, b)| ggml_silu(a) * b)
        .collect();
    Ok(Tensor::from_vec(out, dims, gate.device())?)
}

/// Row-major f32 copy of a tensor on the host.
pub fn host_f32(x: &Tensor) -> Result<Vec<f32>> {
    Ok(x.to_device(&Device::Cpu)?
        .to_dtype(candle_core::DType::F32)?
        .flatten_all()?
        .to_vec1::<f32>()?)
}

/// `ggml_vec_dot_f32` for lengths that are multiples of 4 (NEON, GGML_F32_STEP 16):
/// four accumulators of four lanes fed by 16-element steps, reduced as
/// `vaddvq((s0 + s2) + (s1 + s3))`. Leftover 4-wide chunks go to accumulator 0.
#[inline]
pub fn dot_f32_ggml(x: &[f32], y: &[f32]) -> f32 {
    let n = x.len().min(y.len());
    let np = n & !15;
    let mut sum = [[0f32; 4]; 4];
    for (xc, yc) in x[..np].chunks_exact(16).zip(y[..np].chunks_exact(16)) {
        for j in 0..4 {
            for q in 0..4 {
                sum[j][q] = xc[4 * j + q].mul_add(yc[4 * j + q], sum[j][q]);
            }
        }
    }
    let np2 = n & !3;
    for (xc, yc) in x[np..np2].chunks_exact(4).zip(y[np..np2].chunks_exact(4)) {
        for q in 0..4 {
            sum[0][q] = xc[q].mul_add(yc[q], sum[0][q]);
        }
    }
    let mut lanes = [0f32; 4];
    for q in 0..4 {
        let x0 = sum[0][q] + sum[2][q];
        let x1 = sum[1][q] + sum[3][q];
        lanes[q] = x0 + x1;
    }
    let mut sumf = (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]);
    for (&xi, &yi) in x[np2..n].iter().zip(&y[np2..n]) {
        sumf += xi * yi;
    }
    sumf
}

/// `ggml_vec_dot_f32` over the cache window padded to `n_pad` keys (the oracle multiplies the
/// transposed V by the scores with `ne0 = n_kv_pad = 16`, masked keys carry probability 0).
/// NEON layout: four 4-lane accumulators, `fma` per 16-key block, then `x0 += x2`, `x1 += x3`,
/// `x0 += x1` and the pairwise horizontal add `(l0 + l1) + (l2 + l3)`.
pub fn value_sum_ggml(p: &[f32], value: impl Fn(usize) -> f32, n_pad: usize) -> f32 {
    let mut sum = [[0f32; 4]; 4];
    for base in (0..n_pad.next_multiple_of(16)).step_by(16) {
        for (j, acc) in sum.iter_mut().enumerate() {
            for (lane, a) in acc.iter_mut().enumerate() {
                let key = base + 4 * j + lane;
                if let Some(&w) = p.get(key) {
                    *a = w.mul_add(value(key), *a);
                }
            }
        }
    }
    let mut v = [0f32; 4];
    for lane in 0..4 {
        let x0 = sum[0][lane] + sum[2][lane];
        let x1 = sum[1][lane] + sum[3][lane];
        v[lane] = x0 + x1;
    }
    (v[0] + v[1]) + (v[2] + v[3])
}

/// Computes `value_sum_ggml` across all `hd` dimensions of a KV head in one contiguous pass
/// over `v_head` (`[keys, hd]` row-major). Bit-identical to calling `value_sum_ggml` per `d`,
/// with contiguous memory access and zero per-dimension heap allocations.
pub fn value_sum_ggml_head(p: &[f32], v_head: &[f32], hd: usize, out: &mut [f32]) {
    let mut sum = vec![0f32; 16 * hd];
    let n = p.len();
    for base in (0..n).step_by(16) {
        let end = (base + 16).min(n);
        for key in base..end {
            let slot = key - base;
            let w = p[key];
            let acc = &mut sum[slot * hd..(slot + 1) * hd];
            let vrow = &v_head[key * hd..(key + 1) * hd];
            for (a, &v) in acc.iter_mut().zip(vrow) {
                *a = w.mul_add(v, *a);
            }
        }
    }
    for (d, o) in out.iter_mut().enumerate().take(hd) {
        let mut v = [0f32; 4];
        for lane in 0..4 {
            let x0 = sum[lane * hd + d] + sum[(8 + lane) * hd + d];
            let x1 = sum[(4 + lane) * hd + d] + sum[(12 + lane) * hd + d];
            v[lane] = x0 + x1;
        }
        *o = (v[0] + v[1]) + (v[2] + v[3]);
    }
}

/// Softmax over the last axis (max-subtracted for stability).
pub fn softmax_last(x: &Tensor) -> Result<Tensor> {
    let last = x.rank() - 1;
    let max = x.max_keepdim(last)?;
    let e = x.broadcast_sub(&max)?.exp()?;
    let sum = e.sum_keepdim(last)?;
    Ok(e.broadcast_div(&sum)?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use candle_core::DType;

    fn values(t: &Tensor) -> Vec<f32> {
        t.flatten_all().unwrap().to_vec1::<f32>().unwrap()
    }

    fn assert_close(got: &[f32], want: &[f32], tol: f32) {
        assert_eq!(got.len(), want.len(), "len");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= tol, "got {got:?}, want {want:?}");
        }
    }

    #[test]
    fn ggml_expf_tracks_libm_exp_and_saturates() {
        // ggml_v_expf is a ~1 ulp polynomial: it must agree with libm exp over the
        // range softmax and SiLU reach, and underflow to 0 for large negatives.
        let mut worst = 0f64;
        let mut x = -87.0f32;
        while x <= 60.0 {
            let got = f64::from(ggml_expf(x));
            let want = f64::from(x).exp();
            worst = worst.max(((got - want) / want).abs());
            x += 0.0137;
        }
        assert!(worst < 1e-6, "worst relative error {worst}");
        assert_eq!(ggml_expf(f32::NEG_INFINITY), 0.0);
        assert_eq!(ggml_expf(-200.0), 0.0);
        assert!((ggml_silu(0.0)).abs() < 1e-12);
        assert!((ggml_silu(1.0) - 0.731_058_6).abs() < 1e-6);
    }

    #[test]
    fn rms_norm_matches_formula() {
        // x = [1, 2, 3, 4]: mean(x^2) = 7.5, inv = 1/sqrt(7.5 + eps).
        let x = Tensor::from_vec(vec![1f32, 2., 3., 4.], (1, 4), &Device::Cpu).unwrap();
        let w = Tensor::from_vec(vec![1f32, 0.5, 2., -1.], 4, &Device::Cpu).unwrap();
        let y = rms_norm(&x, &w, 1e-6).unwrap();
        let inv = 1.0f32 / (7.5f32 + 1e-6).sqrt();
        let want = [inv, inv * 2.0 * 0.5, inv * 3.0 * 2.0, -(inv * 4.0)];
        assert_close(&values(&y), &want, 1e-6);
        let ones = Tensor::ones(4, DType::F32, &Device::Cpu).unwrap();
        let plain = values(&rms_norm(&x, &ones, 0.0).unwrap());
        let ms: f32 = plain.iter().map(|v| v * v).sum::<f32>() / 4.0;
        assert!((ms - 1.0).abs() < 1e-5);
    }

    #[test]
    fn swiglu_matches_silu_times_up() {
        let g = Tensor::from_vec(vec![0f32, 1.0, -2.0], (1, 3), &Device::Cpu).unwrap();
        let u = Tensor::from_vec(vec![3f32, 2.0, -1.0], (1, 3), &Device::Cpu).unwrap();
        let y = swiglu(&g, &u).unwrap();
        // silu(0) = 0, silu(1) = 0.731058579, silu(-2) = -0.238405831.
        let want = [0.0, 0.731_058_6 * 2.0, -0.238_405_83 * -1.0];
        assert_close(&values(&y), &want, 1e-6);
    }

    #[test]
    fn softmax_rows_sum_to_one_and_mask_to_zero() {
        let x = Tensor::from_vec(
            vec![0f32, 0.0, f32::NEG_INFINITY, 1.0, 2.0, 3.0],
            (2, 3),
            &Device::Cpu,
        )
        .unwrap();
        let v = values(&softmax_last(&x).unwrap());
        assert_close(&v[..3], &[0.5, 0.5, 0.0], 1e-6);
        let e: Vec<f32> = [1f32, 2.0, 3.0].iter().map(|z| z.exp()).collect();
        let s: f32 = e.iter().sum();
        assert_close(&v[3..], &[e[0] / s, e[1] / s, e[2] / s], 1e-6);
    }

    #[test]
    fn f16_conversions_round_trip_and_round_ties_to_even() {
        assert_eq!(f32_to_f16(1.0), 0x3c00);
        assert_eq!(f32_to_f16(-2.0), 0xc000);
        assert_eq!(f32_to_f16(0.0), 0x0000);
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        // 1 + 2^-11 is exactly halfway between 1 and 1 + 2^-10: ties to even gives 1.
        assert_eq!(f32_to_f16(1.0 + 2f32.powi(-11)), 0x3c00);
        // 1 + 3 * 2^-11 is halfway between 1+2^-10 (odd) and 1+2^-9 (even): gives 1 + 2^-9.
        assert_eq!(f32_to_f16(1.0 + 3.0 * 2f32.powi(-11)), 0x3c02);
        // 0.05 in fp16: 0x2A66 = 614/1024 mantissa, value 0.04998779296875.
        assert_eq!(f32_to_f16(0.05), 0x2a66);
        assert_eq!(f16_to_f32(0x2a66), 0.049_987_793_f32);
        assert_eq!(f32_to_f16(70000.0), 0x7c00);
        // Largest value below the fp16 minimum normal rounds into the subnormal range.
        assert_eq!(f32_to_f16(2f32.powi(-24) * 0.5), 0x0000);
        assert_eq!(f32_to_f16(2f32.powi(-24) * 0.75), 0x0001);
    }

    #[test]
    fn quantize_row_matches_hand_computed_blocks() {
        // Block 0: amax = 127 so d = 1 and id = 1. Values 2.5, 3.5, -2.5, 0.5, 1.5 tie
        // at .5 and round to even: 2, 4, -2, 0, 2 (roundf would give 3, 4, -3, 1, 2).
        let mut b0 = [0f32; 32];
        b0[0] = 127.0;
        b0[1] = 2.5;
        b0[2] = 3.5;
        b0[3] = -2.5;
        b0[4] = 0.5;
        b0[5] = 1.5;
        // Block 1: all zero, so d = 0, id = 0, every q = 0.
        let mut x = b0.to_vec();
        x.extend([0f32; 32]);
        let q = quantize_row_q8_0(&x).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].d, 1.0);
        assert_eq!(&q[0].qs[..6], &[127, 2, 4, -2, 0, 2]);
        assert!(q[0].qs[6..].iter().all(|v| *v == 0));
        assert_eq!(q[1].d, 0.0);
        assert!(q[1].qs.iter().all(|v| *v == 0));
    }

    #[test]
    fn quantize_row_scale_is_fp16_rounded_and_ids_use_f32_d() {
        // amax = 6.35: d = 6.35 / 127 = 0.05 (f32), stored as fp16 0x2a66.
        // id = 1 / d (f32). x = 6.35 gives x * id = 127 (or 126.99999..) -> 127.
        let mut x = [0f32; 32];
        x[0] = 6.35;
        x[1] = -6.35;
        x[2] = 0.05;
        let q = quantize_row_q8_0(&x).unwrap();
        assert_eq!(q[0].d, f16_to_f32(0x2a66));
        assert_eq!(q[0].qs[0], 127);
        assert_eq!(q[0].qs[1], -127);
        // 0.05 * id is ~1.0 -> 1
        assert_eq!(q[0].qs[2], 1);
        assert!(quantize_row_q8_0(&[1.0; 31]).is_err());
    }

    fn q8_weight(rows: &[Vec<f32>]) -> QTensor {
        let inn = rows[0].len();
        let flat: Vec<f32> = rows.iter().flatten().copied().collect();
        let t = Tensor::from_vec(flat, (rows.len(), inn), &Device::Cpu).unwrap();
        QTensor::quantize(&t, GgmlDType::Q8_0).unwrap()
    }

    #[test]
    fn q8_matmul_matches_dense_reference_within_quant_error() {
        // 3 outputs, 64 inputs, 2 activation rows: compare with the float product.
        let w_rows: Vec<Vec<f32>> = (0..3)
            .map(|r| {
                (0..64)
                    .map(|i| ((i * 7 + r * 13) % 23) as f32 / 11.0 - 1.0)
                    .collect()
            })
            .collect();
        let qw = q8_weight(&w_rows);
        let xv: Vec<f32> = (0..128)
            .map(|i| ((i * 5) % 17) as f32 / 8.0 - 1.0)
            .collect();
        let x = Tensor::from_vec(xv.clone(), (2, 64), &Device::Cpu).unwrap();
        let y = values(&q8_matmul(&qw, &x).unwrap());
        for c in 0..2 {
            for r in 0..3 {
                let want: f32 = (0..64).map(|i| w_rows[r][i] * xv[c * 64 + i]).sum();
                let got = y[c * 3 + r];
                assert!((got - want).abs() < 0.05, "got {got}, want {want}");
            }
        }
    }

    #[test]
    fn vec_dot_fast_path_equals_portable_reference_bit_for_bit() {
        let mut seed = 0x1234_5678_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for nb in [1usize, 2, 3, 7, 32, 33, 96] {
            for _ in 0..50 {
                let mut w_qs = vec![[0i8; QK8_0]; nb];
                let mut x = Vec::with_capacity(nb);
                let mut scales = Vec::with_capacity(nb);
                for wb in w_qs.iter_mut() {
                    wb.iter_mut().for_each(|v| *v = (next() & 0xff) as u8 as i8);
                    let mut qs = [0i8; QK8_0];
                    qs.iter_mut().for_each(|v| *v = (next() & 0xff) as u8 as i8);
                    let d = (next() % 1000) as f32 * 1e-4 + 1e-5;
                    x.push(Q8Block { d, qs });
                    scales.push((next() % 1000) as f32 * 3e-5 + 1e-6);
                }
                let fast = vec_dot_q8_0_unpacked(&scales, &w_qs, &x);
                let slow = vec_dot_q8_0_unpacked_portable(&scales, &w_qs, &x);
                assert_eq!(fast.to_bits(), slow.to_bits(), "nb {nb}: {fast} vs {slow}");
            }
        }
    }

    #[test]
    fn matvec_tiles_equal_per_row_dot_products() {
        // Odd sizes exercise the 4-row tiles and the remainder rows.
        for (out, inn) in [(1usize, 64usize), (5, 96), (67, 1024), (130, 32)] {
            let mut seed = 0xabcd_u32 ^ (out as u32) << 8;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed
            };
            let nb = inn / QK8_0;
            let scales: Vec<f32> = (0..out * nb)
                .map(|_| (next() % 997) as f32 * 1e-4)
                .collect();
            let qs: Vec<[i8; QK8_0]> = (0..out * nb)
                .map(|_| {
                    let mut q = [0i8; QK8_0];
                    q.iter_mut().for_each(|v| *v = (next() & 0xff) as u8 as i8);
                    q
                })
                .collect();
            let xv: Vec<f32> = (0..inn)
                .map(|_| (next() % 2001) as f32 / 1000.0 - 1.0)
                .collect();
            let xq = quantize_rows_q8_0(&xv, inn).unwrap();
            let m = Q8Matrix {
                out,
                inn,
                nb,
                scales: scales.clone(),
                qs: qs.clone(),
            };
            let y = m.matmul_quantized(&xq);
            for r in 0..out {
                let want = vec_dot_q8_0_unpacked_portable(
                    &scales[r * nb..(r + 1) * nb],
                    &qs[r * nb..(r + 1) * nb],
                    &xq[0],
                );
                assert_eq!(y[r].to_bits(), want.to_bits(), "row {r} of {out}x{inn}");
            }
        }
    }

    #[test]
    fn lane_sums_fast_path_equals_scalar_reference() {
        // Deterministic pseudo-random blocks covering the full i8 range, including -128.
        let mut seed = 0x9e37_79b9_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed & 0xff) as u8 as i8
        };
        for _ in 0..2000 {
            let mut w = [0i8; QK8_0];
            let mut x = [0i8; QK8_0];
            w.iter_mut().for_each(|v| *v = next());
            x.iter_mut().for_each(|v| *v = next());
            assert_eq!(lane_sums_i8(&w, &x), lane_sums_i8_scalar(&w, &x));
        }
        let extreme = [i8::MIN; QK8_0];
        assert_eq!(
            lane_sums_i8(&extreme, &extreme),
            lane_sums_i8_scalar(&extreme, &extreme)
        );
    }

    #[test]
    fn q8_dot_with_single_block_matches_hand_value() {
        // Weight row: one block, d = 0.5, qs = 1..=32. Activation: one block, d = 2.0,
        // qs = 2 for all 32. Sum of qs_w * qs_x = 2 * (1+...+32) = 1056.
        // Scale = 0.5 * 2.0 = 1.0, so the dot is 1056.
        let mut row = Vec::new();
        row.extend(f32_to_f16(0.5).to_le_bytes());
        row.extend((1..=32).map(|v: i8| v as u8));
        let x = [Q8Block {
            d: 2.0,
            qs: [2; 32],
        }];
        assert_eq!(vec_dot_q8_0(&row, &x), 1056.0);
    }

    #[test]
    fn linear_applies_weight_transpose_and_bias_for_dense_weights() {
        let w = Tensor::from_vec(vec![1f32, 0., 0., 0., 1., 2.], (2, 3), &Device::Cpu).unwrap();
        let q = QTensor::quantize(&w, GgmlDType::F32).unwrap();
        let b = Tensor::from_vec(vec![10f32, -1.0], 2, &Device::Cpu).unwrap();
        let lin = Linear::new(q, Some(b)).unwrap();
        let x = Tensor::from_vec(vec![1f32, 2., 3.], (1, 3), &Device::Cpu).unwrap();
        // row 0: [1, 0, 0] . x + 10 = 11; row 1: [0, 1, 2] . x - 1 = 2 + 6 - 1 = 7.
        assert_close(&values(&lin.forward(&x).unwrap()), &[11.0, 7.0], 1e-5);
    }
}
