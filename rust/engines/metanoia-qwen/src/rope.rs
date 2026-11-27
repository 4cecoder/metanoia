//! Multimodal rotary position embedding (M-RoPE) with interleaved sections.
//!
//! Index math follows qwentts.cpp `src/talker-weights.h` (sections `[t, h, w]`,
//! interleaved flag, freq base) and the half-split ("NEOX") pairing used by
//! `talker-forward.h`: element `i` is rotated with element `i + head_dim/2`.
//!
//! Each rotary pair `j` (0 <= j < head_dim/2) takes its angle from one of three
//! position axes. With `interleaved` the axis map is:
//! - axis 1 (height) when `j % 3 == 1 && j < 3 * section[1]`,
//! - axis 2 (width) when `j % 3 == 2 && j < 3 * section[2]`,
//! - axis 0 (temporal) otherwise.
//!
//! Arithmetic matches ggml-cpu `rope_cache_init` / `rotate_pairs` (f32 throughout):
//! `theta_scale = powf(freq_base, -2/n_dims)`, the angle of pair `j` is the
//! running product `theta_0 = pos`, `theta_{j+1} = theta_j * theta_scale`, and
//! `cos`/`sin` are the libm `cosf`/`sinf` of that angle. The TTS talker feeds the
//! same index on all three axes, so the result is plain 1D NEOX RoPE. The rotation is
//! contracted exactly as clang compiled the oracle (`fma(x0, cos, -(x1 * sin))`,
//! `fma(x0, sin, x1 * cos)`); the unfused form is 1 ulp off and breaks bit-exact parity.

use candle_core::{Device, Tensor};

use crate::{Error, Result};

/// One token's position: `[temporal, height, width]` indices.
pub type Position = [u32; 3];

#[derive(Debug, Clone)]
pub struct MRope {
    head_dim: usize,
    theta_scale: f32,
    section: [usize; 3],
    interleaved: bool,
}

/// ggml's running angle sequence for one position: `theta_j = start * scale^j`, built
/// by repeated multiplication in f32 exactly like `ggml_rope_cache_init`.
fn theta_chain(start: f32, scale: f32, n: usize) -> Vec<f32> {
    let mut theta = start;
    (0..n)
        .map(|_| {
            let out = theta;
            theta *= scale;
            out
        })
        .collect()
}

impl MRope {
    /// `section` sizes count rotary pairs (they sum to `head_dim / 2`). All-zero
    /// sections mean "no multimodal split": every pair uses axis 0.
    pub fn new(head_dim: usize, theta: f32, section: [u32; 3], interleaved: bool) -> Result<Self> {
        if head_dim == 0 || head_dim % 2 != 0 {
            return Err(Error::Config(format!(
                "rope head_dim {head_dim} must be even"
            )));
        }
        let half = head_dim / 2;
        let section = section.map(|s| s as usize);
        let total: usize = section.iter().sum();
        if total != 0 && total != half {
            return Err(Error::Config(format!(
                "mrope sections {section:?} sum to {total}, expected {half}"
            )));
        }
        Ok(Self {
            head_dim,
            theta_scale: theta.powf(-2.0f32 / head_dim as f32),
            section,
            interleaved,
        })
    }

    /// Position axis (0 = t, 1 = h, 2 = w) that supplies the angle for pair `j`.
    pub fn axis_for_freq(&self, j: usize) -> usize {
        if self.section.iter().sum::<usize>() == 0 {
            return 0;
        }
        if self.interleaved {
            if j % 3 == 1 && j < 3 * self.section[1] {
                1
            } else if j % 3 == 2 && j < 3 * self.section[2] {
                2
            } else {
                0
            }
        } else {
            let [s0, s1, _] = self.section;
            if j < s0 {
                0
            } else if j < s0 + s1 {
                1
            } else {
                2
            }
        }
    }

    /// Rotates `x` of shape `[T, heads, head_dim]`; `positions` has one entry per row `T`.
    pub fn apply(&self, x: &Tensor, positions: &[Position]) -> Result<Tensor> {
        let (t, heads, d) = x.dims3()?;
        if d != self.head_dim {
            return Err(Error::Config(format!(
                "rope input head_dim {d} != {}",
                self.head_dim
            )));
        }
        if t != positions.len() {
            return Err(Error::Config(format!(
                "rope got {} positions for {t} rows",
                positions.len()
            )));
        }
        let half = d / 2;
        let mut v = x.to_device(&Device::Cpu)?.flatten_all()?.to_vec1::<f32>()?;
        for (ti, pos) in positions.iter().enumerate() {
            let chains: Vec<Vec<f32>> = (0..3)
                .map(|a| theta_chain(pos[a] as f32, self.theta_scale, half))
                .collect();
            let (cos, sin): (Vec<f32>, Vec<f32>) = (0..half)
                .map(|j| {
                    let angle = chains[self.axis_for_freq(j)][j];
                    (angle.cos(), angle.sin())
                })
                .unzip();
            for h in 0..heads {
                let base = (ti * heads + h) * d;
                for j in 0..half {
                    let x0 = v[base + j];
                    let x1 = v[base + half + j];
                    // The oracle build contracts these like clang (`-ffp-contract=on`):
                    // the first product is fused, the second is rounded on its own.
                    v[base + j] = x0.mul_add(cos[j], -(x1 * sin[j]));
                    v[base + half + j] = x0.mul_add(sin[j], x1 * cos[j]);
                }
            }
        }
        Ok(Tensor::from_vec(v, (t, heads, d), x.device())?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn values(t: &Tensor) -> Vec<f32> {
        t.flatten_all().unwrap().to_vec1::<f32>().unwrap()
    }

    fn assert_close(got: &[f32], want: &[f32], tol: f32) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= tol, "got {got:?}, want {want:?}");
        }
    }

    #[test]
    fn axis_map_matches_interleaved_formula() {
        let r = MRope::new(128, 1e6, [24, 20, 20], true).unwrap();
        assert_eq!(r.axis_for_freq(0), 0);
        assert_eq!(r.axis_for_freq(1), 1);
        assert_eq!(r.axis_for_freq(2), 2);
        assert_eq!(r.axis_for_freq(3), 0);
        assert_eq!(r.axis_for_freq(59), 2); // 59 % 3 == 2 and 59 < 60
        assert_eq!(r.axis_for_freq(60), 0); // 60 % 3 == 0
        assert_eq!(r.axis_for_freq(61), 0); // 61 % 3 == 1 but 61 >= 60
        assert_eq!(r.axis_for_freq(62), 0); // 62 % 3 == 2 but 62 >= 60
        let counts = (0..64).fold([0usize; 3], |mut c, j| {
            c[r.axis_for_freq(j)] += 1;
            c
        });
        assert_eq!(counts, [24, 20, 20]);
    }

    #[test]
    fn theta_chain_is_running_product() {
        let c = theta_chain(3.0, 0.5, 4);
        assert_eq!(c, [3.0, 1.5, 0.75, 0.375]);
    }

    #[test]
    fn rejects_bad_sections_and_head_dim() {
        assert!(MRope::new(128, 1e6, [24, 20, 19], true).is_err());
        assert!(MRope::new(7, 1e6, [0, 0, 0], true).is_err());
    }

    #[test]
    fn interleaved_rope_matches_hand_computed_values() {
        // head_dim 4, theta 1e4: inv_freq = [1, 0.01]; sections [1, 1, 0] pick
        // pair 0 from t=2 and pair 1 from h=3 (w=5 is unused).
        // angles 2.0 and 0.03; x = [1, 2 | 3, 4] (x1 | x2).
        // out1 = x1*cos - x2*sin, out2 = x2*cos + x1*sin.
        let r = MRope::new(4, 1e4, [1, 1, 0], true).unwrap();
        let x = Tensor::from_vec(vec![1f32, 2.0, 3.0, 4.0], (1, 1, 4), &Device::Cpu).unwrap();
        let y = r.apply(&x, &[[2, 3, 5]]).unwrap();
        let want = [-3.144_039_1, 1.879_118_1, -0.339_143_1, 4.058_191_1];
        assert_close(&values(&y), &want, 1e-5);
    }

    #[test]
    fn three_section_case_matches_hand_computed_values() {
        // head_dim 6, sections [1, 1, 1]: pairs take t=3, h=5, w=7 respectively.
        let r = MRope::new(6, 1e4, [1, 1, 1], true).unwrap();
        let x = Tensor::from_vec(vec![1f32, 2., 3., 4., 5., 6.], (1, 1, 6), &Device::Cpu).unwrap();
        let y = r.apply(&x, &[[3, 5, 7]]).unwrap();
        let want = [
            -1.554_472_5,
            0.796_371_9,
            2.909_176,
            -3.818_85,
            5.325_954_5,
            6.044_559,
        ];
        assert_close(&values(&y), &want, 1e-5);
    }

    #[test]
    fn equal_axes_reduce_to_plain_neox_rope() {
        // Same index on all three axes (the TTS case) must equal 1D NEOX RoPE.
        let (d, theta) = (8usize, 1e6f32);
        let r = MRope::new(d, theta, [2, 1, 1], true).unwrap();
        let data: Vec<f32> = (0..2 * 2 * d).map(|i| (i as f32 * 0.37).sin()).collect();
        let x = Tensor::from_vec(data.clone(), (2, 2, d), &Device::Cpu).unwrap();
        let pos = [[9u32, 9, 9], [10, 10, 10]];
        let got = values(&r.apply(&x, &pos).unwrap());
        let half = d / 2;
        let mut want = data.clone();
        for t in 0..2 {
            for h in 0..2 {
                for i in 0..half {
                    let inv = theta.powf(-(2.0 * i as f32) / d as f32);
                    let angle = (9 + t) as f32 * inv;
                    let base = (t * 2 + h) * d;
                    let (a, b) = (data[base + i], data[base + i + half]);
                    want[base + i] = a * angle.cos() - b * angle.sin();
                    want[base + i + half] = b * angle.cos() + a * angle.sin();
                }
            }
        }
        assert_close(&got, &want, 1e-5);
    }

    #[test]
    fn rejects_mismatched_positions() {
        let r = MRope::new(4, 1e4, [1, 1, 0], true).unwrap();
        let x = Tensor::zeros((2, 1, 4), candle_core::DType::F32, &Device::Cpu).unwrap();
        assert!(r.apply(&x, &[[0, 0, 0]]).is_err());
    }
}
