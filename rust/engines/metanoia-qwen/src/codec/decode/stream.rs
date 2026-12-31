//! Stateful streaming decode: every layer keeps the left context a new frame needs (conv
//! history, transformer keys/values, transposed-conv overlap), so frames decode as they
//! arrive without re-running any past frame.
//!
//! The arithmetic matches the offline decoder layer by layer; the only difference is the
//! lane alignment of the f32 value-sum inside attention (relative to the window start rather
//! than to the chunk start), which moves results by a few ulps.

use rayon::prelude::*;

use super::{
    add_bias, add_bias_par, gelu, layer_norm_rows, linear, matmul_nt, matmul_nt_slice,
    rms_norm_rows, round_f16, silu, snake_inplace, CodecDecoder, ConvF16, ConvNext, Frames, TConv,
    Transformer, CONVNEXT_EPS, CONVNEXT_KERNEL, HOP_LENGTH, NUM_CODEBOOKS, UPSAMPLE_RATIO,
};
use crate::codec::exact::{dot_generic_f32, matmul_f16_nt, matmul_f32_nt};
use crate::nn::{ggml_expf, quantize_rows_q8_0};
use crate::{Error, Result};

/// Left-context state of the whole decoder. Cloneable, so a primed state can be cached.
#[derive(Debug, Clone)]
pub struct DecoderStream {
    /// Frames consumed so far (RoPE position of the next frame).
    pos: usize,
    pre: Vec<f32>,
    /// Per transformer layer: kept keys and values, `[rows, hidden]`.
    kv: Vec<(Vec<f32>, Vec<f32>)>,
    up_dw: Vec<Vec<f32>>,
    dac_pre: Vec<f32>,
    blocks: Vec<BlockState>,
    post: Vec<f32>,
}

#[derive(Debug, Clone)]
struct BlockState {
    carry: Vec<f32>,
    conv1: Vec<Vec<f32>>,
}

impl DecoderStream {
    /// Frames fed so far.
    pub fn frames(&self) -> usize {
        self.pos
    }
}

impl ConvF16 {
    /// Stride-1 causal conv over `state ++ x` (`state` holds `(k-1)*d` already F16-rounded
    /// rows, zeros at stream start). Returns the `t` new output rows; refreshes `state`.
    fn forward_stream(&self, x: &[f32], t: usize, state: &mut Vec<f32>) -> Result<Frames> {
        let (ic, k, d) = (self.ic, self.k, self.dilation);
        let pad = (k - 1) * d;
        if state.len() != pad * ic {
            *state = vec![0.0; pad * ic];
        }
        let mut ext = Vec::with_capacity((pad + t) * ic);
        ext.extend_from_slice(state);
        ext.extend(x.iter().map(|&v| round_f16(v)));
        state.clear();
        state.extend_from_slice(&ext[t * ic..]);
        let exact = self.w_flat.is_some();
        let chunk = if exact { t.max(1) } else { 4096 };
        let mut out = Vec::with_capacity(t * self.oc);
        for n0 in (0..t).step_by(chunk) {
            let n1 = (n0 + chunk).min(t);
            let rows = n1 - n0;
            let mut y = if k == 1 && !exact {
                matmul_nt_slice(&ext[n0 * ic..n1 * ic], rows, ic, &self.w)?
            } else {
                let mut col = vec![0f32; rows * k * ic];
                if k == 1 {
                    col.copy_from_slice(&ext[n0 * ic..n1 * ic]);
                } else {
                    col.par_chunks_mut(k * ic).enumerate().for_each(|(r, row)| {
                        let n = n0 + r;
                        for j in 0..k {
                            let s = n + j * d;
                            if exact {
                                for i in 0..ic {
                                    row[i * k + j] = ext[s * ic + i];
                                }
                            } else {
                                row[j * ic..(j + 1) * ic]
                                    .copy_from_slice(&ext[s * ic..(s + 1) * ic]);
                            }
                        }
                    });
                }
                match &self.w_flat {
                    Some(wf) => matmul_f16_nt(&col, rows, k * ic, wf, self.oc),
                    None => matmul_nt(col, rows, k * ic, &self.w)?,
                }
            };
            add_bias_par(&mut y, self.oc, &self.bias);
            out.extend_from_slice(&y);
        }
        Ok(out)
    }
}

impl TConv {
    /// Causal transposed conv with the overlap tail carried between calls: emits `t * stride`
    /// rows; `carry` holds the `k - stride` trailing rows (bias free) of the previous call.
    fn forward_stream(&self, x: &[f32], t: usize, carry: &mut Vec<f32>) -> Result<Frames> {
        let (ic, oc, k, stride) = (self.ic, self.oc, self.k, self.stride);
        let tail = k - stride;
        let raw_rows = (t - 1) * stride + k;
        let emit = t * stride;
        let col = match &self.w_flat {
            Some(wf) => matmul_f32_nt(x, t, ic, wf, k * oc),
            None => matmul_nt_slice(x, t, ic, &self.w)?,
        };
        let mut raw = vec![0f32; raw_rows * oc];
        if carry.len() == tail * oc {
            raw[..tail * oc].copy_from_slice(carry);
        }
        raw.par_chunks_mut(oc).enumerate().for_each(|(r, row)| {
            let nmax = (r / stride).min(t - 1);
            let nmin = if r >= k { (r - k) / stride + 1 } else { 0 };
            for n in nmin..=nmax {
                let j = r - n * stride;
                let base = n * k * oc + j * oc;
                for (dv, s) in row.iter_mut().zip(&col[base..base + oc]) {
                    *dv += s;
                }
            }
        });
        carry.clear();
        carry.extend_from_slice(&raw[emit * oc..]);
        raw.truncate(emit * oc);
        add_bias_par(&mut raw, oc, &self.bias);
        Ok(raw)
    }
}

impl ConvNext {
    fn forward_stream(
        &self,
        x: &[f32],
        t: usize,
        c: usize,
        state: &mut Vec<f32>,
    ) -> Result<Frames> {
        let pad = CONVNEXT_KERNEL - 1;
        if state.len() != pad * c {
            *state = vec![0.0; pad * c];
        }
        let mut ext = Vec::with_capacity((pad + t) * c);
        ext.extend_from_slice(state);
        ext.extend(x.iter().map(|&v| round_f16(v)));
        state.clear();
        state.extend_from_slice(&ext[t * c..]);
        let mut y = vec![0f32; t * c];
        y.par_chunks_mut(c).enumerate().for_each(|(n, row)| {
            for (ch, yv) in row.iter_mut().enumerate() {
                let w = &self.dw_w[ch * CONVNEXT_KERNEL..(ch + 1) * CONVNEXT_KERNEL];
                let mut acc = 0f64;
                for (j, wj) in w.iter().enumerate() {
                    acc += f64::from(wj * ext[(n + j) * c + ch]);
                }
                *yv = acc as f32 + self.dw_b[ch];
            }
        });
        let y = layer_norm_rows(&y, c, &self.norm_w, &self.norm_b, CONVNEXT_EPS);
        let mut y = linear(&self.pw1, &y, t)?;
        add_bias(&mut y, self.pw1_b.len(), &self.pw1_b);
        for v in y.iter_mut() {
            *v = gelu(*v);
        }
        let mut y = linear(&self.pw2, &y, t)?;
        add_bias(&mut y, c, &self.pw2_b);
        for row in y.chunks_exact_mut(c) {
            for (v, g) in row.iter_mut().zip(&self.gamma) {
                *v *= g;
            }
        }
        for (v, r) in y.iter_mut().zip(x) {
            *v += r;
        }
        Ok(y)
    }
}

/// NEOX RoPE with an absolute position offset (`rope_neox` for chunks that start mid-stream).
fn rope_at(x: &mut [f32], t: usize, pos0: usize, heads: usize, head_dim: usize, theta: f32) {
    let half = head_dim / 2;
    let d = heads * head_dim;
    let theta_scale = theta.powf(-2.0 / head_dim as f32);
    for n in 0..t {
        let mut ang = (pos0 + n) as f32;
        let cs: Vec<(f32, f32)> = (0..half)
            .map(|_| {
                let (s, c) = (ang.sin(), ang.cos());
                ang *= theta_scale;
                (c, s)
            })
            .collect();
        for h in 0..heads {
            let base = n * d + h * head_dim;
            for (i, (c, s)) in cs.iter().enumerate() {
                let x0 = x[base + i];
                let x1 = x[base + i + half];
                x[base + i] = x0.mul_add(*c, -(x1 * s));
                x[base + i + half] = x0.mul_add(*s, x1 * c);
            }
        }
    }
}

/// Windowed causal attention for `t` new queries over `nk` keys, the first `nh` of which are
/// history. Same softmax and dot order as [`super::attention`].
#[allow(clippy::too_many_arguments)]
fn attention_stream(
    q: &[f32],
    k: &[f32],
    v: &[f32],
    t: usize,
    nh: usize,
    heads: usize,
    head_dim: usize,
    window: usize,
) -> Frames {
    let d = heads * head_dim;
    let scale = 1.0 / (head_dim as f32).sqrt();
    let mut out = vec![0f32; t * d];
    out.par_chunks_mut(d).enumerate().for_each(|(i, orow)| {
        let tq = nh + i;
        let lo = (tq + 1).saturating_sub(window);
        let n = tq + 1 - lo;
        let mut p = vec![0f32; n];
        let mut vcol = vec![0f32; n];
        for h in 0..heads {
            let qrow = &q[i * d + h * head_dim..i * d + (h + 1) * head_dim];
            for (pi, tk) in (lo..=tq).enumerate() {
                let krow = &k[tk * d + h * head_dim..tk * d + (h + 1) * head_dim];
                p[pi] = dot_generic_f32(qrow, krow) * scale;
            }
            let max = p.iter().fold(f32::NEG_INFINITY, |m, s| m.max(*s));
            for s in p.iter_mut() {
                *s = ggml_expf(*s - max);
            }
            let mut sum = 0f64;
            for c in (0..n).step_by(4) {
                let at = |j: usize| if j < n { p[j] } else { 0.0 };
                sum += f64::from((at(c) + at(c + 1)) + (at(c + 2) + at(c + 3)));
            }
            let inv = (1.0f64 / sum) as f32;
            for s in p.iter_mut() {
                *s *= inv;
            }
            for (dd, o) in orow[h * head_dim..(h + 1) * head_dim]
                .iter_mut()
                .enumerate()
            {
                for (pi, tk) in (lo..=tq).enumerate() {
                    vcol[pi] = v[tk * d + h * head_dim + dd];
                }
                *o = dot_generic_f32(&vcol, &p);
            }
        }
    });
    out
}

impl Transformer {
    fn forward_stream(
        &self,
        x: &[f32],
        t: usize,
        pos0: usize,
        kv: &mut [(Vec<f32>, Vec<f32>)],
    ) -> Result<Frames> {
        let hid = self.hidden;
        let mut h = linear(&self.input_proj, x, t)?;
        add_bias(&mut h, hid, &self.input_bias);
        for (layer, (kh, vh)) in self.layers.iter().zip(kv.iter_mut()) {
            let ln1 = rms_norm_rows(&h, hid, &layer.input_norm, self.eps);
            let (mut q, mut k, v) =
                if layer.q.is_cpu_q8() && layer.k.is_cpu_q8() && layer.v.is_cpu_q8() {
                    let xq = quantize_rows_q8_0(&ln1, hid)?;
                    (
                        layer.q.forward_q8_slice(&xq, &ln1, t)?,
                        layer.k.forward_q8_slice(&xq, &ln1, t)?,
                        layer.v.forward_q8_slice(&xq, &ln1, t)?,
                    )
                } else {
                    (
                        linear(&layer.q, &ln1, t)?,
                        linear(&layer.k, &ln1, t)?,
                        linear(&layer.v, &ln1, t)?,
                    )
                };
            rope_at(&mut q, t, pos0, self.heads, self.head_dim, self.theta);
            rope_at(&mut k, t, pos0, self.heads, self.head_dim, self.theta);
            let kd = self.heads * self.head_dim;
            let nh = kh.len() / kd;
            kh.extend_from_slice(&k);
            vh.extend_from_slice(&v);
            let attn = attention_stream(&q, kh, vh, t, nh, self.heads, self.head_dim, self.window);
            // Keep only what the next frame can see.
            let total = kh.len() / kd;
            if total > self.window {
                let drop = (total - self.window) * kd;
                kh.drain(..drop);
                vh.drain(..drop);
            }
            let mut o = linear(&layer.o, &attn, t)?;
            for row in o.chunks_exact_mut(hid) {
                for (v, s) in row.iter_mut().zip(&layer.attn_scale) {
                    *v *= s;
                }
            }
            for (hv, ov) in h.iter_mut().zip(&o) {
                *hv += ov;
            }
            let ln2 = rms_norm_rows(&h, hid, &layer.post_norm, self.eps);
            let (g, u) = if layer.gate.is_cpu_q8() && layer.up.is_cpu_q8() {
                let xq = quantize_rows_q8_0(&ln2, hid)?;
                (
                    layer.gate.forward_q8_slice(&xq, &ln2, t)?,
                    layer.up.forward_q8_slice(&xq, &ln2, t)?,
                )
            } else {
                (linear(&layer.gate, &ln2, t)?, linear(&layer.up, &ln2, t)?)
            };
            let act: Frames = g.iter().zip(&u).map(|(a, b)| silu(*a) * b).collect();
            let mut m = linear(&layer.down, &act, t)?;
            for row in m.chunks_exact_mut(hid) {
                for (v, s) in row.iter_mut().zip(&layer.mlp_scale) {
                    *v *= s;
                }
            }
            for (hv, mv) in h.iter_mut().zip(&m) {
                *hv += mv;
            }
        }
        let h = rms_norm_rows(&h, hid, &self.norm, self.eps);
        let mut y = linear(&self.output_proj, &h, t)?;
        add_bias(&mut y, self.latent, &self.output_bias);
        Ok(y)
    }
}

impl CodecDecoder {
    /// Fresh stream state (zero left context, as the offline decoder's causal padding).
    pub fn new_stream(&self) -> DecoderStream {
        let nblocks = self.dac.blocks.len();
        DecoderStream {
            pos: 0,
            pre: Vec::new(),
            kv: (0..self.transformer.layers.len())
                .map(|_| (Vec::new(), Vec::new()))
                .collect(),
            up_dw: vec![Vec::new(); self.upsample_convnext.len()],
            dac_pre: Vec::new(),
            blocks: (0..nblocks)
                .map(|i| BlockState {
                    carry: Vec::new(),
                    conv1: vec![Vec::new(); self.dac.blocks[i].res.len()],
                })
                .collect(),
            post: Vec::new(),
        }
    }

    /// Decodes the next `frames` (in order after everything fed to `st`) and returns exactly
    /// `frames.len() * 1920` samples in [-1, 1]. Only the new frames are computed.
    pub fn decode_step(
        &self,
        st: &mut DecoderStream,
        frames: &[[u32; NUM_CODEBOOKS]],
    ) -> Result<Vec<f32>> {
        self.decode_chunk(st, frames, true)
    }

    fn decode_chunk(
        &self,
        st: &mut DecoderStream,
        frames: &[[u32; NUM_CODEBOOKS]],
        run_dac: bool,
    ) -> Result<Vec<f32>> {
        let t0 = frames.len();
        if t0 == 0 {
            return Ok(Vec::new());
        }
        let hidden = self.cfg.vq_hidden_dim as usize;
        let latent = self.cfg.latent_dim as usize;
        let q = self.quantizer.decode(frames, hidden)?;
        let mut h = self.pre_conv.forward_stream(&q, t0, &mut st.pre)?;
        h = self
            .transformer
            .forward_stream(&h, t0, st.pos, &mut st.kv)?;
        let mut t = t0;
        for ((tc, cn), dw) in self
            .upsample_tconv
            .iter()
            .zip(&self.upsample_convnext)
            .zip(st.up_dw.iter_mut())
        {
            h = tc.forward(&h, t)?;
            t *= UPSAMPLE_RATIO;
            h = cn.forward_stream(&h, t, latent, dw)?;
        }
        if !run_dac {
            st.pos += t0;
            return Ok(Vec::new());
        }
        let dac = &self.dac;
        h = dac.pre.forward_stream(&h, t, &mut st.dac_pre)?;
        for (blk, bs) in dac.blocks.iter().zip(st.blocks.iter_mut()) {
            snake_inplace(&mut h, blk.in_ch, &blk.snake);
            h = blk.tconv.forward_stream(&h, t, &mut bs.carry)?;
            t *= blk.tconv.stride;
            let c = blk.out_ch;
            for (ru, s1) in blk.res.iter().zip(bs.conv1.iter_mut()) {
                let mut a = h.clone();
                snake_inplace(&mut a, c, &ru.act1);
                let mut a = ru.conv1.forward_stream(&a, t, s1)?;
                snake_inplace(&mut a, c, &ru.act2);
                let a = ru.conv2.forward(&a, t)?;
                h.par_iter_mut()
                    .zip(a.par_iter())
                    .for_each(|(s, v)| *s += v);
            }
        }
        snake_inplace(&mut h, super::DAC_CHANNELS[4], &dac.snake_post);
        let h = dac.post.forward_stream(&h, t, &mut st.post)?;
        if h.len() != t0 * HOP_LENGTH {
            return Err(Error::Config(format!(
                "stream decoder produced {} samples, expected {}",
                h.len(),
                t0 * HOP_LENGTH
            )));
        }
        st.pos += t0;
        Ok(h.into_iter().map(|v| v.clamp(-1.0, 1.0)).collect())
    }

    /// Walk the waveform generator backwards to find the history required
    /// at its input. Each causal convolution adds its left padding. A
    /// transposed convolution contributes its overlap and scales the
    /// required row count back down by its stride.
    fn dac_history_frames(&self) -> usize {
        let padding = |conv: &ConvF16| (conv.k - 1) * conv.dilation;
        let mut rows = padding(&self.dac.post);
        for block in self.dac.blocks.iter().rev() {
            for unit in &block.res {
                rows += padding(&unit.conv1) + padding(&unit.conv2);
            }
            let tc = &block.tconv;
            rows = (rows + tc.k - tc.stride).div_ceil(tc.stride);
        }
        rows += padding(&self.dac.pre);
        for _ in &self.upsample_tconv {
            rows = rows.div_ceil(UPSAMPLE_RATIO);
        }
        rows
    }

    /// Feeds `frames` through the decoder and drops the audio (ICL priming).
    pub fn prime_stream(
        &self,
        st: &mut DecoderStream,
        frames: &[[u32; NUM_CODEBOOKS]],
    ) -> Result<()> {
        // Preserve the original batching and update all transformer and
        // ConvNeXt state. Earlier waveform chunks are inaudible and their
        // entire DAC state is overwritten by the retained suffix.
        let history = self.dac_history_frames();
        let mut remaining = frames.len();
        for chunk in frames.chunks(32) {
            remaining -= chunk.len();
            self.decode_chunk(st, chunk, remaining < history)?;
        }
        Ok(())
    }
}
