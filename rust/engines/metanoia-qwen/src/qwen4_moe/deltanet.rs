//! Gated DeltaNet recurrent linear attention (30 of 40 layers in Qwen4-35B-A3B).

#[derive(Debug, Clone)]
pub struct DeltaNetLayerWeights {
    pub hidden_size: usize,
    pub num_key_heads: usize,
    pub num_value_heads: usize,
    pub key_head_dim: usize,
    pub value_head_dim: usize,
    pub conv_kernel_dim: usize,
    pub w_q: Vec<f32>,
    pub w_k: Vec<f32>,
    pub w_v: Vec<f32>,
    pub w_gate: Vec<f32>,
    pub w_beta: Vec<f32>,
    pub w_decay: Vec<f32>,
    pub conv_weight: Vec<f32>,
    pub norm_weight: Vec<f32>,
    pub w_o: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct DeltaNetState {
    pub num_value_heads: usize,
    pub key_head_dim: usize,
    pub value_head_dim: usize,
    pub conv_kernel_dim: usize,
    pub conv_buf: Vec<f32>,
    pub conv_pos: usize,
    /// Recurrent state matrix `S` (`[num_value_heads * key_head_dim * value_head_dim]`).
    pub s_matrix: Vec<f32>,
}

#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0f32 + (-x).exp())
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0f32 / (1.0f32 + (-x).exp())
}

#[inline]
fn matvec_f32(w: &[f32], rows: usize, cols: usize, x: &[f32], out: &mut [f32]) {
    for (r, out_val) in out.iter_mut().enumerate().take(rows) {
        let row = &w[r * cols..(r + 1) * cols];
        let mut acc = 0.0f32;
        for c in 0..cols {
            acc += row[c] * x[c];
        }
        *out_val = acc;
    }
}

impl DeltaNetState {
    pub fn new(
        num_key_heads: usize,
        num_value_heads: usize,
        key_head_dim: usize,
        value_head_dim: usize,
        conv_kernel_dim: usize,
    ) -> Self {
        let conv_channels = num_key_heads * key_head_dim * 2 + num_value_heads * value_head_dim;
        Self {
            num_value_heads,
            key_head_dim,
            value_head_dim,
            conv_kernel_dim,
            conv_buf: vec![0.0; conv_channels * conv_kernel_dim],
            conv_pos: 0,
            s_matrix: vec![0.0; num_value_heads * key_head_dim * value_head_dim],
        }
    }

    pub fn reset(&mut self) {
        self.conv_buf.fill(0.0);
        self.conv_pos = 0;
        self.s_matrix.fill(0.0);
    }

    pub fn step(&mut self, weights: &DeltaNetLayerWeights, x_norm: &[f32], out: &mut [f32]) {
        let hidden = weights.hidden_size;
        let q_dim = weights.num_key_heads * weights.key_head_dim;
        let k_dim = weights.num_key_heads * weights.key_head_dim;
        let v_dim = weights.num_value_heads * weights.value_head_dim;
        let conv_ch = q_dim + k_dim + v_dim;
        let klen = weights.conv_kernel_dim;

        if hidden == 0
            || weights.num_key_heads == 0
            || weights.num_value_heads == 0
            || klen == 0
            || x_norm.len() < hidden
            || out.len() < hidden
            || self.conv_buf.len() < conv_ch * klen
            || self.s_matrix.len()
                < weights.num_value_heads * weights.key_head_dim * weights.value_head_dim
        {
            return;
        }

        // 1. Project q, k, v, gate, beta, decay
        let mut qkv = vec![0.0f32; conv_ch];
        matvec_f32(&weights.w_q, q_dim, hidden, x_norm, &mut qkv[..q_dim]);
        matvec_f32(
            &weights.w_k,
            k_dim,
            hidden,
            x_norm,
            &mut qkv[q_dim..q_dim + k_dim],
        );
        matvec_f32(
            &weights.w_v,
            v_dim,
            hidden,
            x_norm,
            &mut qkv[q_dim + k_dim..conv_ch],
        );

        let mut z = vec![0.0f32; v_dim];
        matvec_f32(&weights.w_gate, v_dim, hidden, x_norm, &mut z);

        let mut beta = vec![0.0f32; weights.num_value_heads];
        matvec_f32(
            &weights.w_beta,
            weights.num_value_heads,
            hidden,
            x_norm,
            &mut beta,
        );
        for b in &mut beta {
            *b = sigmoid(*b);
        }

        let mut decay = vec![0.0f32; weights.num_value_heads];
        matvec_f32(
            &weights.w_decay,
            weights.num_value_heads,
            hidden,
            x_norm,
            &mut decay,
        );
        for d in &mut decay {
            *d = sigmoid(*d);
        }

        // 2. Causal depthwise conv1d over ring buffer + SiLU
        let write_slot = self.conv_pos % klen;
        let mut conv_out = vec![0.0f32; conv_ch];
        for c in 0..conv_ch {
            let buf_base = c * klen;
            self.conv_buf[buf_base + write_slot] = qkv[c];

            let w_base = c * klen;
            let mut acc = 0.0f32;
            for tap in 0..klen {
                let slot = (write_slot + 1 + tap) % klen;
                acc += weights.conv_weight[w_base + tap] * self.conv_buf[buf_base + slot];
            }
            conv_out[c] = silu(acc);
        }
        self.conv_pos = (write_slot + 1) % klen;

        // 3. Per-head L2-normalize q & k (eps = 1e-6)
        let kd = weights.key_head_dim;
        let vd = weights.value_head_dim;
        let (q_slice, kv_rest) = conv_out.split_at_mut(q_dim);
        let (k_slice, v_slice) = kv_rest.split_at_mut(k_dim);

        for kh in 0..weights.num_key_heads {
            let qh = &mut q_slice[kh * kd..(kh + 1) * kd];
            let qn = (qh.iter().map(|&u| u * u).sum::<f32>() + 1e-6).sqrt();
            let inv_qn = 1.0f32 / qn;
            for u in qh.iter_mut() {
                *u *= inv_qn;
            }

            let kh_vec = &mut k_slice[kh * kd..(kh + 1) * kd];
            let kn = (kh_vec.iter().map(|&u| u * u).sum::<f32>() + 1e-6).sqrt();
            let inv_kn = 1.0f32 / kn;
            for u in kh_vec.iter_mut() {
                *u *= inv_kn;
            }
        }

        // 4. Recurrent DeltaNet state update per value head (broadcasting key -> value heads)
        let group = (weights.num_value_heads / weights.num_key_heads).max(1);
        let mut o_all = vec![0.0f32; v_dim];
        let mut v_pred = vec![0.0f32; vd];
        let mut oh = vec![0.0f32; vd];
        let nw_len = weights.norm_weight.len();

        for vh in 0..weights.num_value_heads {
            let kh = (vh / group).min(weights.num_key_heads - 1);
            let qh = &q_slice[kh * kd..(kh + 1) * kd];
            let kh_vec = &k_slice[kh * kd..(kh + 1) * kd];
            let vh_vec = &v_slice[vh * vd..(vh + 1) * vd];
            let zh = &z[vh * vd..(vh + 1) * vd];
            let s_head = &mut self.s_matrix[vh * kd * vd..(vh + 1) * kd * vd];

            let d_h = decay[vh];
            for val in s_head.iter_mut() {
                *val *= d_h;
            }

            // v_pred = S_h^T @ k_h
            v_pred.fill(0.0);
            for i in 0..kd {
                let ki = kh_vec[i];
                let s_row = &s_head[i * vd..(i + 1) * vd];
                for j in 0..vd {
                    v_pred[j] += s_row[j] * ki;
                }
            }

            // S_h += beta_h * k_h @ (v_h - v_pred)^T
            let b_h = beta[vh];
            for i in 0..kd {
                let bki = b_h * kh_vec[i];
                let s_row = &mut s_head[i * vd..(i + 1) * vd];
                for j in 0..vd {
                    s_row[j] += bki * (vh_vec[j] - v_pred[j]);
                }
            }

            // o_h = S_h^T @ q_h
            oh.fill(0.0);
            for i in 0..kd {
                let qi = qh[i];
                let s_row = &s_head[i * vd..(i + 1) * vd];
                for j in 0..vd {
                    oh[j] += s_row[j] * qi;
                }
            }

            // 5. Per-head RMSNorm(o_h, eps=1e-6) * SiLU(z_h)
            let ms = oh.iter().map(|&u| u * u).sum::<f32>() / (vd as f32);
            let inv_rms = 1.0f32 / (ms + 1e-6).sqrt();
            let o_dst = &mut o_all[vh * vd..(vh + 1) * vd];
            for j in 0..vd {
                let nw = if nw_len > 0 {
                    weights.norm_weight[(vh * vd + j) % nw_len]
                } else {
                    1.0f32
                };
                o_dst[j] = (oh[j] * inv_rms * nw) * silu(zh[j]);
            }
        }

        // 6. Output projection
        matvec_f32(&weights.w_o, hidden, v_dim, &o_all, &mut out[..hidden]);
    }
}
