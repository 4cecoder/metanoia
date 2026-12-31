//! Code predictor (MTP sub-talker): the 5-layer Qwen3 stack that emits the 15 acoustic
//! codes of each frame from the talker hidden state of that frame and its c0 code.
//!
//! Port of qwentts.cpp `src/code-predictor-weights.h` and `src/code-predictor-forward.h`,
//! with the sub-talker sampler of `src/sampling-graph.h` ([`crate::sampling::sample_sub`]).
//! The per-frame schedule follows `src/pipeline-tts.cpp`:
//!
//! - The predictor KV cache is local to a frame: it is reset at the start of each frame.
//! - Prefill (pass 0): rows `[talker_hidden, codec_embd_talker[c0]]` at positions 0 and 1.
//!   `mtp_proj` (identity when the GGUF has none) maps each row to the predictor width.
//!   Logits of the last row through `lm_head[0]` give code 1.
//! - Pass `k` (k = 2..=15): embed code `k-1` through `codec_embd[k-2]`, place it at position
//!   `k`, and read logits through `lm_head[k-1]`, giving code `k`.
//! - Code `k` is drawn with Philox subsequence `c0_subseq + k`. With the talker's c0 draw
//!   at `16 t`, the acoustic draws of frame `t` are `16t+1 ..= 16t+15`.
//!
//! The RoPE is plain 1D NEOX (half-split) at `code_pred.rope.freq_base`. It is implemented
//! here ([`PredictorRope`]) rather than with [`crate::rope::MRope`] because the oracle's
//! plain-rope kernel is compiled with FP contraction: each rotated element is
//! `fma(x0, cos, -(x1 * sin))` / `fma(x0, sin, x1 * cos)`. The talker's `MRope` uses the same
//! contraction (the oracle's talker graph calls the same `ggml_rope_ext` NEOX op); the two
//! only differ in the angle-axis bookkeeping. One ulp is enough to flip a Q8_0 activation
//! rounding and move the logits by 0.3.

use candle_core::{Device, Tensor};

use crate::config::{CodePredictorConfig, TalkerConfig};
use crate::gguf::GgufFile;
use crate::kv_cache::KvCache;
#[cfg(test)]
use crate::nn::value_sum_ggml;
use crate::nn::{
    dot_f32_ggml, ggml_expf, ggml_silu, host_f32, load_dense, load_linear, quantize_row_q8_0_into,
    quantize_rows_q8_0, rms_norm_with_gain, swiglu, value_sum_ggml_head, Linear, Q8Block,
};
use crate::rope::Position;
use crate::sampling::{sample_sub, SubParams};
use crate::{Error, Result};

/// Acoustic code groups predicted per frame (`num_code_groups - 1` for the 12 Hz talker).
pub const ACOUSTIC_GROUPS: usize = 15;

/// Philox subsequence of the sub-talker draw for acoustic code `code` (1-based, `1..=15`)
/// of the frame whose c0 draw is at `c0_subseq`.
///
/// Mirrors `subseq_base + 1 + g` in `sampling-graph.h` with `g = code - 1`.
pub fn acoustic_subseq(c0_subseq: i64, code: usize) -> i64 {
    c0_subseq + code as i64
}

/// One predictor decoder block (`code_pred.blk.{l}.*`).
#[derive(Debug)]
struct CpLayer {
    input_norm: Vec<f32>,
    post_attn_norm: Vec<f32>,
    q: Linear,
    k: Linear,
    v: Linear,
    /// Fused `Q+K+V` CPU Q8_0 matrix (1 rayon dispatch instead of 3).
    qkv: Option<(Linear, usize, usize, usize)>,
    o: Linear,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
    gate: Linear,
    up: Linear,
    /// Fused `gate+up` CPU Q8_0 matrix (1 rayon dispatch instead of 2).
    gate_up: Option<(Linear, usize, usize)>,
    down: Linear,
}

/// All code-predictor weights, read from the talker GGUF.
#[derive(Debug)]
pub struct CodePredictorWeights {
    cfg: CodePredictorConfig,
    /// Talker hidden width (the input of `mtp_proj`, and the width of the codec tables).
    talker_hidden: usize,
    /// Talker codec table `talker.codec_embd.weight` `[vocab, talker_hidden]`, used for the
    /// c0 row of the prefill.
    c0_embd: Tensor,
    /// `code_pred.mtp_proj` (talker width -> predictor width). `None` means identity.
    mtp_proj: Option<Linear>,
    norm: Vec<f32>,
    /// `code_pred.codec_embd.{g}` for acoustic groups `g = 0..15` (group `g` embeds code `g+1`).
    codec_embd: Vec<Tensor>,
    /// `code_pred.lm_head.{g}` for acoustic groups `g = 0..15` (group `g` predicts code `g+1`).
    lm_head: Vec<Linear>,
    layers: Vec<CpLayer>,
}

impl CodePredictorWeights {
    /// Loads the predictor from the talker GGUF. `cfg` is the talker config read from the same file.
    pub fn load(gguf: &GgufFile, cfg: &TalkerConfig, device: &Device) -> Result<Self> {
        let cp = cfg.code_predictor.clone();
        let groups = cfg.num_code_groups as usize;
        if groups != ACOUSTIC_GROUPS + 1 {
            return Err(Error::Config(format!(
                "code predictor needs {} code groups, model has {groups}",
                ACOUSTIC_GROUPS + 1
            )));
        }
        if cp.num_hidden_layers == 0
            || cp.num_key_value_heads == 0
            || cp.num_attention_heads % cp.num_key_value_heads != 0
        {
            return Err(Error::Config("invalid code predictor head layout".into()));
        }
        let c0_embd = load_dense(gguf, "talker.codec_embd.weight", device)?;
        let talker_hidden = c0_embd.dim(1)?;
        let mtp_proj = if gguf.has_tensor("code_pred.mtp_proj.weight") {
            let bias = gguf
                .has_tensor("code_pred.mtp_proj.bias")
                .then_some("code_pred.mtp_proj.bias");
            Some(load_linear(
                gguf,
                "code_pred.mtp_proj.weight",
                bias,
                device,
            )?)
        } else {
            None
        };
        if mtp_proj.is_none() && cp.hidden_size as usize != talker_hidden {
            return Err(Error::Config(format!(
                "code predictor width {} differs from talker width {talker_hidden} without mtp_proj",
                cp.hidden_size
            )));
        }
        let norm = host_f32(&load_dense(gguf, "code_pred.output_norm.weight", device)?)?;
        let mut codec_embd = Vec::with_capacity(ACOUSTIC_GROUPS);
        let mut lm_head = Vec::with_capacity(ACOUSTIC_GROUPS);
        for g in 0..ACOUSTIC_GROUPS {
            codec_embd.push(load_dense(
                gguf,
                &format!("code_pred.codec_embd.{g}.weight"),
                device,
            )?);
            lm_head.push(load_linear(
                gguf,
                &format!("code_pred.lm_head.{g}.weight"),
                None,
                device,
            )?);
        }
        let mut layers = Vec::with_capacity(cp.num_hidden_layers as usize);
        for l in 0..cp.num_hidden_layers {
            let p = |s: &str| format!("code_pred.blk.{l}.{s}");
            let q = load_linear(gguf, &p("attn_q.weight"), None, device)?;
            let k = load_linear(gguf, &p("attn_k.weight"), None, device)?;
            let v = load_linear(gguf, &p("attn_v.weight"), None, device)?;
            let qkv = match (q.cpu_q8_out(), k.cpu_q8_out(), v.cpu_q8_out()) {
                (Some(qo), Some(ko), Some(vo)) => {
                    Linear::concat_cpu_q8(&[&q, &k, &v]).map(|m| (m, qo, ko, vo))
                }
                _ => None,
            };
            let gate = load_linear(gguf, &p("ffn_gate.weight"), None, device)?;
            let up = load_linear(gguf, &p("ffn_up.weight"), None, device)?;
            let gate_up = match (gate.cpu_q8_out(), up.cpu_q8_out()) {
                (Some(go), Some(uo)) => Linear::concat_cpu_q8(&[&gate, &up]).map(|m| (m, go, uo)),
                _ => None,
            };
            layers.push(CpLayer {
                input_norm: host_f32(&load_dense(gguf, &p("attn_norm.weight"), device)?)?,
                post_attn_norm: host_f32(&load_dense(gguf, &p("ffn_norm.weight"), device)?)?,
                q,
                k,
                v,
                qkv,
                o: load_linear(gguf, &p("attn_output.weight"), None, device)?,
                q_norm: host_f32(&load_dense(gguf, &p("attn_q_norm.weight"), device)?)?,
                k_norm: host_f32(&load_dense(gguf, &p("attn_k_norm.weight"), device)?)?,
                gate,
                up,
                gate_up,
                down: load_linear(gguf, &p("ffn_down.weight"), None, device)?,
            });
        }
        Ok(Self {
            cfg: cp,
            talker_hidden,
            c0_embd,
            mtp_proj,
            norm,
            codec_embd,
            lm_head,
            layers,
        })
    }

    pub fn config(&self) -> &CodePredictorConfig {
        &self.cfg
    }

    /// Width of the talker hidden state that [`CodePredictor::predict_frame`] takes.
    pub fn talker_hidden_size(&self) -> usize {
        self.talker_hidden
    }
}

/// Reusable scratch buffers for `CodePredictor::forward_host` so single-row acoustic steps
/// (14 of 15 passes per frame) perform zero heap allocations across all 5 layers.
#[derive(Debug, Default)]
struct CpScratch {
    h: Vec<f32>,
    hq: Vec<Q8Block>,
    qkv: Vec<f32>,
    attn: Vec<f32>,
    o: Vec<f32>,
    gu: Vec<f32>,
    mlp: Vec<f32>,
    down: Vec<f32>,
}

/// Code predictor with its frame-local KV cache.
#[derive(Debug)]
pub struct CodePredictor {
    weights: CodePredictorWeights,
    rope: PredictorRope,
    cache: KvCache,
    /// Host-slice KV cache for the fast path (`[layer][kv_head][pos][hd]`, positions 0..=15).
    host_k: Vec<Vec<f32>>,
    host_v: Vec<Vec<f32>>,
    host_len: usize,
    scratch: CpScratch,
    /// Diagnostics: when `Some`, every layer output of every pass is appended (flattened rows).
    pub layer_taps: Option<Vec<Vec<f32>>>,
    /// Diagnostics: when `Some`, the 11 intra-layer stages of every layer of every pass are
    /// appended (see `layer_forward`; same order as the oracle's `cp-stages-f*.bin`).
    pub stage_taps: Option<Vec<Vec<f32>>>,
}

impl CodePredictor {
    pub fn new(weights: CodePredictorWeights) -> Result<Self> {
        let hd = weights.cfg.head_dim as usize;
        let rope = PredictorRope::new(hd, weights.cfg.rope_theta)?;
        // Positions 0..=15: the prefill writes 0 and 1, then pass k writes k.
        let cache = KvCache::new(
            weights.cfg.num_hidden_layers as usize,
            weights.cfg.num_key_value_heads as usize,
            hd,
            ACOUSTIC_GROUPS + 1,
            weights.c0_embd.device(),
        )?;
        let per_layer = weights.cfg.num_key_value_heads as usize * (ACOUSTIC_GROUPS + 1) * hd;
        let n_layers = weights.cfg.num_hidden_layers as usize;
        Ok(Self {
            weights,
            rope,
            cache,
            host_k: vec![vec![0.0; per_layer]; n_layers],
            host_v: vec![vec![0.0; per_layer]; n_layers],
            host_len: 0,
            scratch: CpScratch::default(),
            layer_taps: None,
            stage_taps: None,
        })
    }

    pub fn weights(&self) -> &CodePredictorWeights {
        &self.weights
    }

    /// Draws the 15 acoustic codes of one frame.
    ///
    /// - `talker_hidden`: post-norm talker hidden state of the step that produced `c0`.
    /// - `c0`: the frame's semantic code (embedded by the talker table for the prefill).
    /// - `c0_subseq`: Philox subsequence of the frame's c0 draw (`16t`); acoustic code `k`
    ///   draws from [`acoustic_subseq`]`(c0_subseq, k)`.
    /// - `forced`: teacher forcing. When `Some`, pass `k` embeds the golden code `k-1`
    ///   instead of the sample. The returned codes are the samples drawn in that context.
    ///   When `None`, the predictor runs free (each sample feeds the next pass).
    pub fn predict_frame(
        &mut self,
        talker_hidden: &[f32],
        c0: u32,
        params: &SubParams,
        seed: i64,
        c0_subseq: i64,
        forced: Option<&[u32; ACOUSTIC_GROUPS]>,
    ) -> Result<[u32; ACOUSTIC_GROUPS]> {
        self.predict_frame_inner(talker_hidden, c0, params, seed, c0_subseq, forced, None)
    }

    /// Like [`Self::predict_frame`], also returning the raw logits of every group
    /// (`[15][vocab]`, before temperature) for parity diagnostics.
    pub fn predict_frame_trace(
        &mut self,
        talker_hidden: &[f32],
        c0: u32,
        params: &SubParams,
        seed: i64,
        c0_subseq: i64,
        forced: Option<&[u32; ACOUSTIC_GROUPS]>,
    ) -> Result<([u32; ACOUSTIC_GROUPS], Vec<Vec<f32>>)> {
        let mut trace = Vec::with_capacity(ACOUSTIC_GROUPS);
        let out = self.predict_frame_inner(
            talker_hidden,
            c0,
            params,
            seed,
            c0_subseq,
            forced,
            Some(&mut trace),
        )?;
        Ok((out, trace))
    }

    #[allow(clippy::too_many_arguments)]
    fn predict_frame_inner(
        &mut self,
        talker_hidden: &[f32],
        c0: u32,
        params: &SubParams,
        seed: i64,
        c0_subseq: i64,
        forced: Option<&[u32; ACOUSTIC_GROUPS]>,
        mut trace: Option<&mut Vec<Vec<f32>>>,
    ) -> Result<[u32; ACOUSTIC_GROUPS]> {
        let th = self.weights.talker_hidden;
        if talker_hidden.len() != th {
            return Err(Error::Config(format!(
                "talker hidden has {} values, expected {th}",
                talker_hidden.len()
            )));
        }
        let talker_vocab = self.weights.c0_embd.dim(0)?;
        let acoustic_vocab = self.weights.cfg.vocab_size as usize;
        if c0 as usize >= talker_vocab {
            return Err(Error::Config(format!(
                "c0 {c0} outside talker vocab {talker_vocab}"
            )));
        }
        if let Some(f) = forced {
            if let Some(bad) = f.iter().find(|&&c| c as usize >= acoustic_vocab) {
                return Err(Error::Config(format!(
                    "forced code {bad} outside acoustic vocab {acoustic_vocab}"
                )));
            }
        }

        // Fast path (CPU, no diagnostics): host slices and a preallocated cache instead of ~25
        // tensor ops per layer per pass, which dominated the frame time (2026-11-30). Same kernels
        // and arithmetic order, so it is bit-identical (see the predictor golden tests).
        let fast = self.layer_taps.is_none()
            && self.stage_taps.is_none()
            && self.weights.c0_embd.device().is_cpu();
        self.cache.reset();
        self.host_len = 0;
        let device = self.weights.c0_embd.device().clone();
        let mut logits = if fast {
            let mut prefill = talker_hidden.to_vec();
            prefill.extend(host_f32(&self.weights.c0_embd.narrow(
                0,
                c0 as usize,
                1,
            )?)?);
            self.run_host(&prefill, &[0, 1], 0)?
        } else {
            let hidden_row = Tensor::from_slice(talker_hidden, (1, th), &device)?;
            let c0_row = self.weights.c0_embd.narrow(0, c0 as usize, 1)?;
            let prefill = Tensor::cat(&[hidden_row, c0_row], 0)?;
            self.run(&prefill, &[[0, 0, 0], [1, 1, 1]], 0)?
        };

        let mut out = [0u32; ACOUSTIC_GROUPS];
        for k in 1..=ACOUSTIC_GROUPS {
            if k > 1 {
                // Pass k: the input code is code k-1 (sampled, or golden under forcing).
                let fed = forced.map_or(out[k - 2], |f| f[k - 2]);
                let row = self.weights.codec_embd[k - 2].narrow(0, fed as usize, 1)?;
                logits = if fast {
                    self.run_host(&host_f32(&row)?, &[k], k - 1)?
                } else {
                    let pos = k as u32;
                    self.run(&row, &[[pos, pos, pos]], k - 1)?
                };
            }
            let draw = sample_sub(&logits, params, seed, acoustic_subseq(c0_subseq, k));
            out[k - 1] = u32::try_from(draw)
                .map_err(|_| Error::Config("sampled code does not fit u32".into()))?;
            if let Some(trace) = &mut trace {
                trace.push(std::mem::take(&mut logits));
            }
        }
        Ok(out)
    }

    /// Runs `input` rows (talker width, `[T, talker_hidden]`) through `mtp_proj` and the
    /// predictor layers, appends `T` cache positions, and returns the logits of the last row
    /// through `lm_head[head]`.
    fn run(&mut self, input: &Tensor, positions: &[Position], head: usize) -> Result<Vec<f32>> {
        let t = input.dim(0)?;
        if t == 0 || t != positions.len() {
            return Err(Error::Config(format!(
                "predictor got {} positions for {t} rows",
                positions.len()
            )));
        }
        let w = &self.weights;
        let cfg = &w.cfg;
        let mut x = match &w.mtp_proj {
            Some(p) => p.forward(input)?,
            None => input.clone(),
        };
        let start = self.cache.len();
        for (l, layer) in w.layers.iter().enumerate() {
            x = layer_forward(
                layer,
                &x,
                positions,
                &self.rope,
                cfg,
                &self.cache,
                l,
                start,
                &mut self.stage_taps,
            )?;
            if let Some(taps) = self.layer_taps.as_mut() {
                taps.push(host_f32(&x)?);
            }
        }
        self.cache.advance(t)?;
        let h = rms_norm_with_gain(&x, &w.norm, cfg.rms_norm_eps)?;
        let last = h.narrow(0, t - 1, 1)?;
        let lm = w
            .lm_head
            .get(head)
            .ok_or_else(|| Error::Config(format!("no code predictor head {head}")))?;
        Ok(lm.forward(&last)?.flatten_all()?.to_vec1::<f32>()?)
    }
}

impl CodePredictor {
    /// [`Self::run`] on host slices: `input` is `T` rows of talker width at `positions`, appended
    /// to the host cache. Same arithmetic as the tensor path, op for op.
    fn run_host(&mut self, input: &[f32], positions: &[usize], head: usize) -> Result<Vec<f32>> {
        let w = &self.weights;
        let cfg = &w.cfg;
        let t = positions.len();
        if t == 0 || input.len() != t * w.talker_hidden {
            return Err(Error::Config(format!(
                "predictor host input {} for {t} rows",
                input.len()
            )));
        }
        let (nq, nkv, hd) = (
            cfg.num_attention_heads as usize,
            cfg.num_key_value_heads as usize,
            cfg.head_dim as usize,
        );
        let eps = cfg.rms_norm_eps;
        let mut x = match &w.mtp_proj {
            Some(p) => p.forward_slice(input, t)?,
            None => input.to_vec(),
        };
        let width = x.len() / t;
        let start = self.host_len;
        let stride = ACOUSTIC_GROUPS + 1;
        if start + t > stride {
            return Err(Error::Config("predictor host cache overflow".into()));
        }
        let scale = 1.0f32 / (hd as f32).sqrt();
        let group = nq / nkv;
        if t == 1 {
            let sc = &mut self.scratch;
            let mut p_buf = [0f32; ACOUSTIC_GROUPS + 1];
            let allowed = start + 1;
            for (l, layer) in w.layers.iter().enumerate() {
                rms_rows_into(&x, &layer.input_norm, eps, &mut sc.h);
                quantize_row_q8_0_into(&sc.h, &mut sc.hq)?;
                let (qo, ko) = if let Some((qkv, qo, ko, _vo)) = &layer.qkv {
                    if !qkv.forward_q8_row_into(&sc.hq, &mut sc.qkv) {
                        sc.qkv = qkv.forward_slice(&sc.h, 1)?;
                    }
                    (*qo, *ko)
                } else {
                    let q = layer.q.forward_slice(&sc.h, 1)?;
                    let k = layer.k.forward_slice(&sc.h, 1)?;
                    let v = layer.v.forward_slice(&sc.h, 1)?;
                    let (qo, ko) = (q.len(), k.len());
                    sc.qkv.clear();
                    sc.qkv.extend_from_slice(&q);
                    sc.qkv.extend_from_slice(&k);
                    sc.qkv.extend_from_slice(&v);
                    (qo, ko)
                };
                let (q_slice, kv_slice) = sc.qkv.split_at_mut(qo);
                let (k_slice, v_slice) = kv_slice.split_at_mut(ko);
                rms_rows_inplace(q_slice, &layer.q_norm, eps);
                rms_rows_inplace(k_slice, &layer.k_norm, eps);
                self.rope.apply_rows(q_slice, nq, positions);
                self.rope.apply_rows(k_slice, nkv, positions);

                let (kc, vc) = (&mut self.host_k[l], &mut self.host_v[l]);
                for g in 0..nkv {
                    let src = g * hd;
                    let dst = (g * stride + start) * hd;
                    kc[dst..dst + hd].copy_from_slice(&k_slice[src..src + hd]);
                    vc[dst..dst + hd].copy_from_slice(&v_slice[src..src + hd]);
                }

                sc.attn.resize(nq * hd, 0.0);
                for h_i in 0..nq {
                    let kvh = h_i / group;
                    let qrow = &q_slice[h_i * hd..(h_i + 1) * hd];
                    let p = &mut p_buf[..allowed];
                    let mut max = f32::NEG_INFINITY;
                    for (key, slot) in p.iter_mut().enumerate() {
                        let krow = &kc[(kvh * stride + key) * hd..(kvh * stride + key + 1) * hd];
                        let s = dot_f32_ggml(qrow, krow) * scale;
                        *slot = s;
                        if s > max {
                            max = s;
                        }
                    }
                    for v in p.iter_mut() {
                        *v = ggml_expf(*v - max);
                    }
                    let at = |idx: usize| if idx < allowed { p[idx] } else { 0.0 };
                    let mut sum = 0f64;
                    for c in (0..allowed).step_by(4) {
                        let chunk = (at(c) + at(c + 1)) + (at(c + 2) + at(c + 3));
                        sum += f64::from(chunk);
                    }
                    let inv = (1.0f64 / sum) as f32;
                    for v in p.iter_mut() {
                        *v *= inv;
                    }
                    let v_head = &vc[kvh * stride * hd..(kvh * stride + allowed) * hd];
                    let dst = &mut sc.attn[h_i * hd..(h_i + 1) * hd];
                    value_sum_ggml_head(p, v_head, hd, dst);
                }

                quantize_row_q8_0_into(&sc.attn, &mut sc.hq)?;
                if !layer.o.forward_q8_row_into(&sc.hq, &mut sc.o) {
                    sc.o = layer.o.forward_slice(&sc.attn, 1)?;
                }
                for (xv, ov) in x.iter_mut().zip(&sc.o) {
                    *xv += ov;
                }

                rms_rows_into(&x, &layer.post_attn_norm, eps, &mut sc.h);
                quantize_row_q8_0_into(&sc.h, &mut sc.hq)?;
                if let Some((gu, go, _uo)) = &layer.gate_up {
                    if !gu.forward_q8_row_into(&sc.hq, &mut sc.gu) {
                        sc.gu = gu.forward_slice(&sc.h, 1)?;
                    }
                    let (g_row, u_row) = sc.gu.split_at(*go);
                    sc.mlp.clear();
                    sc.mlp
                        .extend(g_row.iter().zip(u_row).map(|(&g, &u)| ggml_silu(g) * u));
                } else {
                    let gate = layer.gate.forward_slice(&sc.h, 1)?;
                    let up = layer.up.forward_slice(&sc.h, 1)?;
                    sc.mlp.clear();
                    sc.mlp
                        .extend(gate.iter().zip(&up).map(|(&g, &u)| ggml_silu(g) * u));
                }

                quantize_row_q8_0_into(&sc.mlp, &mut sc.hq)?;
                if !layer.down.forward_q8_row_into(&sc.hq, &mut sc.down) {
                    sc.down = layer.down.forward_slice(&sc.mlp, 1)?;
                }
                for (xv, dv) in x.iter_mut().zip(&sc.down) {
                    *xv += dv;
                }
            }
            self.host_len = start + 1;
            rms_rows_into(&x, &w.norm, eps, &mut sc.h);
            let lm = w
                .lm_head
                .get(head)
                .ok_or_else(|| Error::Config(format!("no code predictor head {head}")))?;
            quantize_row_q8_0_into(&sc.h, &mut sc.hq)?;
            let mut logits = Vec::new();
            if lm.forward_q8_row_into(&sc.hq, &mut logits) {
                return Ok(logits);
            }
            return lm.forward_slice(&sc.h, 1);
        }

        for (l, layer) in w.layers.iter().enumerate() {
            let h = rms_rows(&x, &layer.input_norm, eps);
            let hq = quantize_rows_q8_0(&h, width)?;
            let (mut q, mut k, v) = if let Some((qkv, qo, ko, vo)) = &layer.qkv {
                let all = qkv.forward_q8_slice(&hq, &h, t)?;
                let total = qo + ko + vo;
                if t == 1 {
                    (
                        all[..*qo].to_vec(),
                        all[*qo..*qo + *ko].to_vec(),
                        all[*qo + *ko..].to_vec(),
                    )
                } else {
                    let mut qv = Vec::with_capacity(t * qo);
                    let mut kv = Vec::with_capacity(t * ko);
                    let mut vv = Vec::with_capacity(t * vo);
                    for row in all.chunks_exact(total) {
                        qv.extend_from_slice(&row[..*qo]);
                        kv.extend_from_slice(&row[*qo..*qo + *ko]);
                        vv.extend_from_slice(&row[*qo + *ko..]);
                    }
                    (qv, kv, vv)
                }
            } else {
                (
                    layer.q.forward_q8_slice(&hq, &h, t)?,
                    layer.k.forward_q8_slice(&hq, &h, t)?,
                    layer.v.forward_q8_slice(&hq, &h, t)?,
                )
            };
            q = rms_rows(&q, &layer.q_norm, eps);
            k = rms_rows(&k, &layer.k_norm, eps);
            self.rope.apply_rows(&mut q, nq, positions);
            self.rope.apply_rows(&mut k, nkv, positions);
            // Cache layout [kv_head][pos][hd]; rows arrive as [t][kv_head][hd].
            let (kc, vc) = (&mut self.host_k[l], &mut self.host_v[l]);
            for ti in 0..t {
                for g in 0..nkv {
                    let src = (ti * nkv + g) * hd;
                    let dst = (g * stride + start + ti) * hd;
                    kc[dst..dst + hd].copy_from_slice(&k[src..src + hd]);
                    vc[dst..dst + hd].copy_from_slice(&v[src..src + hd]);
                }
            }
            // Attention output [t][nq*hd] (the tensor path computes [nq][t][hd] then transposes).
            let mut attn = vec![0f32; t * nq * hd];
            let scale = 1.0f32 / (hd as f32).sqrt();
            let group = nq / nkv;
            let mut p_buf = [0f32; ACOUSTIC_GROUPS + 1];
            for h_i in 0..nq {
                let kvh = h_i / group;
                for i in 0..t {
                    let allowed = start + i + 1;
                    let qrow = &q[(i * nq + h_i) * hd..(i * nq + h_i + 1) * hd];
                    let p = &mut p_buf[..allowed];
                    let mut max = f32::NEG_INFINITY;
                    for (key, slot) in p.iter_mut().enumerate() {
                        let krow = &kc[(kvh * stride + key) * hd..(kvh * stride + key + 1) * hd];
                        let s = dot_f32_ggml(qrow, krow) * scale;
                        *slot = s;
                        if s > max {
                            max = s;
                        }
                    }
                    for v in p.iter_mut() {
                        *v = ggml_expf(*v - max);
                    }
                    let at = |idx: usize| if idx < allowed { p[idx] } else { 0.0 };
                    let mut sum = 0f64;
                    for c in (0..allowed).step_by(4) {
                        let chunk = (at(c) + at(c + 1)) + (at(c + 2) + at(c + 3));
                        sum += f64::from(chunk);
                    }
                    let inv = (1.0f64 / sum) as f32;
                    for v in p.iter_mut() {
                        *v *= inv;
                    }
                    let v_head = &vc[kvh * stride * hd..(kvh * stride + allowed) * hd];
                    let dst = &mut attn[(i * nq + h_i) * hd..(i * nq + h_i + 1) * hd];
                    value_sum_ggml_head(p, v_head, hd, dst);
                }
            }
            let o = layer.o.forward_slice(&attn, t)?;
            for (xv, ov) in x.iter_mut().zip(&o) {
                *xv += ov;
            }
            let h2 = rms_rows(&x, &layer.post_attn_norm, eps);
            let h2q = quantize_rows_q8_0(&h2, width)?;
            let mlp: Vec<f32> = if let Some((gu, go, uo)) = &layer.gate_up {
                let all = gu.forward_q8_slice(&h2q, &h2, t)?;
                let total = go + uo;
                let mut out = Vec::with_capacity(t * go);
                for row in all.chunks_exact(total) {
                    let (g_row, u_row) = row.split_at(*go);
                    out.extend(g_row.iter().zip(u_row).map(|(&g, &u)| ggml_silu(g) * u));
                }
                out
            } else {
                let gate = layer.gate.forward_q8_slice(&h2q, &h2, t)?;
                let up = layer.up.forward_q8_slice(&h2q, &h2, t)?;
                gate.iter()
                    .zip(&up)
                    .map(|(&g, &u)| ggml_silu(g) * u)
                    .collect()
            };
            let down = layer.down.forward_slice(&mlp, t)?;
            for (xv, dv) in x.iter_mut().zip(&down) {
                *xv += dv;
            }
        }
        self.host_len = start + t;
        let last = &x[(t - 1) * width..t * width];
        let h = rms_rows(last, &w.norm, eps);
        let lm = w
            .lm_head
            .get(head)
            .ok_or_else(|| Error::Config(format!("no code predictor head {head}")))?;
        lm.forward_slice(&h, 1)
    }
}

/// `rms_norm_with_gain` on host rows of width `gain.len()` (identical arithmetic).
fn rms_rows(x: &[f32], gain: &[f32], eps: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(x.len());
    rms_rows_into(x, gain, eps, &mut out);
    out
}

/// `rms_norm_with_gain` writing into a reusable `Vec<f32>` buffer.
fn rms_rows_into(x: &[f32], gain: &[f32], eps: f32, out: &mut Vec<f32>) {
    let n = gain.len();
    out.clear();
    out.reserve(x.len());
    for row in x.chunks_exact(n) {
        let sum: f64 = row.iter().map(|v| f64::from(v * v)).sum();
        let mean = (sum / n as f64) as f32;
        let scale = 1.0f32 / (mean + eps).sqrt();
        out.extend(row.iter().zip(gain).map(|(v, w)| (v * scale) * w));
    }
}

/// `rms_norm_with_gain` in place on host rows of width `gain.len()`.
fn rms_rows_inplace(x: &mut [f32], gain: &[f32], eps: f32) {
    let n = gain.len();
    for row in x.chunks_exact_mut(n) {
        let sum: f64 = row.iter().map(|v| f64::from(v * v)).sum();
        let mean = (sum / n as f64) as f32;
        let scale = 1.0f32 / (mean + eps).sqrt();
        for (v, w) in row.iter_mut().zip(gain) {
            *v = (*v * scale) * w;
        }
    }
}

/// One predictor decoder block (pre-norm, QK-RMSNorm, plain NEOX RoPE, GQA, SwiGLU).
/// `start` is the cache length before this forward. Mirrors `talker.rs::layer_forward`.
#[allow(clippy::too_many_arguments)]
fn layer_forward(
    layer: &CpLayer,
    x: &Tensor,
    positions: &[Position],
    rope: &PredictorRope,
    cfg: &CodePredictorConfig,
    cache: &KvCache,
    l: usize,
    start: usize,
    taps: &mut Option<Vec<Vec<f32>>>,
) -> Result<Tensor> {
    let mut tap = |t: &Tensor| -> Result<()> {
        if let Some(v) = taps.as_mut() {
            v.push(host_f32(t)?);
        }
        Ok(())
    };
    let t = x.dim(0)?;
    let (nq, nkv, hd) = (
        cfg.num_attention_heads as usize,
        cfg.num_key_value_heads as usize,
        cfg.head_dim as usize,
    );
    let eps = cfg.rms_norm_eps;

    let h = rms_norm_with_gain(x, &layer.input_norm, eps)?;
    tap(&h)?;
    let (q, k, v) = if layer.q.is_cpu_q8() && layer.k.is_cpu_q8() && layer.v.is_cpu_q8() {
        let hv = host_f32(&h)?;
        let hq = quantize_rows_q8_0(&hv, layer.input_norm.len())?;
        (
            layer.q.forward_q8(&hq, &h)?.reshape((t, nq, hd))?,
            layer.k.forward_q8(&hq, &h)?.reshape((t, nkv, hd))?,
            layer.v.forward_q8(&hq, &h)?.reshape((t, nkv, hd))?,
        )
    } else {
        (
            layer.q.forward(&h)?.reshape((t, nq, hd))?,
            layer.k.forward(&h)?.reshape((t, nkv, hd))?,
            layer.v.forward(&h)?.reshape((t, nkv, hd))?,
        )
    };
    tap(&q)?;
    tap(&k)?;
    tap(&v)?;
    let q = rms_norm_with_gain(&q, &layer.q_norm, eps)?;
    let k = rms_norm_with_gain(&k, &layer.k_norm, eps)?;
    let q = rope.apply(&q, positions)?;
    let k = rope.apply(&k, positions)?;
    tap(&q)?;
    tap(&k)?;

    // Cache layout is [kv_heads, T, hd].
    let k_c = k.transpose(0, 1)?.contiguous()?;
    let v_c = v.transpose(0, 1)?.contiguous()?;
    cache.write(l, &k_c, &v_c)?;
    let (k_all, v_all) = cache.view(l, start + t)?;

    let attn = attention(
        &q.transpose(0, 1)?.contiguous()?,
        &k_all,
        &v_all,
        nq / nkv,
        start,
    )?;
    let attn = attn.transpose(0, 1)?.contiguous()?.reshape((t, nq * hd))?;
    tap(&attn)?;
    let x = (x + layer.o.forward(&attn)?)?;
    tap(&x)?;

    let h2 = rms_norm_with_gain(&x, &layer.post_attn_norm, eps)?;
    tap(&h2)?;
    let (gate, up) = if layer.gate.is_cpu_q8() && layer.up.is_cpu_q8() {
        let h2v = host_f32(&h2)?;
        let h2q = quantize_rows_q8_0(&h2v, layer.post_attn_norm.len())?;
        (
            layer.gate.forward_q8(&h2q, &h2)?,
            layer.up.forward_q8(&h2q, &h2)?,
        )
    } else {
        (layer.gate.forward(&h2)?, layer.up.forward(&h2)?)
    };
    let mlp = swiglu(&gate, &up)?;
    tap(&mlp)?;
    Ok((x + layer.down.forward(&mlp)?)?)
}

/// Causal GQA attention with the same F32 arithmetic order as `talker.rs::attention`
/// (ggml `vec_dot`, `expf`, chunked softmax sums, and the four-lane value sum).
/// `q` is `[nq, T, hd]`, `k`/`v` are `[nkv, S, hd]` with `S = start + T`. Query row `i`
/// sees keys `0..=start+i`. Query head `h` reads kv head `h / group`.
fn attention(q: &Tensor, k: &Tensor, v: &Tensor, group: usize, start: usize) -> Result<Tensor> {
    let (nq, t, hd) = q.dims3()?;
    let (_nkv, s, _) = k.dims3()?;
    let qv = host_f32(q)?;
    let kv = host_f32(k)?;
    let vv = host_f32(v)?;
    let scale = 1.0f32 / (hd as f32).sqrt();
    let mut out = vec![0f32; nq * t * hd];
    for h in 0..nq {
        let kvh = h / group;
        for i in 0..t {
            let allowed = start + i + 1;
            let qrow = &qv[(h * t + i) * hd..(h * t + i + 1) * hd];
            let mut p: Vec<f32> = (0..allowed)
                .map(|key| {
                    let krow = &kv[(kvh * s + key) * hd..(kvh * s + key + 1) * hd];
                    dot_f32_ggml(qrow, krow) * scale
                })
                .collect();
            let max = p.iter().fold(f32::NEG_INFINITY, |m, &x| m.max(x));
            for x in p.iter_mut() {
                *x = ggml_expf(*x - max);
            }
            let at = |idx: usize| if idx < allowed { p[idx] } else { 0.0 };
            let mut sum = 0f64;
            for c in (0..allowed).step_by(4) {
                let chunk = (at(c) + at(c + 1)) + (at(c + 2) + at(c + 3));
                sum += f64::from(chunk);
            }
            let inv = (1.0f64 / sum) as f32;
            for x in p.iter_mut() {
                *x *= inv;
            }
            let dst = &mut out[(h * t + i) * hd..(h * t + i + 1) * hd];
            let v_head = &vv[kvh * s * hd..(kvh + 1) * s * hd];
            value_sum_ggml_head(&p, v_head, hd, dst);
        }
    }
    Ok(Tensor::from_vec(out, (nq, t, hd), q.device())?)
}

/// Plain NEOX RoPE of the predictor, matching ggml's `rope_cache_init` + `rotate_pairs` with the
/// oracle's fused multiply-adds (see the module docs). Precomputes cos/sin for positions `0..=15`.
#[derive(Debug, Clone)]
struct PredictorRope {
    head_dim: usize,
    theta_scale: f32,
    /// Precomputed `(cos, sin)` tables for positions `0..=ACOUSTIC_GROUPS`.
    cached_cs: Vec<Vec<(f32, f32)>>,
}

impl PredictorRope {
    fn new(head_dim: usize, theta: f32) -> Result<Self> {
        if head_dim == 0 || head_dim % 2 != 0 {
            return Err(Error::Config(format!(
                "rope head_dim {head_dim} must be even"
            )));
        }
        let theta_scale = theta.powf(-2.0f32 / head_dim as f32);
        let half = head_dim / 2;
        let cached_cs = (0..=ACOUSTIC_GROUPS)
            .map(|pos| {
                let mut t = pos as f32;
                (0..half)
                    .map(|_| {
                        let out = (t.cos(), t.sin());
                        t *= theta_scale;
                        out
                    })
                    .collect()
            })
            .collect();
        Ok(Self {
            head_dim,
            theta_scale,
            cached_cs,
        })
    }

    /// [`Self::apply`] in place on host rows `[T][heads][head_dim]` at `positions` (same math).
    fn apply_rows(&self, v: &mut [f32], heads: usize, positions: &[usize]) {
        let d = self.head_dim;
        let half = d / 2;
        let mut scratch = Vec::new();
        for (ti, &p) in positions.iter().enumerate() {
            let cs: &[(f32, f32)] = if let Some(cached) = self.cached_cs.get(p) {
                cached
            } else {
                scratch.clear();
                let mut theta = p as f32;
                for _ in 0..half {
                    scratch.push((theta.cos(), theta.sin()));
                    theta *= self.theta_scale;
                }
                &scratch
            };
            for h in 0..heads {
                let base = (ti * heads + h) * d;
                for (j, &(cos, sin)) in cs.iter().enumerate() {
                    let (x0, x1) = (v[base + j], v[base + half + j]);
                    v[base + j] = x0.mul_add(cos, -(x1 * sin));
                    v[base + half + j] = x0.mul_add(sin, x1 * cos);
                }
            }
        }
    }

    /// Rotates `x` `[T, heads, head_dim]`; row `i` sits at position `positions[i][0]`.
    fn apply(&self, x: &Tensor, positions: &[Position]) -> Result<Tensor> {
        let (t, heads, d) = x.dims3()?;
        if d != self.head_dim || t != positions.len() {
            return Err(Error::Config(format!(
                "predictor rope got [{t}, {heads}, {d}] with {} positions",
                positions.len()
            )));
        }
        let half = d / 2;
        let mut v = host_f32(x)?;
        let mut scratch = Vec::new();
        for (ti, pos) in positions.iter().enumerate() {
            let p = pos[0] as usize;
            let cs: &[(f32, f32)] = if let Some(cached) = self.cached_cs.get(p) {
                cached
            } else {
                scratch.clear();
                let mut theta = pos[0] as f32;
                for _ in 0..half {
                    scratch.push((theta.cos(), theta.sin()));
                    theta *= self.theta_scale;
                }
                &scratch
            };
            for h in 0..heads {
                let base = (ti * heads + h) * d;
                for (j, &(cos, sin)) in cs.iter().enumerate() {
                    let (x0, x1) = (v[base + j], v[base + half + j]);
                    v[base + j] = x0.mul_add(cos, -(x1 * sin));
                    v[base + half + j] = x0.mul_add(sin, x1 * cos);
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
    use crate::generate::c0_subseq;

    #[test]
    fn acoustic_draws_follow_c0_of_their_frame() {
        for t in 0..4usize {
            let base = c0_subseq(t, 16);
            assert_eq!(base, 16 * t as i64);
            for k in 1..=ACOUSTIC_GROUPS {
                assert_eq!(acoustic_subseq(base, k), 16 * t as i64 + k as i64);
            }
            // The 15 acoustic draws never reach the next frame's c0 draw.
            let next_c0 = c0_subseq(t + 1, 16);
            assert!(acoustic_subseq(base, ACOUSTIC_GROUPS) < next_c0);
            assert_eq!(acoustic_subseq(base, 1), base + 1);
        }
    }

    #[test]
    fn value_sum_uses_ggml_four_by_four_accumulators() {
        // Keys 0 and 4 share lane 0 of different accumulators (sum0 and sum1): the oracle adds
        // their separately rounded products. It does not fuse key 4 into the key-0 chain
        // (`acc[key % 4]` fma), which rounds differently for inexact products.
        let mut separated = 0;
        for i in 1..400u32 {
            let (w0, w4) = (0.1 + i as f32 * 0.0013, 0.7 - i as f32 * 0.0009);
            let (v0, v4) = (1.0 + i as f32 * 0.0171, -0.3 + i as f32 * 0.0093);
            let p = [w0, 0.0, 0.0, 0.0, w4];
            let v = [v0, 0.0, 0.0, 0.0, v4];
            let got = value_sum_ggml(&p, |k| v[k], 16);
            assert_eq!(got, (w0 * v0) + (w4 * v4));
            separated += usize::from(got != w4.mul_add(v4, w0 * v0));
        }
        assert!(
            separated > 0,
            "no input separated the two accumulation orders"
        );
    }

    #[test]
    fn rope_fuses_the_first_product_like_clang_fp_contract() {
        // fma(x0, cos, -(x1*sin)) differs from x0*cos - x1*sin for some inputs; the predictor
        // must follow the fused form (and the talker's M-RoPE must not, see rope.rs).
        let rope = PredictorRope::new(4, 1e4).unwrap();
        let mut separated = 0;
        for n in 1..200u32 {
            let x0 = 1.0f32 + n as f32 * 0.0137;
            let x1 = 0.31f32 + n as f32 * 0.0071;
            let x = Tensor::from_vec(vec![x0, 0.5, x1, -0.25], (1, 1, 4), &Device::Cpu).unwrap();
            let pos = n % 15 + 1;
            let y = host_f32(&rope.apply(&x, &[[pos; 3]]).unwrap()).unwrap();
            let (c, s) = ((pos as f32).cos(), (pos as f32).sin());
            assert_eq!(y[0], x0.mul_add(c, -(x1 * s)));
            assert_eq!(y[2], x0.mul_add(s, x1 * c));
            separated += usize::from(y[0] != x0 * c - x1 * s);
        }
        assert!(
            separated > 0,
            "no input separated fused from unfused rotation"
        );
    }

    #[test]
    fn single_visible_key_returns_its_value() {
        // One query row that sees only key 0 must return value 0 exactly.
        let q = Tensor::from_vec(vec![0.5f32, -1.0, 0.25, 2.0], (1, 1, 4), &Device::Cpu).unwrap();
        let k = Tensor::from_vec(vec![1.0f32, 0.0, 0.0, 0.0], (1, 1, 4), &Device::Cpu).unwrap();
        let v = Tensor::from_vec(vec![3.0f32, -2.0, 0.5, 7.0], (1, 1, 4), &Device::Cpu).unwrap();
        let out = attention(&q, &k, &v, 1, 0).unwrap();
        let got = host_f32(&out).unwrap();
        assert_eq!(got, vec![3.0, -2.0, 0.5, 7.0]);
    }

    #[test]
    fn causal_mask_hides_later_keys() {
        // Two positions, the first query must ignore key 1 and value 1.
        let q = Tensor::from_vec(
            vec![1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            (1, 2, 4),
            &Device::Cpu,
        )
        .unwrap();
        let k = Tensor::from_vec(
            vec![1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            (1, 2, 4),
            &Device::Cpu,
        )
        .unwrap();
        let v = Tensor::from_vec(
            vec![1.0f32, 2.0, 3.0, 4.0, 10.0, 20.0, 30.0, 40.0],
            (1, 2, 4),
            &Device::Cpu,
        )
        .unwrap();
        let out = host_f32(&attention(&q, &k, &v, 1, 0).unwrap()).unwrap();
        assert_eq!(&out[0..4], &[1.0, 2.0, 3.0, 4.0]);
        // Second row mixes both values, so it lies strictly between them.
        assert!(out[4] > 1.0 && out[4] < 10.0);
    }
}
