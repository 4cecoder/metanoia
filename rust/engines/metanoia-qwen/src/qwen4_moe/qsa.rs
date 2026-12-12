//! Qwen Sparse Attention (QSA): 8:1 GQA + 0.25 partial RoPE + 4-token compressed block indexer.

#[derive(Debug, Clone)]
pub struct QsaIndexerWeights {
    pub n_heads: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    pub budget: usize,
    pub compress_ratio: usize,
    pub w_q: Vec<f32>,
    pub w_k: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct QsaLayerWeights {
    pub hidden_size: usize,
    pub num_heads: usize,
    pub num_kv_heads: usize,
    pub head_dim: usize,
    pub partial_rotary_factor: f32,
    pub rope_theta: f32,
    pub w_q: Vec<f32>,
    pub w_k: Vec<f32>,
    pub w_v: Vec<f32>,
    pub w_o: Vec<f32>,
    pub indexer: QsaIndexerWeights,
}

#[derive(Debug, Clone)]
pub struct QsaKvCache {
    pub num_kv_heads: usize,
    pub head_dim: usize,
    pub max_len: usize,
    pub len: usize,
    pub k_cache: Vec<f32>,
    pub v_cache: Vec<f32>,
    idx_kv_dim: usize,
    idx_k_cache: Vec<f32>,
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

#[inline]
fn apply_partial_rope_inplace(vec: &mut [f32], rotary_dim: usize, pos: usize, theta: f32) {
    let half = rotary_dim / 2;
    if half == 0 {
        return;
    }
    let inv_rot = 1.0f32 / (rotary_dim as f32);
    for i in 0..half {
        let freq = 1.0f32 / theta.powf(((2 * i) as f32) * inv_rot);
        let angle = (pos as f32) * freq;
        let (sin, cos) = angle.sin_cos();
        let x0 = vec[i];
        let x1 = vec[i + half];
        vec[i] = x0 * cos - x1 * sin;
        vec[i + half] = x0 * sin + x1 * cos;
    }
}

impl QsaKvCache {
    pub fn new(num_kv_heads: usize, head_dim: usize, max_len: usize) -> Self {
        let cap = max_len * num_kv_heads * head_dim;
        Self {
            num_kv_heads,
            head_dim,
            max_len,
            len: 0,
            k_cache: vec![0.0; cap],
            v_cache: vec![0.0; cap],
            idx_kv_dim: 0,
            idx_k_cache: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.len = 0;
        self.idx_k_cache.fill(0.0);
    }

    pub fn step(&mut self, weights: &QsaLayerWeights, x_norm: &[f32], pos: usize, out: &mut [f32]) {
        let hidden = weights.hidden_size;
        let num_heads = weights.num_heads;
        let num_kv_heads = weights.num_kv_heads;
        let hd = weights.head_dim;

        if hidden == 0
            || num_heads == 0
            || num_kv_heads == 0
            || hd == 0
            || self.max_len == 0
            || x_norm.len() < hidden
            || out.len() < hidden
        {
            return;
        }

        let q_dim = num_heads * hd;
        let kv_dim = num_kv_heads * hd;

        // 1. Project q, k, v
        let mut q = vec![0.0f32; q_dim];
        let mut k = vec![0.0f32; kv_dim];
        let mut v = vec![0.0f32; kv_dim];
        matvec_f32(&weights.w_q, q_dim, hidden, x_norm, &mut q);
        matvec_f32(&weights.w_k, kv_dim, hidden, x_norm, &mut k);
        matvec_f32(&weights.w_v, kv_dim, hidden, x_norm, &mut v);

        // 2. Partial RoPE on dims 0..rotary_dim, leaving rotary_dim..head_dim untouched
        let rotary_dim = (((hd as f32) * weights.partial_rotary_factor) as usize).min(hd) & !1;
        for h in 0..num_heads {
            apply_partial_rope_inplace(
                &mut q[h * hd..(h + 1) * hd],
                rotary_dim,
                pos,
                weights.rope_theta,
            );
        }
        for kvh in 0..num_kv_heads {
            apply_partial_rope_inplace(
                &mut k[kvh * hd..(kvh + 1) * hd],
                rotary_dim,
                pos,
                weights.rope_theta,
            );
        }

        // 3. Append (k, v) to cache at pos
        let slot = pos.min(self.max_len - 1);
        let cache_off = slot * kv_dim;
        if cache_off + kv_dim <= self.k_cache.len() && cache_off + kv_dim <= self.v_cache.len() {
            self.k_cache[cache_off..cache_off + kv_dim].copy_from_slice(&k);
            self.v_cache[cache_off..cache_off + kv_dim].copy_from_slice(&v);
        }
        self.len = (pos + 1).min(self.max_len);

        // Maintain compressed indexer key cache for sparse regime
        let idx = &weights.indexer;
        let idx_kv_dim = idx.kv_heads * idx.head_dim;
        if idx_kv_dim > 0 && idx.w_k.len() >= idx_kv_dim * hidden {
            if self.idx_kv_dim != idx_kv_dim || self.idx_k_cache.len() < self.max_len * idx_kv_dim {
                self.idx_kv_dim = idx_kv_dim;
                self.idx_k_cache = vec![0.0f32; self.max_len * idx_kv_dim];
            }
            let idx_off = slot * idx_kv_dim;
            matvec_f32(
                &idx.w_k,
                idx_kv_dim,
                hidden,
                x_norm,
                &mut self.idx_k_cache[idx_off..idx_off + idx_kv_dim],
            );
        }

        // 4. Adaptive sparse position selection
        let seq_len = self.len;
        let selected_positions: Vec<usize> =
            if seq_len <= idx.budget || idx.compress_ratio == 0 || idx.budget == 0 {
                (0..seq_len).collect()
            } else {
                self.select_sparse_positions(weights, x_norm, seq_len)
            };

        // 5. GQA softmax attention over selected positions
        let group = (num_heads / num_kv_heads).max(1);
        let scale = 1.0f32 / (hd as f32).sqrt();
        let mut attn_out = vec![0.0f32; q_dim];
        let mut scores = Vec::with_capacity(selected_positions.len());

        for h in 0..num_heads {
            let kvh = (h / group).min(num_kv_heads - 1);
            let qh = &q[h * hd..(h + 1) * hd];

            scores.clear();
            let mut max_s = f32::NEG_INFINITY;
            for &t in &selected_positions {
                let kt_base = t * kv_dim + kvh * hd;
                let kt = &self.k_cache[kt_base..kt_base + hd];
                let mut dot = 0.0f32;
                for d in 0..hd {
                    dot += qh[d] * kt[d];
                }
                let s = dot * scale;
                if s > max_s {
                    max_s = s;
                }
                scores.push(s);
            }

            let mut sum_exp = 0.0f32;
            for s in &mut scores {
                *s = (*s - max_s).exp();
                sum_exp += *s;
            }
            let inv_sum = if sum_exp > 0.0 {
                1.0f32 / sum_exp
            } else {
                0.0f32
            };

            let oh = &mut attn_out[h * hd..(h + 1) * hd];
            for (i, &t) in selected_positions.iter().enumerate() {
                let prob = scores[i] * inv_sum;
                let vt_base = t * kv_dim + kvh * hd;
                let vt = &self.v_cache[vt_base..vt_base + hd];
                for d in 0..hd {
                    oh[d] += prob * vt[d];
                }
            }
        }

        // 6. Output projection
        matvec_f32(&weights.w_o, hidden, q_dim, &attn_out, &mut out[..hidden]);
    }

    fn select_sparse_positions(
        &self,
        weights: &QsaLayerWeights,
        x_norm: &[f32],
        seq_len: usize,
    ) -> Vec<usize> {
        let idx = &weights.indexer;
        let compress = idx.compress_ratio.max(1);
        let num_full_blocks = seq_len / compress;
        let trailing_start = num_full_blocks * compress;
        let trailing_len = seq_len - trailing_start;
        let max_full_blocks = idx.budget.saturating_sub(trailing_len) / compress;

        if num_full_blocks <= max_full_blocks {
            return (0..seq_len).collect();
        }

        let idx_q_dim = idx.n_heads * idx.head_dim;
        let idx_kv_dim = idx.kv_heads * idx.head_dim;
        let mut block_scores: Vec<(f32, usize)> = Vec::with_capacity(num_full_blocks);

        if idx_q_dim > 0
            && idx_kv_dim > 0
            && idx.w_q.len() >= idx_q_dim * weights.hidden_size
            && self.idx_k_cache.len() >= seq_len * idx_kv_dim
        {
            let mut idx_q = vec![0.0f32; idx_q_dim];
            matvec_f32(&idx.w_q, idx_q_dim, weights.hidden_size, x_norm, &mut idx_q);

            let inv_c = 1.0f32 / (compress as f32);
            let idx_group = (idx.n_heads / idx.kv_heads).max(1);
            let ihd = idx.head_dim;
            let mut k_comp = vec![0.0f32; idx_kv_dim];

            for b in 0..num_full_blocks {
                k_comp.fill(0.0);
                let t_start = b * compress;
                for t in t_start..t_start + compress {
                    let src = &self.idx_k_cache[t * idx_kv_dim..(t + 1) * idx_kv_dim];
                    for d in 0..idx_kv_dim {
                        k_comp[d] += src[d] * inv_c;
                    }
                }

                let mut score = 0.0f32;
                for h in 0..idx.n_heads {
                    let kvh = (h / idx_group).min(idx.kv_heads - 1);
                    let qh = &idx_q[h * ihd..(h + 1) * ihd];
                    let kh = &k_comp[kvh * ihd..(kvh + 1) * ihd];
                    let mut dot = 0.0f32;
                    for d in 0..ihd {
                        dot += qh[d] * kh[d];
                    }
                    score += dot.abs();
                }
                block_scores.push((score, b));
            }
        } else {
            // Fallback: keep most recent blocks
            for b in 0..num_full_blocks {
                block_scores.push((b as f32, b));
            }
        }

        // Pick top `max_full_blocks` blocks by descending score (tie-break by recency)
        block_scores.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let mut chosen_blocks: Vec<usize> = block_scores
            .into_iter()
            .take(max_full_blocks)
            .map(|(_, b)| b)
            .collect();
        chosen_blocks.sort_unstable();

        let mut positions = Vec::with_capacity(chosen_blocks.len() * compress + trailing_len);
        for b in chosen_blocks {
            let start = b * compress;
            positions.extend(start..start + compress);
        }
        positions.extend(trailing_start..seq_len);
        positions
    }
}
