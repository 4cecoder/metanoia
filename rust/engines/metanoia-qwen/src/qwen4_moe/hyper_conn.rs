//! Fused 4-stream Hyper-Connections (`attn_hyper_connection`, `mlp_hyper_connection`) + RMSNorm.

#[derive(Debug, Clone)]
pub struct HyperConnectionWeights {
    pub num_streams: usize,
    pub hidden_size: usize,
    /// Dynamic stream-mix weights `[num_streams]`.
    pub alpha: Vec<f32>,
    /// Residual stream-to-stream mixing matrix `[num_streams * num_streams]`.
    pub beta: Vec<f32>,
    /// Output scatter weights `[num_streams]`.
    pub scatter: Vec<f32>,
    /// RMSNorm scale `[hidden_size]`.
    pub rms_weight: Vec<f32>,
    pub eps: f32,
}

#[derive(Debug, Clone)]
pub struct HyperStreamState {
    pub num_streams: usize,
    pub hidden_size: usize,
    /// Flat `[num_streams * hidden_size]` residual streams.
    pub streams: Vec<f32>,
}

impl HyperStreamState {
    pub fn from_embedding(embed: &[f32], num_streams: usize) -> Self {
        let mut streams = Vec::with_capacity(embed.len() * num_streams);
        for _ in 0..num_streams {
            streams.extend_from_slice(embed);
        }
        Self {
            num_streams,
            hidden_size: embed.len(),
            streams,
        }
    }

    /// Fused pre-sublayer stream mix + RMSNorm, writing normalized input to `norm_out`.
    ///
    /// In a single pass over `d in 0..hidden_size`:
    /// 1. Computes `h_in[d] = sum_s alpha[s] * streams[s, d]` and accumulates `sum_sq`.
    /// 2. Updates `streams[i, d] = sum_j beta[i, j] * streams[j, d]` in-place.
    /// 3. Applies `norm_out[d] = h_in[d] * inv_rms * rms_weight[d]`.
    pub fn fused_pre_mix_and_rmsnorm(
        &mut self,
        weights: &HyperConnectionWeights,
        norm_out: &mut [f32],
    ) {
        let s_count = self.num_streams;
        let hidden = self.hidden_size;
        if s_count == 0
            || hidden == 0
            || norm_out.len() < hidden
            || self.streams.len() < s_count * hidden
            || weights.alpha.len() < s_count
            || weights.beta.len() < s_count * s_count
            || weights.rms_weight.len() < hidden
        {
            return;
        }

        let mut sum_sq = 0.0f32;

        if s_count <= 8 {
            let mut old_vals = [0.0f32; 8];
            for (d, norm_slot) in norm_out.iter_mut().enumerate().take(hidden) {
                let mut h_val = 0.0f32;
                for s in 0..s_count {
                    let v = self.streams[s * hidden + d];
                    old_vals[s] = v;
                    h_val += weights.alpha[s] * v;
                }
                *norm_slot = h_val;
                sum_sq += h_val * h_val;

                for i in 0..s_count {
                    let beta_row = &weights.beta[i * s_count..(i + 1) * s_count];
                    let mut mixed = 0.0f32;
                    for j in 0..s_count {
                        mixed += beta_row[j] * old_vals[j];
                    }
                    self.streams[i * hidden + d] = mixed;
                }
            }
        } else {
            let mut old_vals = vec![0.0f32; s_count];
            for (d, norm_slot) in norm_out.iter_mut().enumerate().take(hidden) {
                let mut h_val = 0.0f32;
                for s in 0..s_count {
                    let v = self.streams[s * hidden + d];
                    old_vals[s] = v;
                    h_val += weights.alpha[s] * v;
                }
                *norm_slot = h_val;
                sum_sq += h_val * h_val;

                for i in 0..s_count {
                    let beta_row = &weights.beta[i * s_count..(i + 1) * s_count];
                    let mut mixed = 0.0f32;
                    for j in 0..s_count {
                        mixed += beta_row[j] * old_vals[j];
                    }
                    self.streams[i * hidden + d] = mixed;
                }
            }
        }

        let inv_rms = 1.0f32 / (sum_sq / (hidden as f32) + weights.eps).sqrt();
        for d in 0..hidden {
            norm_out[d] = norm_out[d] * inv_rms * weights.rms_weight[d];
        }
    }

    /// Post-sublayer scatter back into the multi-stream residual state.
    pub fn post_scatter(&mut self, weights: &HyperConnectionWeights, sublayer_out: &[f32]) {
        let s_count = self.num_streams.min(weights.scatter.len());
        let hidden = self.hidden_size.min(sublayer_out.len());
        if s_count == 0 || hidden == 0 || self.streams.len() < s_count * self.hidden_size {
            return;
        }

        for s in 0..s_count {
            let sc = weights.scatter[s];
            let dst = &mut self.streams[s * self.hidden_size..s * self.hidden_size + hidden];
            for d in 0..hidden {
                dst[d] += sc * sublayer_out[d];
            }
        }
    }

    /// Collapse streams into final hidden vector (mean across streams).
    pub fn collapse(&self, out: &mut [f32]) {
        let s_count = self.num_streams;
        let hidden = self.hidden_size.min(out.len());
        if s_count == 0 || hidden == 0 || self.streams.len() < s_count * self.hidden_size {
            return;
        }

        let inv_s = 1.0f32 / (s_count as f32);
        out[..hidden].fill(0.0);
        for s in 0..s_count {
            let src = &self.streams[s * self.hidden_size..s * self.hidden_size + hidden];
            for d in 0..hidden {
                out[d] += src[d] * inv_s;
            }
        }
    }
}
