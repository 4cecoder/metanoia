//! Philox4x32-10 counter-based PRNG: 1:1 port of qwentts.cpp `src/philox.h`.
//!
//! Matches the cuRAND / PyTorch CUDA `torch.rand` stream. The multinomial draw in
//! [`crate::sampling`] consumes one uniform per subsequence, so the key, counter
//! layout, round count and float conversion below are all bit-exact requirements.

/// Philox multipliers and key-schedule increments (same as cuRAND / Random123).
pub const PHILOX_M0: u32 = 0xD251_1F53;
pub const PHILOX_M1: u32 = 0xCD9E_8D57;
pub const PHILOX_W0: u32 = 0x9E37_79B9;
pub const PHILOX_W1: u32 = 0xBB67_AE85;

/// `1 / 2^32` as the C++ `CURAND_2POW32_INV` f32 constant.
pub const CURAND_2POW32_INV: f32 = 2.328_306_4e-10_f32;

/// Number of Philox rounds (`philox4x32_10`).
pub const PHILOX_ROUNDS: usize = 10;

/// Four 32-bit lanes of a Philox counter or output block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Philox4 {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub w: u32,
}

/// 32x32 -> 64 multiply, returned as `(hi, lo)`.
fn mulhilo32(a: u32, b: u32) -> (u32, u32) {
    let prod = u64::from(a) * u64::from(b);
    ((prod >> 32) as u32, prod as u32)
}

/// One Philox round (`philox_round` in philox.h).
pub fn philox_round(ctr: Philox4, k0: u32, k1: u32) -> Philox4 {
    let (hi0, lo0) = mulhilo32(PHILOX_M0, ctr.x);
    let (hi1, lo1) = mulhilo32(PHILOX_M1, ctr.z);
    Philox4 {
        x: hi1 ^ ctr.y ^ k0,
        y: lo1,
        z: hi0 ^ ctr.w ^ k1,
        w: lo0,
    }
}

/// Philox4x32-10 with the 64-bit key split into `seed_lo` (k0) and `seed_hi` (k1).
/// Keys advance by the Weyl constants after every round, with wrapping u32 adds.
pub fn philox4x32_10(ctr: Philox4, seed_lo: u32, seed_hi: u32) -> Philox4 {
    let mut k0 = seed_lo;
    let mut k1 = seed_hi;
    let mut c = ctr;
    for _ in 0..PHILOX_ROUNDS {
        c = philox_round(c, k0, k1);
        k0 = k0.wrapping_add(PHILOX_W0);
        k1 = k1.wrapping_add(PHILOX_W1);
    }
    c
}

/// Uniform `[0, 1)` draw for one subsequence: `(x + 0.5) * 2^-32` in f32.
///
/// Counter layout is `(ctr_lo, 0, subseq_lo, subseq_hi)`, key is the seed split
/// into low and high 32-bit halves. Arithmetic is f32 to match the C++ `float`.
pub fn uniform_at(seed: i64, subseq: i64, ctr_lo: u32) -> f32 {
    let slo = seed as u32;
    let shi = ((seed as u64) >> 32) as u32;
    let s = subseq as u64;
    let ctr = Philox4 {
        x: ctr_lo,
        y: 0,
        z: s as u32,
        w: (s >> 32) as u32,
    };
    let r = philox4x32_10(ctr, slo, shi);
    (r.x as f32 + 0.5_f32) * CURAND_2POW32_INV
}

/// Fills `out[k]` with the uniform for subsequence `subseq_start + k` (C++
/// `philox_uniform_fill`). The subsequence index wraps like the C++ int64 add.
pub fn uniform_fill(seed: i64, subseq_start: i64, ctr_lo: u32, out: &mut [f32]) {
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = uniform_at(seed, subseq_start.wrapping_add(k as i64), ctr_lo);
    }
}

/// Returns the four raw output words of one Philox block (for golden checks).
pub fn block(seed: i64, subseq: i64, ctr_lo: u32) -> Philox4 {
    let slo = seed as u32;
    let shi = ((seed as u64) >> 32) as u32;
    let s = subseq as u64;
    philox4x32_10(
        Philox4 {
            x: ctr_lo,
            y: 0,
            z: s as u32,
            w: (s >> 32) as u32,
        },
        slo,
        shi,
    )
}
