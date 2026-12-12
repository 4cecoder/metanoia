//! Quantized 2-bit super-block (`IQ2_S`, `IQ2_XS`, `Q2_K`) decoders and ARM64 NEON `SDOT` kernels.

use rayon::prelude::*;

use crate::nn::f16_to_f32;
use crate::qwen4_moe::ExpertQuant;

pub const QK_K: usize = 256;
pub const IQ2_XS_BLOCK_BYTES: usize = 74;
pub const IQ2_S_BLOCK_BYTES: usize = 82;
pub const Q2_K_BLOCK_BYTES: usize = 84;
const Q4_K_BLOCK_BYTES: usize = 144;
const Q8_0_SUPER_BLOCK_BYTES: usize = 272;
const Q8_0_SUB_BYTES: usize = 34;

/// Scale factor for `IQ2_S` / `IQ2_XS` odd-grid weights (`d * (2*sc + 1) * IQ2_SCALE_STEP * q_i8`),
/// matching GGML's fractional grid scaling so `w` stays well-conditioned for 8-bit `Q8_K` dot products.
const IQ2_SCALE_STEP: f32 = 0.0625;

#[derive(Debug, Clone, Copy)]
pub struct BlockIq2S {
    pub bytes: [u8; IQ2_S_BLOCK_BYTES],
}

#[derive(Debug, Clone, Copy)]
pub struct BlockIq2Xs {
    pub bytes: [u8; IQ2_XS_BLOCK_BYTES],
}

#[derive(Debug, Clone, Copy)]
pub struct BlockQ2K {
    pub bytes: [u8; Q2_K_BLOCK_BYTES],
}

#[derive(Debug, Clone)]
pub struct BlockQ8K {
    pub d: f32,
    pub qs: [i8; QK_K],
    pub bsums: [i16; QK_K / 16],
}

/// Quantizes `x` into `QK_K` (256-element) `BlockQ8K` super-blocks.
///
/// For each 256-element block:
/// - `amax = max(|x_i|)`
/// - `d = amax / 127.0`
/// - `qs[i] = (x[i] / d).round().clamp(-127.0, 127.0) as i8`
/// - `bsums[j] = sum(qs[j*16..(j+1)*16]) as i16`
pub fn quantize_row_q8_k(x: &[f32]) -> Vec<BlockQ8K> {
    let nb = x.len() / QK_K;
    let mut out = Vec::with_capacity(nb);
    for blk in x.chunks_exact(QK_K) {
        let mut amax = 0.0f32;
        for &v in blk {
            let a = v.abs();
            if a > amax {
                amax = a;
            }
        }
        let d = amax / 127.0;
        let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
        let mut qs = [0i8; QK_K];
        let mut bsums = [0i16; QK_K / 16];
        for (j, bsum) in bsums.iter_mut().enumerate() {
            let base = j * 16;
            let mut sum = 0i16;
            for l in 0..16 {
                let q = (blk[base + l] * inv_d).round().clamp(-127.0, 127.0) as i8;
                qs[base + l] = q;
                sum += i16::from(q);
            }
            *bsum = sum;
        }
        out.push(BlockQ8K { d, qs, bsums });
    }
    out
}

#[inline]
fn read_f16_le(bytes: &[u8], off: usize) -> f32 {
    f16_to_f32(u16::from_le_bytes([bytes[off], bytes[off + 1]]))
}

/// Decodes one 82-byte `IQ2_S` super-block into 256 `f32` weights.
///
/// Layout: `d: f16` `[0..2]`, `qs[64]` `[2..66]`, `qh[8]` `[66..74]`, `scales[8]` `[74..82]`.
pub fn dequantize_iq2_s_block(block: &[u8], out: &mut [f32; QK_K]) {
    if block.len() < IQ2_S_BLOCK_BYTES {
        out.fill(0.0);
        return;
    }
    let d = read_f16_le(block, 0);
    let qs = &block[2..66];
    let qh = &block[66..74];
    let scales = &block[74..82];

    for half in 0..2 {
        let q_half = &qs[half * 32..(half + 1) * 32];
        let is_base = half * 8;
        let out_half = half * 128;
        for k in 0..4 {
            let shift = k * 2;
            for p in 0..2 {
                let j = is_base + k * 2 + p;
                let sc_byte = scales[j >> 1];
                let sc = if (j & 1) == 0 {
                    sc_byte & 0x0F
                } else {
                    sc_byte >> 4
                };
                let qh_byte = qh[j >> 1];
                let qh_nib = if (j & 1) == 0 {
                    qh_byte & 0x0F
                } else {
                    qh_byte >> 4
                };
                let dl = d * ((2 * i32::from(sc) + 1) as f32) * IQ2_SCALE_STEP;
                let dst = &mut out[out_half + k * 32 + p * 16..out_half + k * 32 + p * 16 + 16];
                let q_src = &q_half[p * 16..p * 16 + 16];
                for l in 0..16 {
                    let q2 = (q_src[l] >> shift) & 3;
                    let q_base = (q2 as i8) * 2 - 3;
                    let sign = if ((qh_nib >> (l >> 2)) & 1) != 0 {
                        -1i8
                    } else {
                        1i8
                    };
                    dst[l] = dl * f32::from(q_base * sign);
                }
            }
        }
    }
}

/// Decodes one 74-byte `IQ2_XS` super-block into 256 `f32` weights.
///
/// Layout: `d: f16` `[0..2]`, `qs[64]` `[2..66]`, `scales[8]` `[66..74]`.
pub fn dequantize_iq2_xs_block(block: &[u8], out: &mut [f32; QK_K]) {
    if block.len() < IQ2_XS_BLOCK_BYTES {
        out.fill(0.0);
        return;
    }
    let d = read_f16_le(block, 0);
    let qs = &block[2..66];
    let scales = &block[66..74];

    for half in 0..2 {
        let q_half = &qs[half * 32..(half + 1) * 32];
        let is_base = half * 8;
        let out_half = half * 128;
        for k in 0..4 {
            let shift = k * 2;
            for p in 0..2 {
                let j = is_base + k * 2 + p;
                let sc_byte = scales[j >> 1];
                let sc = if (j & 1) == 0 {
                    sc_byte & 0x0F
                } else {
                    sc_byte >> 4
                };
                let dl = d * ((2 * i32::from(sc) + 1) as f32) * IQ2_SCALE_STEP;
                let dst = &mut out[out_half + k * 32 + p * 16..out_half + k * 32 + p * 16 + 16];
                let q_src = &q_half[p * 16..p * 16 + 16];
                for l in 0..16 {
                    let q2 = (q_src[l] >> shift) & 3;
                    let q_i8 = (q2 as i8) * 2 - 3;
                    dst[l] = dl * f32::from(q_i8);
                }
            }
        }
    }
}

/// Decodes one 84-byte GGML `Q2_K` super-block into 256 `f32` weights.
///
/// Layout: `scales[16]` `[0..16]`, `qs[64]` `[16..80]`, `d: f16` `[80..82]`, `dmin: f16` `[82..84]`.
pub fn dequantize_q2_k_block(block: &[u8], out: &mut [f32; QK_K]) {
    if block.len() < Q2_K_BLOCK_BYTES {
        out.fill(0.0);
        return;
    }
    let scales = &block[0..16];
    let qs = &block[16..80];
    let d = read_f16_le(block, 80);
    let dmin = read_f16_le(block, 82);

    for half in 0..2 {
        let q_half = &qs[half * 32..(half + 1) * 32];
        let is_base = half * 8;
        let out_half = half * 128;
        for k in 0..4 {
            let shift = k * 2;
            for p in 0..2 {
                let j = is_base + k * 2 + p;
                let sc_byte = scales[j];
                let dl = d * f32::from(sc_byte & 0x0F);
                let ml = dmin * f32::from(sc_byte >> 4);
                let dst = &mut out[out_half + k * 32 + p * 16..out_half + k * 32 + p * 16 + 16];
                let q_src = &q_half[p * 16..p * 16 + 16];
                for l in 0..16 {
                    let qv = (q_src[l] >> shift) & 3;
                    dst[l] = dl * f32::from(qv) - ml;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Portable scalar dot kernels (exact integer math parity with dequantize_*)
// ---------------------------------------------------------------------------

fn vec_dot_iq2_s_scalar(row: &[u8], xq: &[BlockQ8K]) -> f32 {
    let mut sumf = 0.0f32;
    for (blk, xb) in row.chunks_exact(IQ2_S_BLOCK_BYTES).zip(xq.iter()) {
        let d = read_f16_le(blk, 0);
        let qs = &blk[2..66];
        let qh = &blk[66..74];
        let scales = &blk[74..82];
        let mut isum = 0i32;

        for half in 0..2 {
            let q_half = &qs[half * 32..(half + 1) * 32];
            let is_base = half * 8;
            let x_half = half * 128;
            for k in 0..4 {
                let shift = k * 2;
                for p in 0..2 {
                    let j = is_base + k * 2 + p;
                    let sc_byte = scales[j >> 1];
                    let sc = if (j & 1) == 0 {
                        sc_byte & 0x0F
                    } else {
                        sc_byte >> 4
                    };
                    let qh_byte = qh[j >> 1];
                    let qh_nib = if (j & 1) == 0 {
                        qh_byte & 0x0F
                    } else {
                        qh_byte >> 4
                    };
                    let q_src = &q_half[p * 16..p * 16 + 16];
                    let x_src = &xb.qs[x_half + k * 32 + p * 16..x_half + k * 32 + p * 16 + 16];
                    let mut sub = 0i32;
                    for l in 0..16 {
                        let q2 = (q_src[l] >> shift) & 3;
                        let q_base = (q2 as i8) * 2 - 3;
                        let sign = if ((qh_nib >> (l >> 2)) & 1) != 0 {
                            -1i8
                        } else {
                            1i8
                        };
                        sub += i32::from(q_base * sign) * i32::from(x_src[l]);
                    }
                    isum += (2 * i32::from(sc) + 1) * sub;
                }
            }
        }
        sumf = (isum as f32).mul_add(d * xb.d * IQ2_SCALE_STEP, sumf);
    }
    sumf
}

fn vec_dot_iq2_xs_scalar(row: &[u8], xq: &[BlockQ8K]) -> f32 {
    let mut sumf = 0.0f32;
    for (blk, xb) in row.chunks_exact(IQ2_XS_BLOCK_BYTES).zip(xq.iter()) {
        let d = read_f16_le(blk, 0);
        let qs = &blk[2..66];
        let scales = &blk[66..74];
        let mut isum = 0i32;

        for half in 0..2 {
            let q_half = &qs[half * 32..(half + 1) * 32];
            let is_base = half * 8;
            let x_half = half * 128;
            for k in 0..4 {
                let shift = k * 2;
                for p in 0..2 {
                    let j = is_base + k * 2 + p;
                    let sc_byte = scales[j >> 1];
                    let sc = if (j & 1) == 0 {
                        sc_byte & 0x0F
                    } else {
                        sc_byte >> 4
                    };
                    let q_src = &q_half[p * 16..p * 16 + 16];
                    let x_src = &xb.qs[x_half + k * 32 + p * 16..x_half + k * 32 + p * 16 + 16];
                    let mut sub = 0i32;
                    for l in 0..16 {
                        let q2 = (q_src[l] >> shift) & 3;
                        let q_i8 = (q2 as i8) * 2 - 3;
                        sub += i32::from(q_i8) * i32::from(x_src[l]);
                    }
                    isum += (2 * i32::from(sc) + 1) * sub;
                }
            }
        }
        sumf = (isum as f32).mul_add(d * xb.d * IQ2_SCALE_STEP, sumf);
    }
    sumf
}

fn quantize_residual_q8_k(x_f32: &[f32], xq: &[BlockQ8K]) -> Vec<BlockQ8K> {
    let nb = xq.len().min(x_f32.len() / QK_K);
    let mut out = Vec::with_capacity(nb);
    let mut res = [0.0f32; QK_K];
    for b in 0..nb {
        let xb = &xq[b];
        let blk = &x_f32[b * QK_K..(b + 1) * QK_K];
        let mut amax = 0.0f32;
        for i in 0..QK_K {
            let r = blk[i] - xb.d * f32::from(xb.qs[i]);
            res[i] = r;
            let a = r.abs();
            if a > amax {
                amax = a;
            }
        }
        let d = amax / 127.0;
        let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
        let mut qs = [0i8; QK_K];
        let mut bsums = [0i16; QK_K / 16];
        for (j, bsum) in bsums.iter_mut().enumerate() {
            let base = j * 16;
            let mut sum = 0i16;
            for l in 0..16 {
                let q = (res[base + l] * inv_d).round().clamp(-127.0, 127.0) as i8;
                qs[base + l] = q;
                sum += i16::from(q);
            }
            *bsum = sum;
        }
        out.push(BlockQ8K { d, qs, bsums });
    }
    out
}

fn vec_dot_q2_k_scalar(row: &[u8], xq: &[BlockQ8K], xr: Option<&[BlockQ8K]>) -> f32 {
    let mut sumf = 0.0f32;
    for (b, (blk, xb)) in row
        .chunks_exact(Q2_K_BLOCK_BYTES)
        .zip(xq.iter())
        .enumerate()
    {
        let scales = &blk[0..16];
        let qs = &blk[16..80];
        let d = read_f16_le(blk, 80);
        let dmin = read_f16_le(blk, 82);
        let xrb = xr.and_then(|s| s.get(b));
        let mut isum = 0i32;
        let mut summs = 0i32;
        let mut isum_r = 0i32;
        let mut summs_r = 0i32;

        for half in 0..2 {
            let q_half = &qs[half * 32..(half + 1) * 32];
            let is_base = half * 8;
            let x_half = half * 128;
            for k in 0..4 {
                let shift = k * 2;
                for p in 0..2 {
                    let j = is_base + k * 2 + p;
                    let sc_byte = scales[j];
                    let sc = i32::from(sc_byte & 0x0F);
                    let mn = i32::from(sc_byte >> 4);
                    summs += mn * i32::from(xb.bsums[j]);
                    let q_src = &q_half[p * 16..p * 16 + 16];
                    let x_src = &xb.qs[x_half + k * 32 + p * 16..x_half + k * 32 + p * 16 + 16];
                    let mut sub = 0i32;
                    for l in 0..16 {
                        let qv = (q_src[l] >> shift) & 3;
                        sub += i32::from(qv) * i32::from(x_src[l]);
                    }
                    isum += sc * sub;

                    if let Some(rb) = xrb {
                        summs_r += mn * i32::from(rb.bsums[j]);
                        let xr_src =
                            &rb.qs[x_half + k * 32 + p * 16..x_half + k * 32 + p * 16 + 16];
                        let mut sub_r = 0i32;
                        for l in 0..16 {
                            let qv = (q_src[l] >> shift) & 3;
                            sub_r += i32::from(qv) * i32::from(xr_src[l]);
                        }
                        isum_r += sc * sub_r;
                    }
                }
            }
        }
        sumf += d * xb.d * (isum as f32) - dmin * xb.d * (summs as f32);
        if let Some(rb) = xrb {
            sumf += d * rb.d * (isum_r as f32) - dmin * rb.d * (summs_r as f32);
        }
    }
    sumf
}

#[inline]
fn get_scale_min_k4(j: usize, q: &[u8]) -> (u8, u8) {
    if j < 4 {
        (q[j] & 63, q[j + 4] & 63)
    } else {
        let d = (q[j + 4] & 0x0F) | ((q[j - 4] >> 6) << 4);
        let m = (q[j + 4] >> 4) | ((q[j] >> 6) << 4);
        (d, m)
    }
}

fn vec_dot_q4_k_scalar(row: &[u8], xq: &[BlockQ8K]) -> f32 {
    let mut sumf = 0.0f32;
    for (blk, xb) in row.chunks_exact(Q4_K_BLOCK_BYTES).zip(xq.iter()) {
        let d = read_f16_le(blk, 0);
        let dmin = read_f16_le(blk, 2);
        let scales = &blk[4..16];
        let qs = &blk[16..144];
        let mut isum = 0i32;
        let mut summs = 0i32;

        for j in 0..4 {
            let (sc0, m0) = get_scale_min_k4(2 * j, scales);
            let (sc1, m1) = get_scale_min_k4(2 * j + 1, scales);
            let q_chunk = &qs[j * 32..(j + 1) * 32];
            let x_lo = &xb.qs[j * 64..j * 64 + 32];
            let x_hi = &xb.qs[j * 64 + 32..j * 64 + 64];

            let mut sub0 = 0i32;
            let mut sub1 = 0i32;
            for l in 0..32 {
                sub0 += i32::from(q_chunk[l] & 0x0F) * i32::from(x_lo[l]);
                sub1 += i32::from(q_chunk[l] >> 4) * i32::from(x_hi[l]);
            }
            isum += i32::from(sc0) * sub0 + i32::from(sc1) * sub1;
            let bs0 = i32::from(xb.bsums[j * 4]) + i32::from(xb.bsums[j * 4 + 1]);
            let bs1 = i32::from(xb.bsums[j * 4 + 2]) + i32::from(xb.bsums[j * 4 + 3]);
            summs += i32::from(m0) * bs0 + i32::from(m1) * bs1;
        }
        sumf += d * xb.d * (isum as f32) - dmin * xb.d * (summs as f32);
    }
    sumf
}

fn vec_dot_q8_0_scalar(row: &[u8], x_f32: &[f32]) -> f32 {
    let mut sumf = 0.0f32;
    for (sup_idx, sup_blk) in row.chunks_exact(Q8_0_SUPER_BLOCK_BYTES).enumerate() {
        let x_sup = &x_f32[sup_idx * QK_K..(sup_idx + 1) * QK_K];
        for sb in 0..8 {
            let sub = &sup_blk[sb * Q8_0_SUB_BYTES..(sb + 1) * Q8_0_SUB_BYTES];
            let d = read_f16_le(sub, 0);
            let xs = &x_sup[sb * 32..(sb + 1) * 32];
            let mut acc = 0.0f32;
            for l in 0..32 {
                acc = f32::from(sub[2 + l] as i8).mul_add(xs[l], acc);
            }
            sumf = d.mul_add(acc, sumf);
        }
    }
    sumf
}

// ---------------------------------------------------------------------------
// ARM64 NEON SDOT 4-row kernels
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
#[allow(unsafe_code, clippy::incompatible_msrv)]
mod neon_sdot {
    use super::{
        read_f16_le, BlockQ8K, IQ2_SCALE_STEP, IQ2_S_BLOCK_BYTES, IQ2_XS_BLOCK_BYTES,
        Q2_K_BLOCK_BYTES,
    };

    /// 16-entry sign LUT mapping a 4-bit `qh` nibble to 4 lane signs (`+1` or `-1`).
    static SIGN_LUT: [[i32; 4]; 16] = [
        [1, 1, 1, 1],
        [-1, 1, 1, 1],
        [1, -1, 1, 1],
        [-1, -1, 1, 1],
        [1, 1, -1, 1],
        [-1, 1, -1, 1],
        [1, -1, -1, 1],
        [-1, -1, -1, 1],
        [1, 1, 1, -1],
        [-1, 1, 1, -1],
        [1, -1, 1, -1],
        [-1, -1, 1, -1],
        [1, 1, -1, -1],
        [-1, 1, -1, -1],
        [1, -1, -1, -1],
        [-1, -1, -1, -1],
    ];

    #[inline]
    pub fn available() -> bool {
        std::arch::is_aarch64_feature_detected!("dotprod")
    }

    /// 4-row ARM64 NEON `SDOT` kernel for `IQ2_S` (82 B / 256 weights).
    pub fn vec_dot4_iq2_s(rows: [&[u8]; 4], xq: &[BlockQ8K]) -> [f32; 4] {
        // SAFETY: callers check `available()` first, guaranteeing FEAT_DotProd.
        unsafe { vec_dot4_iq2_s_dotprod(rows, xq) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn vec_dot4_iq2_s_dotprod(rows: [&[u8]; 4], xq: &[BlockQ8K]) -> [f32; 4] {
        use std::arch::aarch64::{
            vaddvq_s32, vandq_u8, vdotq_s32, vdupq_n_s32, vdupq_n_s8, vdupq_n_u8, vld1q_s32,
            vld1q_s8, vld1q_u8, vmlaq_n_s32, vmulq_s32, vreinterpretq_s8_u8, vshlq_n_u8,
            vshrq_n_u8, vsubq_s8,
        };

        let nb = xq.len();
        let row_bytes = nb * IQ2_S_BLOCK_BYTES;
        if rows.iter().any(|r| r.len() < row_bytes) {
            return [0.0; 4];
        }

        let mut acc = [0.0f32; 4];
        // SAFETY: `rows[r].len() >= nb * IQ2_S_BLOCK_BYTES` verified above; each `xb.qs` is
        // 256 bytes, so all 16-byte loads at offsets `0..256` step 16 stay in bounds.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mask3 = vdupq_n_u8(3);
            let three = vdupq_n_s8(3);

            for b in 0..nb {
                let xb = xq.get_unchecked(b);
                let xp = xb.qs.as_ptr();
                let xd_step = xb.d * IQ2_SCALE_STEP;
                let off = b * IQ2_S_BLOCK_BYTES;

                // Load all 16 activation 16-byte vectors once and reuse across all 4 weight rows.
                let xv = [
                    vld1q_s8(xp),
                    vld1q_s8(xp.add(16)),
                    vld1q_s8(xp.add(32)),
                    vld1q_s8(xp.add(48)),
                    vld1q_s8(xp.add(64)),
                    vld1q_s8(xp.add(80)),
                    vld1q_s8(xp.add(96)),
                    vld1q_s8(xp.add(112)),
                    vld1q_s8(xp.add(128)),
                    vld1q_s8(xp.add(144)),
                    vld1q_s8(xp.add(160)),
                    vld1q_s8(xp.add(176)),
                    vld1q_s8(xp.add(192)),
                    vld1q_s8(xp.add(208)),
                    vld1q_s8(xp.add(224)),
                    vld1q_s8(xp.add(240)),
                ];

                for r in 0..4 {
                    let blk = rows[r].get_unchecked(off..off + IQ2_S_BLOCK_BYTES);
                    let d = read_f16_le(blk, 0);
                    let bp = blk.as_ptr();
                    let mut isum_v = zero;

                    for half in 0..2 {
                        let mut q_lo = vld1q_u8(bp.add(2 + half * 32));
                        let mut q_hi = vld1q_u8(bp.add(2 + half * 32 + 16));
                        let is_base = half * 8;

                        for k in 0..4 {
                            let j0 = is_base + k * 2;
                            let sc_byte = *blk.get_unchecked(74 + (j0 >> 1));
                            let qh_byte = *blk.get_unchecked(66 + (j0 >> 1));

                            let sc0 = 2 * i32::from(sc_byte & 0x0F) + 1;
                            let sc1 = 2 * i32::from(sc_byte >> 4) + 1;
                            let qh0 = usize::from(qh_byte & 0x0F);
                            let qh1 = usize::from(qh_byte >> 4);

                            let w0 = vsubq_s8(
                                vreinterpretq_s8_u8(vshlq_n_u8::<1>(vandq_u8(q_lo, mask3))),
                                three,
                            );
                            let w1 = vsubq_s8(
                                vreinterpretq_s8_u8(vshlq_n_u8::<1>(vandq_u8(q_hi, mask3))),
                                three,
                            );

                            let d0 = vdotq_s32(zero, w0, xv[j0]);
                            let d1 = vdotq_s32(zero, w1, xv[j0 + 1]);

                            let s0 = vld1q_s32(SIGN_LUT.get_unchecked(qh0).as_ptr());
                            let s1 = vld1q_s32(SIGN_LUT.get_unchecked(qh1).as_ptr());

                            isum_v = vmlaq_n_s32(isum_v, vmulq_s32(d0, s0), sc0);
                            isum_v = vmlaq_n_s32(isum_v, vmulq_s32(d1, s1), sc1);

                            q_lo = vshrq_n_u8::<2>(q_lo);
                            q_hi = vshrq_n_u8::<2>(q_hi);
                        }
                    }
                    let isum = vaddvq_s32(isum_v);
                    acc[r] = (isum as f32).mul_add(d * xd_step, acc[r]);
                }
            }
        }
        acc
    }

    /// 4-row ARM64 NEON `SDOT` kernel for `IQ2_XS` (74 B / 256 weights).
    pub fn vec_dot4_iq2_xs(rows: [&[u8]; 4], xq: &[BlockQ8K]) -> [f32; 4] {
        // SAFETY: callers check `available()` first, guaranteeing FEAT_DotProd.
        unsafe { vec_dot4_iq2_xs_dotprod(rows, xq) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn vec_dot4_iq2_xs_dotprod(rows: [&[u8]; 4], xq: &[BlockQ8K]) -> [f32; 4] {
        use std::arch::aarch64::{
            vaddvq_s32, vandq_u8, vdotq_s32, vdupq_n_s32, vdupq_n_s8, vdupq_n_u8, vld1q_s8,
            vld1q_u8, vmlaq_n_s32, vreinterpretq_s8_u8, vshlq_n_u8, vshrq_n_u8, vsubq_s8,
        };

        let nb = xq.len();
        let row_bytes = nb * IQ2_XS_BLOCK_BYTES;
        if rows.iter().any(|r| r.len() < row_bytes) {
            return [0.0; 4];
        }

        let mut acc = [0.0f32; 4];
        // SAFETY: `rows[r].len() >= nb * IQ2_XS_BLOCK_BYTES` verified above; each `xb.qs` is
        // 256 bytes, so all 16-byte loads stay in bounds.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mask3 = vdupq_n_u8(3);
            let three = vdupq_n_s8(3);

            for b in 0..nb {
                let xb = xq.get_unchecked(b);
                let xp = xb.qs.as_ptr();
                let xd_step = xb.d * IQ2_SCALE_STEP;
                let off = b * IQ2_XS_BLOCK_BYTES;

                let xv = [
                    vld1q_s8(xp),
                    vld1q_s8(xp.add(16)),
                    vld1q_s8(xp.add(32)),
                    vld1q_s8(xp.add(48)),
                    vld1q_s8(xp.add(64)),
                    vld1q_s8(xp.add(80)),
                    vld1q_s8(xp.add(96)),
                    vld1q_s8(xp.add(112)),
                    vld1q_s8(xp.add(128)),
                    vld1q_s8(xp.add(144)),
                    vld1q_s8(xp.add(160)),
                    vld1q_s8(xp.add(176)),
                    vld1q_s8(xp.add(192)),
                    vld1q_s8(xp.add(208)),
                    vld1q_s8(xp.add(224)),
                    vld1q_s8(xp.add(240)),
                ];

                for r in 0..4 {
                    let blk = rows[r].get_unchecked(off..off + IQ2_XS_BLOCK_BYTES);
                    let d = read_f16_le(blk, 0);
                    let bp = blk.as_ptr();
                    let mut isum_v = zero;

                    for half in 0..2 {
                        let mut q_lo = vld1q_u8(bp.add(2 + half * 32));
                        let mut q_hi = vld1q_u8(bp.add(2 + half * 32 + 16));
                        let is_base = half * 8;

                        for k in 0..4 {
                            let j0 = is_base + k * 2;
                            let sc_byte = *blk.get_unchecked(66 + (j0 >> 1));
                            let sc0 = 2 * i32::from(sc_byte & 0x0F) + 1;
                            let sc1 = 2 * i32::from(sc_byte >> 4) + 1;

                            let w0 = vsubq_s8(
                                vreinterpretq_s8_u8(vshlq_n_u8::<1>(vandq_u8(q_lo, mask3))),
                                three,
                            );
                            let w1 = vsubq_s8(
                                vreinterpretq_s8_u8(vshlq_n_u8::<1>(vandq_u8(q_hi, mask3))),
                                three,
                            );

                            let d0 = vdotq_s32(zero, w0, xv[j0]);
                            let d1 = vdotq_s32(zero, w1, xv[j0 + 1]);

                            isum_v = vmlaq_n_s32(isum_v, d0, sc0);
                            isum_v = vmlaq_n_s32(isum_v, d1, sc1);

                            q_lo = vshrq_n_u8::<2>(q_lo);
                            q_hi = vshrq_n_u8::<2>(q_hi);
                        }
                    }
                    let isum = vaddvq_s32(isum_v);
                    acc[r] = (isum as f32).mul_add(d * xd_step, acc[r]);
                }
            }
        }
        acc
    }

    /// 4-row ARM64 NEON `SDOT` kernel for `Q2_K` (84 B / 256 weights) with optional `Q8_K` residual.
    pub fn vec_dot4_q2_k(rows: [&[u8]; 4], xq: &[BlockQ8K], xr: Option<&[BlockQ8K]>) -> [f32; 4] {
        // SAFETY: callers check `available()` first, guaranteeing FEAT_DotProd.
        unsafe { vec_dot4_q2_k_dotprod(rows, xq, xr) }
    }

    #[target_feature(enable = "neon,dotprod")]
    unsafe fn vec_dot4_q2_k_dotprod(
        rows: [&[u8]; 4],
        xq: &[BlockQ8K],
        xr: Option<&[BlockQ8K]>,
    ) -> [f32; 4] {
        use std::arch::aarch64::{
            vaddvq_s32, vandq_u8, vdotq_s32, vdupq_n_s32, vdupq_n_u8, vld1q_s8, vld1q_u8,
            vmlaq_n_s32, vreinterpretq_s8_u8, vshrq_n_u8,
        };

        let nb = xq.len();
        let row_bytes = nb * Q2_K_BLOCK_BYTES;
        if rows.iter().any(|r| r.len() < row_bytes) {
            return [0.0; 4];
        }
        let xr = xr.filter(|s| s.len() >= nb);

        let mut acc = [0.0f32; 4];
        // SAFETY: `rows[r].len() >= nb * Q2_K_BLOCK_BYTES` verified above; each `xb.qs` is
        // 256 bytes and `xb.bsums` has 16 elements.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mask3 = vdupq_n_u8(3);

            for b in 0..nb {
                let xb = xq.get_unchecked(b);
                let xp = xb.qs.as_ptr();
                let off = b * Q2_K_BLOCK_BYTES;

                let xv = [
                    vld1q_s8(xp),
                    vld1q_s8(xp.add(16)),
                    vld1q_s8(xp.add(32)),
                    vld1q_s8(xp.add(48)),
                    vld1q_s8(xp.add(64)),
                    vld1q_s8(xp.add(80)),
                    vld1q_s8(xp.add(96)),
                    vld1q_s8(xp.add(112)),
                    vld1q_s8(xp.add(128)),
                    vld1q_s8(xp.add(144)),
                    vld1q_s8(xp.add(160)),
                    vld1q_s8(xp.add(176)),
                    vld1q_s8(xp.add(192)),
                    vld1q_s8(xp.add(208)),
                    vld1q_s8(xp.add(224)),
                    vld1q_s8(xp.add(240)),
                ];

                if let Some(xr_slice) = xr {
                    let rb = xr_slice.get_unchecked(b);
                    let rp = rb.qs.as_ptr();
                    let rv = [
                        vld1q_s8(rp),
                        vld1q_s8(rp.add(16)),
                        vld1q_s8(rp.add(32)),
                        vld1q_s8(rp.add(48)),
                        vld1q_s8(rp.add(64)),
                        vld1q_s8(rp.add(80)),
                        vld1q_s8(rp.add(96)),
                        vld1q_s8(rp.add(112)),
                        vld1q_s8(rp.add(128)),
                        vld1q_s8(rp.add(144)),
                        vld1q_s8(rp.add(160)),
                        vld1q_s8(rp.add(176)),
                        vld1q_s8(rp.add(192)),
                        vld1q_s8(rp.add(208)),
                        vld1q_s8(rp.add(224)),
                        vld1q_s8(rp.add(240)),
                    ];

                    for r in 0..4 {
                        let blk = rows[r].get_unchecked(off..off + Q2_K_BLOCK_BYTES);
                        let d = read_f16_le(blk, 80);
                        let dmin = read_f16_le(blk, 82);
                        let bp = blk.as_ptr();
                        let mut isum_v = zero;
                        let mut isum_rv = zero;
                        let mut summs = 0i32;
                        let mut summs_r = 0i32;

                        for half in 0..2 {
                            let mut q_lo = vld1q_u8(bp.add(16 + half * 32));
                            let mut q_hi = vld1q_u8(bp.add(16 + half * 32 + 16));
                            let is_base = half * 8;

                            for k in 0..4 {
                                let j0 = is_base + k * 2;
                                let sb0 = *blk.get_unchecked(j0);
                                let sb1 = *blk.get_unchecked(j0 + 1);

                                let sc0 = i32::from(sb0 & 0x0F);
                                let mn0 = i32::from(sb0 >> 4);
                                let sc1 = i32::from(sb1 & 0x0F);
                                let mn1 = i32::from(sb1 >> 4);

                                summs += mn0 * i32::from(*xb.bsums.get_unchecked(j0))
                                    + mn1 * i32::from(*xb.bsums.get_unchecked(j0 + 1));
                                summs_r += mn0 * i32::from(*rb.bsums.get_unchecked(j0))
                                    + mn1 * i32::from(*rb.bsums.get_unchecked(j0 + 1));

                                let w0 = vreinterpretq_s8_u8(vandq_u8(q_lo, mask3));
                                let w1 = vreinterpretq_s8_u8(vandq_u8(q_hi, mask3));

                                isum_v = vmlaq_n_s32(isum_v, vdotq_s32(zero, w0, xv[j0]), sc0);
                                isum_v = vmlaq_n_s32(isum_v, vdotq_s32(zero, w1, xv[j0 + 1]), sc1);

                                isum_rv = vmlaq_n_s32(isum_rv, vdotq_s32(zero, w0, rv[j0]), sc0);
                                isum_rv =
                                    vmlaq_n_s32(isum_rv, vdotq_s32(zero, w1, rv[j0 + 1]), sc1);

                                q_lo = vshrq_n_u8::<2>(q_lo);
                                q_hi = vshrq_n_u8::<2>(q_hi);
                            }
                        }
                        let isum = vaddvq_s32(isum_v);
                        let isum_r = vaddvq_s32(isum_rv);
                        acc[r] += d * xb.d * (isum as f32) - dmin * xb.d * (summs as f32)
                            + d * rb.d * (isum_r as f32)
                            - dmin * rb.d * (summs_r as f32);
                    }
                } else {
                    for r in 0..4 {
                        let blk = rows[r].get_unchecked(off..off + Q2_K_BLOCK_BYTES);
                        let d = read_f16_le(blk, 80);
                        let dmin = read_f16_le(blk, 82);
                        let bp = blk.as_ptr();
                        let mut isum_v = zero;
                        let mut summs = 0i32;

                        for half in 0..2 {
                            let mut q_lo = vld1q_u8(bp.add(16 + half * 32));
                            let mut q_hi = vld1q_u8(bp.add(16 + half * 32 + 16));
                            let is_base = half * 8;

                            for k in 0..4 {
                                let j0 = is_base + k * 2;
                                let sb0 = *blk.get_unchecked(j0);
                                let sb1 = *blk.get_unchecked(j0 + 1);

                                let sc0 = i32::from(sb0 & 0x0F);
                                let mn0 = i32::from(sb0 >> 4);
                                let sc1 = i32::from(sb1 & 0x0F);
                                let mn1 = i32::from(sb1 >> 4);

                                summs += mn0 * i32::from(*xb.bsums.get_unchecked(j0))
                                    + mn1 * i32::from(*xb.bsums.get_unchecked(j0 + 1));

                                let w0 = vreinterpretq_s8_u8(vandq_u8(q_lo, mask3));
                                let w1 = vreinterpretq_s8_u8(vandq_u8(q_hi, mask3));

                                isum_v = vmlaq_n_s32(isum_v, vdotq_s32(zero, w0, xv[j0]), sc0);
                                isum_v = vmlaq_n_s32(isum_v, vdotq_s32(zero, w1, xv[j0 + 1]), sc1);

                                q_lo = vshrq_n_u8::<2>(q_lo);
                                q_hi = vshrq_n_u8::<2>(q_hi);
                            }
                        }
                        let isum = vaddvq_s32(isum_v);
                        acc[r] += d * xb.d * (isum as f32) - dmin * xb.d * (summs as f32);
                    }
                }
            }
        }
        acc
    }
}

// ---------------------------------------------------------------------------
// Parallel matvec driver & adaptive ExpertQuant dispatch
// ---------------------------------------------------------------------------

#[inline]
fn parallel_chunk_rows(rows: usize) -> usize {
    let threads = rayon::current_num_threads().max(1);
    (rows.div_ceil(threads).clamp(32, 256) & !3).max(4)
}

fn matvec_iq2_s(weights: &[u8], rows: usize, cols: usize, xq: &[BlockQ8K], y_out: &mut [f32]) {
    let nb = cols / QK_K;
    let row_bytes = nb * IQ2_S_BLOCK_BYTES;
    if rows == 0 || nb == 0 || weights.len() < rows * row_bytes || xq.len() < nb {
        let n = rows.min(y_out.len());
        y_out[..n].fill(0.0);
        return;
    }
    let xq = &xq[..nb];
    let chunk = parallel_chunk_rows(rows);

    #[cfg(target_arch = "aarch64")]
    let use_sdot = neon_sdot::available();

    let fill_chunk = |r0: usize, y_chunk: &mut [f32]| {
        #[cfg_attr(not(target_arch = "aarch64"), allow(unused_mut))]
        let mut local = 0usize;
        #[cfg(target_arch = "aarch64")]
        if use_sdot {
            while local + 4 <= y_chunk.len() {
                let r = r0 + local;
                let vals = neon_sdot::vec_dot4_iq2_s(
                    [
                        &weights[r * row_bytes..(r + 1) * row_bytes],
                        &weights[(r + 1) * row_bytes..(r + 2) * row_bytes],
                        &weights[(r + 2) * row_bytes..(r + 3) * row_bytes],
                        &weights[(r + 3) * row_bytes..(r + 4) * row_bytes],
                    ],
                    xq,
                );
                y_chunk[local..local + 4].copy_from_slice(&vals);
                local += 4;
            }
        }
        while local < y_chunk.len() {
            let r = r0 + local;
            y_chunk[local] = vec_dot_iq2_s_scalar(&weights[r * row_bytes..(r + 1) * row_bytes], xq);
            local += 1;
        }
    };

    let y = &mut y_out[..rows];
    if rows <= chunk {
        fill_chunk(0, y);
    } else {
        y.par_chunks_mut(chunk)
            .enumerate()
            .for_each(|(ci, y_chunk)| fill_chunk(ci * chunk, y_chunk));
    }
}

fn matvec_iq2_xs(weights: &[u8], rows: usize, cols: usize, xq: &[BlockQ8K], y_out: &mut [f32]) {
    let nb = cols / QK_K;
    let row_bytes = nb * IQ2_XS_BLOCK_BYTES;
    if rows == 0 || nb == 0 || weights.len() < rows * row_bytes || xq.len() < nb {
        let n = rows.min(y_out.len());
        y_out[..n].fill(0.0);
        return;
    }
    let xq = &xq[..nb];
    let chunk = parallel_chunk_rows(rows);

    #[cfg(target_arch = "aarch64")]
    let use_sdot = neon_sdot::available();

    let fill_chunk = |r0: usize, y_chunk: &mut [f32]| {
        #[cfg_attr(not(target_arch = "aarch64"), allow(unused_mut))]
        let mut local = 0usize;
        #[cfg(target_arch = "aarch64")]
        if use_sdot {
            while local + 4 <= y_chunk.len() {
                let r = r0 + local;
                let vals = neon_sdot::vec_dot4_iq2_xs(
                    [
                        &weights[r * row_bytes..(r + 1) * row_bytes],
                        &weights[(r + 1) * row_bytes..(r + 2) * row_bytes],
                        &weights[(r + 2) * row_bytes..(r + 3) * row_bytes],
                        &weights[(r + 3) * row_bytes..(r + 4) * row_bytes],
                    ],
                    xq,
                );
                y_chunk[local..local + 4].copy_from_slice(&vals);
                local += 4;
            }
        }
        while local < y_chunk.len() {
            let r = r0 + local;
            y_chunk[local] =
                vec_dot_iq2_xs_scalar(&weights[r * row_bytes..(r + 1) * row_bytes], xq);
            local += 1;
        }
    };

    let y = &mut y_out[..rows];
    if rows <= chunk {
        fill_chunk(0, y);
    } else {
        y.par_chunks_mut(chunk)
            .enumerate()
            .for_each(|(ci, y_chunk)| fill_chunk(ci * chunk, y_chunk));
    }
}

fn matvec_q2_k(
    weights: &[u8],
    rows: usize,
    cols: usize,
    xq: &[BlockQ8K],
    x_f32: &[f32],
    y_out: &mut [f32],
) {
    let nb = cols / QK_K;
    let row_bytes = nb * Q2_K_BLOCK_BYTES;
    if rows == 0 || nb == 0 || weights.len() < rows * row_bytes || xq.len() < nb {
        let n = rows.min(y_out.len());
        y_out[..n].fill(0.0);
        return;
    }
    let xq = &xq[..nb];
    let xr_buf = (x_f32.len() >= cols).then(|| quantize_residual_q8_k(&x_f32[..cols], xq));
    let xr = xr_buf.as_deref();
    let chunk = parallel_chunk_rows(rows);

    #[cfg(target_arch = "aarch64")]
    let use_sdot = neon_sdot::available();

    let fill_chunk = |r0: usize, y_chunk: &mut [f32]| {
        #[cfg_attr(not(target_arch = "aarch64"), allow(unused_mut))]
        let mut local = 0usize;
        #[cfg(target_arch = "aarch64")]
        if use_sdot {
            while local + 4 <= y_chunk.len() {
                let r = r0 + local;
                let vals = neon_sdot::vec_dot4_q2_k(
                    [
                        &weights[r * row_bytes..(r + 1) * row_bytes],
                        &weights[(r + 1) * row_bytes..(r + 2) * row_bytes],
                        &weights[(r + 2) * row_bytes..(r + 3) * row_bytes],
                        &weights[(r + 3) * row_bytes..(r + 4) * row_bytes],
                    ],
                    xq,
                    xr,
                );
                y_chunk[local..local + 4].copy_from_slice(&vals);
                local += 4;
            }
        }
        while local < y_chunk.len() {
            let r = r0 + local;
            y_chunk[local] =
                vec_dot_q2_k_scalar(&weights[r * row_bytes..(r + 1) * row_bytes], xq, xr);
            local += 1;
        }
    };

    let y = &mut y_out[..rows];
    if rows <= chunk {
        fill_chunk(0, y);
    } else {
        y.par_chunks_mut(chunk)
            .enumerate()
            .for_each(|(ci, y_chunk)| fill_chunk(ci * chunk, y_chunk));
    }
}

fn matvec_q4_k(weights: &[u8], rows: usize, cols: usize, xq: &[BlockQ8K], y_out: &mut [f32]) {
    let nb = cols / QK_K;
    let row_bytes = nb * Q4_K_BLOCK_BYTES;
    if rows == 0 || nb == 0 || weights.len() < rows * row_bytes || xq.len() < nb {
        let n = rows.min(y_out.len());
        y_out[..n].fill(0.0);
        return;
    }
    let xq = &xq[..nb];
    let chunk = parallel_chunk_rows(rows);
    let y = &mut y_out[..rows];
    y.par_chunks_mut(chunk)
        .enumerate()
        .for_each(|(ci, y_chunk)| {
            let r0 = ci * chunk;
            for (local, dst) in y_chunk.iter_mut().enumerate() {
                let r = r0 + local;
                *dst = vec_dot_q4_k_scalar(&weights[r * row_bytes..(r + 1) * row_bytes], xq);
            }
        });
}

fn matvec_q8_0(weights: &[u8], rows: usize, cols: usize, x_f32: &[f32], y_out: &mut [f32]) {
    let nb = cols / QK_K;
    let row_bytes = nb * Q8_0_SUPER_BLOCK_BYTES;
    if rows == 0 || nb == 0 || weights.len() < rows * row_bytes || x_f32.len() < cols {
        let n = rows.min(y_out.len());
        y_out[..n].fill(0.0);
        return;
    }
    let x_f32 = &x_f32[..cols];
    let chunk = parallel_chunk_rows(rows);
    let y = &mut y_out[..rows];
    y.par_chunks_mut(chunk)
        .enumerate()
        .for_each(|(ci, y_chunk)| {
            let r0 = ci * chunk;
            for (local, dst) in y_chunk.iter_mut().enumerate() {
                let r = r0 + local;
                *dst = vec_dot_q8_0_scalar(&weights[r * row_bytes..(r + 1) * row_bytes], x_f32);
            }
        });
}

/// Adaptive `match` dispatch on `ExpertQuant` for `y = W @ x` (`[rows, cols]`).
pub fn matvec_expert_quant_dispatch(
    quant: ExpertQuant,
    weights: &[u8],
    rows: usize,
    cols: usize,
    xq: &[BlockQ8K],
    x_f32: &[f32],
    y_out: &mut [f32],
) {
    let out_rows = rows.min(y_out.len());
    match quant {
        ExpertQuant::Iq2S => matvec_iq2_s(weights, out_rows, cols, xq, y_out),
        ExpertQuant::Iq2Xs => matvec_iq2_xs(weights, out_rows, cols, xq, y_out),
        ExpertQuant::Q2K => matvec_q2_k(weights, out_rows, cols, xq, x_f32, y_out),
        ExpertQuant::Q4K => matvec_q4_k(weights, out_rows, cols, xq, y_out),
        ExpertQuant::Q8_0 => matvec_q8_0(weights, out_rows, cols, x_f32, y_out),
    }
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)]
mod tests {
    use super::*;
    use crate::nn::f32_to_f16;

    struct Lcg(u64);
    impl Lcg {
        fn next_u32(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 32) as u32
        }
        fn next_f32(&mut self, scale: f32) -> f32 {
            let u = (self.next_u32() as f32) / (u32::MAX as f32);
            (u * 2.0 - 1.0) * scale
        }
    }

    fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
        let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
        for (&x, &y) in a.iter().zip(b.iter()) {
            dot += f64::from(x) * f64::from(y);
            na += f64::from(x) * f64::from(x);
            nb += f64::from(y) * f64::from(y);
        }
        (dot / (na.sqrt() * nb.sqrt())) as f32
    }

    fn max_err(a: &[f32], b: &[f32]) -> f32 {
        a.iter()
            .zip(b.iter())
            .map(|(&x, &y)| (x - y).abs())
            .fold(0.0f32, f32::max)
    }

    #[test]
    fn quantize_row_q8_k_handles_zeros_and_bsums() {
        let zeros = vec![0.0f32; QK_K];
        let qz = quantize_row_q8_k(&zeros);
        assert_eq!(qz.len(), 1);
        assert_eq!(qz[0].d, 0.0);
        assert!(qz[0].qs.iter().all(|&v| v == 0));
        assert!(qz[0].bsums.iter().all(|&v| v == 0));

        let mut rng = Lcg(0xCAFE_BABE);
        let x: Vec<f32> = (0..512).map(|_| rng.next_f32(1.0)).collect();
        let xq = quantize_row_q8_k(&x);
        assert_eq!(xq.len(), 2);
        for blk in &xq {
            assert!(blk.d.is_finite() && blk.d > 0.0);
            for j in 0..16 {
                let expected: i16 = blk.qs[j * 16..(j + 1) * 16]
                    .iter()
                    .map(|&v| i16::from(v))
                    .sum();
                assert_eq!(blk.bsums[j], expected);
            }
        }
    }

    #[test]
    fn iq2_s_iq2_xs_q2_k_exact_parity_metrics() {
        let mut rng = Lcg(0x51A0_2026);
        let (rows, cols) = (512usize, 2048usize);
        let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(0.5)).collect();
        let xq = quantize_row_q8_k(&x);
        let nb = cols / QK_K;

        // IQ2_S
        let mut w_s = vec![0u8; rows * nb * IQ2_S_BLOCK_BYTES];
        let mut r_s = Lcg(0x1025 + rows as u64);
        for b in 0..(rows * nb) {
            let base = b * IQ2_S_BLOCK_BYTES;
            let d = f32_to_f16(0.03 + 0.02 * ((r_s.next_u32() & 7) as f32 / 7.0));
            w_s[base..base + 2].copy_from_slice(&d.to_le_bytes());
            for i in 2..IQ2_S_BLOCK_BYTES {
                w_s[base + i] = (r_s.next_u32() & 0xFF) as u8;
            }
            for s in 74..IQ2_S_BLOCK_BYTES {
                w_s[base + s] = (w_s[base + s] & 0xEE) | 0x11;
            }
        }
        let mut y_ref_s = vec![0.0f32; rows];
        let mut buf = [0.0f32; QK_K];
        for r in 0..rows {
            let mut acc = 0.0f32;
            for b in 0..nb {
                let off = (r * nb + b) * IQ2_S_BLOCK_BYTES;
                dequantize_iq2_s_block(&w_s[off..off + IQ2_S_BLOCK_BYTES], &mut buf);
                for i in 0..QK_K {
                    acc += buf[i] * x[b * QK_K + i];
                }
            }
            y_ref_s[r] = acc;
        }
        let mut y_got_s = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(ExpertQuant::Iq2S, &w_s, rows, cols, &xq, &x, &mut y_got_s);
        let err_s = max_err(&y_got_s, &y_ref_s);
        let cos_s = cosine_sim(&y_got_s, &y_ref_s);
        eprintln!("[quant_iq2] IQ2_S  [512x2048] max_abs_err={err_s:.6} cosine_sim={cos_s:.7}");
        assert!(err_s < 2e-2 && cos_s > 0.999);

        // IQ2_XS
        let mut w_xs = vec![0u8; rows * nb * IQ2_XS_BLOCK_BYTES];
        let mut r_xs = Lcg(0x3025 + rows as u64);
        for b in 0..(rows * nb) {
            let base = b * IQ2_XS_BLOCK_BYTES;
            let d = f32_to_f16(0.03 + 0.02 * ((r_xs.next_u32() & 7) as f32 / 7.0));
            w_xs[base..base + 2].copy_from_slice(&d.to_le_bytes());
            for i in 2..IQ2_XS_BLOCK_BYTES {
                w_xs[base + i] = (r_xs.next_u32() & 0xFF) as u8;
            }
            for s in 66..IQ2_XS_BLOCK_BYTES {
                w_xs[base + s] = (w_xs[base + s] & 0xEE) | 0x11;
            }
        }
        let mut y_ref_xs = vec![0.0f32; rows];
        for r in 0..rows {
            let mut acc = 0.0f32;
            for b in 0..nb {
                let off = (r * nb + b) * IQ2_XS_BLOCK_BYTES;
                dequantize_iq2_xs_block(&w_xs[off..off + IQ2_XS_BLOCK_BYTES], &mut buf);
                for i in 0..QK_K {
                    acc += buf[i] * x[b * QK_K + i];
                }
            }
            y_ref_xs[r] = acc;
        }
        let mut y_got_xs = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(
            ExpertQuant::Iq2Xs,
            &w_xs,
            rows,
            cols,
            &xq,
            &x,
            &mut y_got_xs,
        );
        let err_xs = max_err(&y_got_xs, &y_ref_xs);
        let cos_xs = cosine_sim(&y_got_xs, &y_ref_xs);
        eprintln!("[quant_iq2] IQ2_XS [512x2048] max_abs_err={err_xs:.6} cosine_sim={cos_xs:.7}");
        assert!(err_xs < 2e-2 && cos_xs > 0.999);

        // Q2_K
        let mut w_q2 = vec![0u8; rows * nb * Q2_K_BLOCK_BYTES];
        let mut r_q2 = Lcg(0x2025 + rows as u64);
        for b in 0..(rows * nb) {
            let base = b * Q2_K_BLOCK_BYTES;
            for i in 0..16 {
                let sc = 1 + (r_q2.next_u32() % 7) as u8;
                let mn = 1 + (r_q2.next_u32() % 5) as u8;
                w_q2[base + i] = sc | (mn << 4);
            }
            for i in 16..80 {
                w_q2[base + i] = (r_q2.next_u32() & 0xFF) as u8;
            }
            let d = f32_to_f16(0.025 + 0.015 * ((r_q2.next_u32() & 7) as f32 / 7.0));
            let dmin = f32_to_f16(0.015 + 0.010 * ((r_q2.next_u32() & 7) as f32 / 7.0));
            w_q2[base + 80..base + 82].copy_from_slice(&d.to_le_bytes());
            w_q2[base + 82..base + 84].copy_from_slice(&dmin.to_le_bytes());
        }
        let mut y_ref_q2 = vec![0.0f32; rows];
        for r in 0..rows {
            let mut acc = 0.0f32;
            for b in 0..nb {
                let off = (r * nb + b) * Q2_K_BLOCK_BYTES;
                dequantize_q2_k_block(&w_q2[off..off + Q2_K_BLOCK_BYTES], &mut buf);
                for i in 0..QK_K {
                    acc += buf[i] * x[b * QK_K + i];
                }
            }
            y_ref_q2[r] = acc;
        }
        let mut y_got_q2 = vec![0.0f32; rows];
        matvec_expert_quant_dispatch(ExpertQuant::Q2K, &w_q2, rows, cols, &xq, &x, &mut y_got_q2);
        let err_q2 = max_err(&y_got_q2, &y_ref_q2);
        let cos_q2 = cosine_sim(&y_got_q2, &y_ref_q2);
        eprintln!("[quant_iq2] Q2_K   [512x2048] max_abs_err={err_q2:.6} cosine_sim={cos_q2:.7}");
        assert!(err_q2 < 2e-2 && cos_q2 > 0.999);
    }
}
