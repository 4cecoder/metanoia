//! Codec encoder of the Qwen3-TTS 12 Hz tokenizer: 24 kHz mono waveform -> 16-group RVQ codes.
//!
//! 1:1 with `pipeline_codec_encode` of qwentts.cpp (`pipeline-codec.cpp`), built from its modules:
//! - `seanet-encoder.h`: causal conv k=7, 4 x (residual block, ELU, strided conv) with ratios
//!   4/5/6/8 and channels 64..1024, ELU, causal conv k=3 to 512 (25 Hz),
//! - `encoder-transformer.h`: 8-layer pre-LayerNorm transformer (bias LN, no q/k/v/o bias,
//!   full causal attention with NEOX RoPE, GELU(erf) MLP, LayerScale),
//! - `encoder-downsample.h`: k=4 stride-2 conv with replicate padding (12.5 Hz),
//! - `quantizer-encode.h`: split RVQ, 1 semantic + 15 acoustic codebooks, nearest centroid per
//!   residual stage by `||c||^2 - 2 <r, c>` with the first minimum winning ties.
//!
//! Convolutions run as ggml runs them: F16 weights, F16 im2col activations, `ggml_vec_dot_f16`
//! accumulation ([`Precision::Exact`]); [`Precision::Fast`] replaces that dot with a threaded
//! f32 GEMM over the same F16-rounded operands.

use candle_core::{Device, Tensor};
use rayon::prelude::*;

use super::decode::{
    add_bias, add_bias_par, f32_tensor, linear, load_linear_2d, matmul_nt, rope_neox, round_f16,
    round_f16_vec, Frames, HOP_LENGTH, NUM_CODEBOOKS,
};
use super::exact::matmul_f16_nt;
use crate::config::{CodecConfig, CodecEncoderConfig};
use crate::gguf::GgufFile;
use crate::nn::{dot_f32_ggml, ggml_expf, Linear};
use crate::{Error, Result};

/// Number of strided SEANet stages.
const SEANET_STAGES: usize = 4;
/// Codebooks of the semantic group.
const NUM_SEMANTIC: usize = 1;
/// Output rows per GEMM call (bounds the im2col scratch).
const ENC_ROW_CHUNK: usize = 2048;

/// Arithmetic of the convolutions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    /// Bit-exact emulation of the ggml CPU f16 dot product (slow).
    Exact,
    /// f32 GEMM over F16-rounded operands (~10x faster; semantic group agrees >99%, overall ~85%
    /// vs ggml's fp16-accumulated SEANet).
    #[default]
    Fast,
}

/// Edge handling of a causal convolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pad {
    /// Zero padding (SEANet).
    Zero,
    /// Replicate the first / last frame (the final downsample).
    Replicate,
}

/// Causal strided Conv1d with F16 weights (`qwen_causal_conv1d`, dilation 1).
#[derive(Debug)]
struct EncConv {
    /// `[oc, ic * k]`, channel-major (`ic * k + tap`), F16-rounded.
    w_flat: Vec<f32>,
    w: Option<Tensor>,
    bias: Option<Vec<f32>>,
    ic: usize,
    oc: usize,
    k: usize,
    stride: usize,
    pad: Pad,
}

impl EncConv {
    #[allow(clippy::too_many_arguments)]
    fn load(
        gguf: &GgufFile,
        name: &str,
        ic: usize,
        oc: usize,
        k: usize,
        stride: usize,
        pad: Pad,
        precision: Precision,
    ) -> Result<Self> {
        let w: Vec<f32> = f32_tensor(gguf, &format!("{name}.weight"), oc * ic * k)?
            .into_iter()
            .map(round_f16)
            .collect();
        let bias = if gguf.has_tensor(&format!("{name}.bias")) {
            Some(f32_tensor(gguf, &format!("{name}.bias"), oc)?)
        } else {
            None
        };
        let tensor = match precision {
            Precision::Fast => Some(Tensor::from_vec(w.clone(), (oc, ic * k), &Device::Cpu)?),
            Precision::Exact => None,
        };
        Ok(Self {
            w_flat: if precision == Precision::Exact {
                w
            } else {
                Vec::new()
            },
            w: tensor,
            bias,
            ic,
            oc,
            k,
            stride,
            pad,
        })
    }

    /// `x` is `[t, ic]`; returns `([t_out, oc], t_out)`, `t_out = ceil(t / stride)`.
    fn forward(&self, x: &[f32], t: usize) -> Result<(Frames, usize)> {
        let (ic, k, s) = (self.ic, self.k, self.stride);
        if t == 0 || x.len() != t * ic {
            return Err(Error::Config(format!(
                "encoder conv input of length {} is not [{t}, {ic}]",
                x.len()
            )));
        }
        let padding_tot = k - s;
        let n_frames = (t + padding_tot - k).div_ceil(s) + 1;
        let ideal = (n_frames - 1) * s + k - padding_tot;
        let extra = ideal.saturating_sub(t);

        // F16 im2col activations; padding copies the rounded edge frame.
        let xr = round_f16_vec(x);
        let mut padded = Vec::with_capacity((padding_tot + t + extra) * ic);
        let edge = |i: usize| -> &[f32] { &xr[i * ic..(i + 1) * ic] };
        for _ in 0..padding_tot {
            match self.pad {
                Pad::Zero => padded.resize(padded.len() + ic, 0.0),
                Pad::Replicate => padded.extend_from_slice(edge(0)),
            }
        }
        padded.extend_from_slice(&xr);
        for _ in 0..extra {
            match self.pad {
                Pad::Zero => padded.resize(padded.len() + ic, 0.0),
                Pad::Replicate => padded.extend_from_slice(edge(t - 1)),
            }
        }

        let kk = ic * k;
        let mut out = Vec::with_capacity(n_frames * self.oc);
        for n0 in (0..n_frames).step_by(ENC_ROW_CHUNK) {
            let n1 = (n0 + ENC_ROW_CHUNK).min(n_frames);
            let rows = n1 - n0;
            let mut col = vec![0f32; rows * kk];
            col.par_chunks_mut(kk).enumerate().for_each(|(r, row)| {
                let base = (n0 + r) * s;
                for j in 0..k {
                    let src = &padded[(base + j) * ic..(base + j + 1) * ic];
                    for (i, v) in src.iter().enumerate() {
                        row[i * k + j] = *v;
                    }
                }
            });
            let mut y = match &self.w {
                Some(w) => matmul_nt(col, rows, kk, w)?,
                None => matmul_f16_nt(&col, rows, kk, &self.w_flat, self.oc),
            };
            if let Some(b) = &self.bias {
                add_bias_par(&mut y, self.oc, b);
            }
            out.extend_from_slice(&y);
        }
        Ok((out, n_frames))
    }
}

/// Full causal attention as ggml runs the encoder graph (`mul_mat`, `soft_max_ext` with a
/// `[t, t]` additive mask, `mul_mat`), per `attention` in `decode.rs` except for the softmax
/// row sum: ggml sums complete groups of four keys with `ggml_v_expf` (f32 horizontal add, f64
/// accumulate) and the `t % 4` leftover keys one by one with libm `expf`.
fn attention_causal(q: &[f32], k: &[f32], v: &[f32], t: usize, heads: usize, hd: usize) -> Frames {
    let d = heads * hd;
    let scale = 1.0 / (hd as f32).sqrt();
    let main = t & !3;
    let mut out = vec![0f32; t * d];
    out.par_chunks_mut(d).enumerate().for_each(|(tq, orow)| {
        let mut vcol = vec![0f32; t];
        let mut p = vec![0f32; t];
        for h in 0..heads {
            let qrow = &q[tq * d + h * hd..tq * d + (h + 1) * hd];
            p.iter_mut().for_each(|x| *x = 0.0);
            for tk in 0..=tq {
                let krow = &k[tk * d + h * hd..tk * d + (h + 1) * hd];
                p[tk] = dot_f32_ggml(qrow, krow) * scale;
            }
            let max = p[..=tq].iter().fold(f32::NEG_INFINITY, |m, s| m.max(*s));
            for (i, s) in p[..=tq].iter_mut().enumerate() {
                *s = if i < main {
                    ggml_expf(*s - max)
                } else {
                    (*s - max).exp()
                };
            }
            let mut sum = 0f64;
            for c in (0..main).step_by(4) {
                sum += f64::from((p[c] + p[c + 1]) + (p[c + 2] + p[c + 3]));
            }
            for x in &p[main..] {
                sum += f64::from(*x);
            }
            let inv = (1.0f64 / sum) as f32;
            for s in p[..=tq].iter_mut() {
                *s *= inv;
            }
            for (dd, o) in orow[h * hd..(h + 1) * hd].iter_mut().enumerate() {
                for (tk, vc) in vcol.iter_mut().enumerate() {
                    *vc = if tk <= tq {
                        v[tk * d + h * hd + dd]
                    } else {
                        0.0
                    };
                }
                *o = dot_f32_ggml(&vcol, &p);
            }
        }
    });
    out
}

/// ELU (`x > 0 ? x : expm1(x)`), in place.
fn elu_inplace(x: &mut [f32]) {
    x.par_chunks_mut(8192).for_each(|blk| {
        for v in blk {
            if *v <= 0.0 {
                *v = v.exp_m1();
            }
        }
    });
}

/// `ggml_gelu_erf`: `0.5 x (1 + erf(x / sqrt 2))` in f32.
fn gelu_erf(x: f32) -> f32 {
    // Apple's erff is correctly rounded far more often than a polynomial erff; f64 then round.
    let e = libm::erf(f64::from(x * std::f32::consts::FRAC_1_SQRT_2)) as f32;
    0.5 * x * (1.0 + e)
}

/// LayerNorm matching `ggml_compute_forward_norm_f32`: `sum`, `mean`, `v = x - mean`,
/// `sum2 += v * v`, and `1 / sqrt(sum2 / c + eps)` in f64, with `y = (f32)v * (f32)scale`.
fn layer_norm_ggml(x: &[f32], c: usize, gain: &[f32], bias: &[f32], eps: f32) -> Frames {
    let mut out = Vec::with_capacity(x.len());
    let mut diff = vec![0f32; c];
    for row in x.chunks_exact(c) {
        let mean = row.iter().map(|v| f64::from(*v)).sum::<f64>() / c as f64;
        let mut sum2 = 0f64;
        for (d, &v) in diff.iter_mut().zip(row) {
            let dv = f64::from(v) - mean;
            *d = dv as f32;
            sum2 += dv * dv;
        }
        let scale = (1.0f64 / (sum2 / c as f64 + f64::from(eps)).sqrt()) as f32;
        out.extend(
            diff.iter()
                .zip(gain.iter().zip(bias))
                .map(|(d, (g, b))| (d * scale) * g + b),
        );
    }
    out
}

#[derive(Debug)]
struct ResBlock {
    c0: EncConv,
    c1: EncConv,
}

#[derive(Debug)]
struct Stage {
    res: ResBlock,
    down: EncConv,
    in_ch: usize,
}

#[derive(Debug)]
struct EncLayer {
    ln1_w: Vec<f32>,
    ln1_b: Vec<f32>,
    q: Linear,
    k: Linear,
    v: Linear,
    o: Linear,
    attn_scale: Vec<f32>,
    ln2_w: Vec<f32>,
    ln2_b: Vec<f32>,
    fc1: Linear,
    fc2: Linear,
    mlp_scale: Vec<f32>,
}

/// One RVQ side: input projection and its codebooks.
#[derive(Debug)]
struct RvqSide {
    /// `[dim, hidden]` row-major.
    input_proj: Vec<f32>,
    /// `codebooks[l]` is `[size, dim]` row-major.
    codebooks: Vec<Vec<f32>>,
    /// `||c_e||^2` per entry.
    sqsum: Vec<Vec<f32>>,
}

/// Intermediate activations of one encode, for parity debugging (all time-first).
#[derive(Debug, Clone)]
pub struct EncodeTrace {
    /// SEANet output `[t_emb, 512]` (25 Hz).
    pub seanet: Vec<f32>,
    /// Encoder transformer output `[t_emb, 512]`.
    pub transformer: Vec<f32>,
    /// Post-downsample hidden `[t, 512]` fed to the quantizer.
    pub hidden: Vec<f32>,
    pub frames: usize,
}

/// Full codec encoder.
#[derive(Debug)]
pub struct CodecEncoder {
    cfg: CodecEncoderConfig,
    init: EncConv,
    stages: Vec<Stage>,
    last: EncConv,
    layers: Vec<EncLayer>,
    down: EncConv,
    sem: RvqSide,
    aco: RvqSide,
    dim: usize,
    size: usize,
}

impl CodecEncoder {
    /// Loads every encoder weight from the tokenizer GGUF.
    pub fn load(gguf: &GgufFile, precision: Precision) -> Result<Self> {
        let cfg = CodecConfig::from_gguf(gguf)?.encoder;
        let hid = cfg.hidden_size as usize;
        let nf = cfg.num_filters as usize;
        let ratios: Vec<usize> = cfg
            .upsampling_ratios
            .iter()
            .rev()
            .map(|r| *r as usize)
            .collect();
        if ratios.len() != SEANET_STAGES {
            return Err(Error::Config(format!(
                "encoder has {} upsampling ratios, expected {SEANET_STAGES}",
                ratios.len()
            )));
        }
        if cfg.num_attention_heads != cfg.num_key_value_heads {
            return Err(Error::Config("codec encoder expects no GQA".into()));
        }
        let kernel = cfg.kernel_size as usize;
        let rk = cfg.residual_kernel_size as usize;
        let lk = cfg.last_kernel_size as usize;
        let init = EncConv::load(
            gguf,
            "tok_enc.conv.0",
            1,
            nf,
            kernel,
            1,
            Pad::Zero,
            precision,
        )?;
        let res_py = [1usize, 4, 7, 10];
        let down_py = [3usize, 6, 9, 12];
        let mut stages = Vec::with_capacity(SEANET_STAGES);
        let mut dim = nf;
        for (i, &ratio) in ratios.iter().enumerate() {
            let half = dim / cfg.compress as usize;
            let rp = format!("tok_enc.res.{}.blk", res_py[i]);
            let res = ResBlock {
                c0: EncConv::load(
                    gguf,
                    &format!("{rp}.1"),
                    dim,
                    half,
                    rk,
                    1,
                    Pad::Zero,
                    precision,
                )?,
                c1: EncConv::load(
                    gguf,
                    &format!("{rp}.3"),
                    half,
                    dim,
                    1,
                    1,
                    Pad::Zero,
                    precision,
                )?,
            };
            let down = EncConv::load(
                gguf,
                &format!("tok_enc.conv.{}", down_py[i]),
                dim,
                dim * 2,
                2 * ratio,
                ratio,
                Pad::Zero,
                precision,
            )?;
            stages.push(Stage {
                res,
                down,
                in_ch: dim,
            });
            dim *= 2;
        }
        let last = EncConv::load(
            gguf,
            "tok_enc.conv.14",
            dim,
            hid,
            lk,
            1,
            Pad::Zero,
            precision,
        )?;
        let down = EncConv::load(
            gguf,
            "tok_enc.downsample",
            hid,
            hid,
            4,
            2,
            Pad::Replicate,
            precision,
        )?;

        let mut layers = Vec::with_capacity(cfg.num_hidden_layers as usize);
        let ff = cfg.intermediate_size as usize;
        for l in 0..cfg.num_hidden_layers as usize {
            let p = format!("tok_enc.blk.{l}");
            layers.push(EncLayer {
                ln1_w: f32_tensor(gguf, &format!("{p}.attn_norm.weight"), hid)?,
                ln1_b: f32_tensor(gguf, &format!("{p}.attn_norm.bias"), hid)?,
                q: load_linear_2d(gguf, &format!("{p}.attn_q.weight"))?,
                k: load_linear_2d(gguf, &format!("{p}.attn_k.weight"))?,
                v: load_linear_2d(gguf, &format!("{p}.attn_v.weight"))?,
                o: load_linear_2d(gguf, &format!("{p}.attn_output.weight"))?,
                attn_scale: f32_tensor(gguf, &format!("{p}.attn_scale"), hid)?,
                ln2_w: f32_tensor(gguf, &format!("{p}.ffn_norm.weight"), hid)?,
                ln2_b: f32_tensor(gguf, &format!("{p}.ffn_norm.bias"), hid)?,
                fc1: load_linear_2d(gguf, &format!("{p}.ffn_up.weight"))?,
                fc2: load_linear_2d(gguf, &format!("{p}.ffn_down.weight"))?,
                mlp_scale: f32_tensor(gguf, &format!("{p}.ffn_scale"), hid)?,
            });
        }
        let _ = ff;

        let d = cfg.vq_hidden_dim as usize;
        let size = cfg.codebook_size as usize;
        let side = |prefix: &str, n: usize| -> Result<RvqSide> {
            let input_proj = f32_tensor(gguf, &format!("{prefix}.input_proj.weight"), d * hid)?;
            let mut codebooks = Vec::with_capacity(n);
            let mut sqsum = Vec::with_capacity(n);
            for i in 0..n {
                let cb = f32_tensor(gguf, &format!("{prefix}.{i}.codebook"), size * d)?;
                sqsum.push(
                    cb.chunks_exact(d)
                        .map(|c| c.iter().fold(0f32, |s, v| v.mul_add(*v, s)))
                        .collect(),
                );
                codebooks.push(cb);
            }
            Ok(RvqSide {
                input_proj,
                codebooks,
                sqsum,
            })
        };
        let sem = side("tok_enc.vq_semantic", NUM_SEMANTIC)?;
        let aco = side("tok_enc.vq_acoustic", NUM_CODEBOOKS - NUM_SEMANTIC)?;
        Ok(Self {
            cfg,
            init,
            stages,
            last,
            layers,
            down,
            sem,
            aco,
            dim: d,
            size,
        })
    }

    /// Encoder hyperparameters read from the GGUF.
    pub fn config(&self) -> &CodecEncoderConfig {
        &self.cfg
    }

    /// Encodes 24 kHz mono audio into `len / 1920` frames of 16 codes. Trailing samples that do
    /// not fill a frame are dropped (the C++ pipeline aligns the reference the same way).
    pub fn encode(&self, audio_24k: &[f32]) -> Result<Vec<[u32; NUM_CODEBOOKS]>> {
        Ok(self.encode_traced(audio_24k)?.0)
    }

    /// [`Self::encode`] plus the intermediate activations.
    pub fn encode_traced(
        &self,
        audio_24k: &[f32],
    ) -> Result<(Vec<[u32; NUM_CODEBOOKS]>, EncodeTrace)> {
        let frames = audio_24k.len() / HOP_LENGTH;
        if frames == 0 {
            return Err(Error::Config(format!(
                "reference audio shorter than one codec frame ({HOP_LENGTH} samples)"
            )));
        }
        let audio = &audio_24k[..frames * HOP_LENGTH];
        let hid = self.cfg.hidden_size as usize;

        let (seanet, t_emb) = self.seanet(audio)?;
        let transformer = self.transformer(&seanet, t_emb)?;
        let (hidden, t) = self.down.forward(&transformer, t_emb)?;
        if t != frames {
            return Err(Error::Config(format!(
                "encoder produced {t} frames, expected {frames}"
            )));
        }
        let codes = self.quantize(&hidden, t, hid);
        Ok((
            codes,
            EncodeTrace {
                seanet,
                transformer,
                hidden,
                frames: t,
            },
        ))
    }

    /// SEANet conv stack: `[n]` samples to `[n / 960, 512]`.
    fn seanet(&self, audio: &[f32]) -> Result<(Frames, usize)> {
        self.seanet_traced(audio, None)
    }

    /// SEANet stage outputs for parity bisection: `init`, `resnet0`, `stage0`, `stage1`,
    /// `stage3` (names of the oracle's `seanet-*` dumps), all `[t, c]`.
    pub fn debug_seanet(&self, audio: &[f32]) -> Result<Vec<(&'static str, Frames)>> {
        let mut tr = Vec::new();
        self.seanet_traced(audio, Some(&mut tr))?;
        Ok(tr)
    }

    fn seanet_traced(
        &self,
        audio: &[f32],
        mut trace: Option<&mut Vec<(&'static str, Frames)>>,
    ) -> Result<(Frames, usize)> {
        let (mut h, mut t) = self.init.forward(audio, audio.len())?;
        if let Some(tr) = trace.as_deref_mut() {
            tr.push(("init", h.clone()));
        }
        for (si, st) in self.stages.iter().enumerate() {
            let mut a = h.clone();
            elu_inplace(&mut a);
            let (a, _) = st.res.c0.forward(&a, t)?;
            let mut a = a;
            elu_inplace(&mut a);
            let (a, _) = st.res.c1.forward(&a, t)?;
            h.par_iter_mut()
                .zip(a.par_iter())
                .for_each(|(s, v)| *s += v);
            if let (0, Some(tr)) = (si, trace.as_deref_mut()) {
                tr.push(("resnet0", h.clone()));
            }
            elu_inplace(&mut h);
            let (nh, nt) = st.down.forward(&h, t)?;
            debug_assert!(st.in_ch > 0);
            h = nh;
            t = nt;
            if let Some(tr) = trace.as_deref_mut() {
                match si {
                    0 => tr.push(("stage0", h.clone())),
                    1 => tr.push(("stage1", h.clone())),
                    3 => tr.push(("stage3", h.clone())),
                    _ => {}
                }
            }
        }
        elu_inplace(&mut h);
        self.last.forward(&h, t)
    }

    /// 8-layer pre-LayerNorm transformer over `[t, 512]` with full causal attention.
    fn transformer(&self, x: &[f32], t: usize) -> Result<Frames> {
        self.transformer_traced(x, t, None)
    }

    /// Per-layer taps named like the oracle's scratch dumps (`enctap-l<layer>-<op>`), for
    /// bisecting parity: `ln1 qraw qrope krope v attn o xattn fc1 gelu x`.
    pub fn debug_transformer(&self, x: &[f32], t: usize) -> Result<Vec<(String, Frames)>> {
        let mut tr = Vec::new();
        self.transformer_traced(x, t, Some(&mut tr))?;
        Ok(tr)
    }

    fn transformer_traced(
        &self,
        x: &[f32],
        t: usize,
        mut trace: Option<&mut Vec<(String, Frames)>>,
    ) -> Result<Frames> {
        let hid = self.cfg.hidden_size as usize;
        let heads = self.cfg.num_attention_heads as usize;
        let hd = self.cfg.head_dim as usize;
        let eps = self.cfg.norm_eps;
        let theta = self.cfg.rope_theta;
        let mut h = x.to_vec();
        for (li, l) in self.layers.iter().enumerate() {
            let mut tap = |name: &str, v: &[f32]| {
                if let Some(tr) = trace.as_deref_mut() {
                    tr.push((format!("enctap-l{li}-{name}"), v.to_vec()));
                }
            };
            let ln1 = layer_norm_ggml(&h, hid, &l.ln1_w, &l.ln1_b, eps);
            tap("ln1", &ln1);
            let mut q = linear(&l.q, &ln1, t)?;
            let mut k = linear(&l.k, &ln1, t)?;
            let v = linear(&l.v, &ln1, t)?;
            tap("qraw", &q);
            rope_neox(&mut q, t, heads, hd, theta);
            rope_neox(&mut k, t, heads, hd, theta);
            tap("qrope", &q);
            tap("krope", &k);
            tap("v", &v);
            let attn = attention_causal(&q, &k, &v, t, heads, hd);
            tap("attn", &attn);
            let mut o = linear(&l.o, &attn, t)?;
            tap("o", &o);
            for row in o.chunks_exact_mut(hid) {
                for (v, s) in row.iter_mut().zip(&l.attn_scale) {
                    *v *= s;
                }
            }
            for (hv, ov) in h.iter_mut().zip(&o) {
                *hv += ov;
            }
            tap("xattn", &h);
            let ln2 = layer_norm_ggml(&h, hid, &l.ln2_w, &l.ln2_b, eps);
            let mut m = linear(&l.fc1, &ln2, t)?;
            tap("fc1", &m);
            m.par_iter_mut().for_each(|v| *v = gelu_erf(*v));
            tap("gelu", &m);
            let mut m = linear(&l.fc2, &m, t)?;
            for row in m.chunks_exact_mut(hid) {
                for (v, s) in row.iter_mut().zip(&l.mlp_scale) {
                    *v *= s;
                }
            }
            for (hv, mv) in h.iter_mut().zip(&m) {
                *hv += mv;
            }
            tap("x", &h);
        }
        let _ = add_bias;
        Ok(h)
    }

    /// Split RVQ encode of `[t, hidden]` into `t` frames of 16 codes.
    fn quantize(&self, hidden: &[f32], t: usize, hid: usize) -> Vec<[u32; NUM_CODEBOOKS]> {
        let mut codes = vec![[0u32; NUM_CODEBOOKS]; t];
        let first = [(&self.sem, 0usize), (&self.aco, NUM_SEMANTIC)];
        for (side, g0) in first {
            codes.par_iter_mut().enumerate().for_each(|(n, frame)| {
                let x = &hidden[n * hid..(n + 1) * hid];
                // input_proj (`quant_encode_linear`): sequential fused accumulation.
                let mut res: Vec<f32> = side
                    .input_proj
                    .chunks_exact(hid)
                    .map(|w| x.iter().zip(w).fold(0f32, |a, (xi, wi)| xi.mul_add(*wi, a)))
                    .collect();
                for (l, (book, sq)) in side.codebooks.iter().zip(&side.sqsum).enumerate() {
                    let best = self.nearest(&res, book, sq);
                    frame[g0 + l] = best as u32;
                    let c = &book[best * self.dim..(best + 1) * self.dim];
                    for (r, cv) in res.iter_mut().zip(c) {
                        *r -= cv;
                    }
                }
            });
        }
        codes
    }

    /// `argmin_e (||c_e||^2 - 2 <r, c_e>)`, first minimum on ties.
    fn nearest(&self, r: &[f32], book: &[f32], sq: &[f32]) -> usize {
        let d = self.dim;
        let mut best = 0usize;
        let mut best_sc = f32::INFINITY;
        for (e0, (cs, ss)) in book.chunks_exact(4 * d).zip(sq.chunks_exact(4)).enumerate() {
            let mut dot = [0f32; 4];
            for (i, ri) in r.iter().enumerate() {
                for (j, dj) in dot.iter_mut().enumerate() {
                    *dj = ri.mul_add(cs[j * d + i], *dj);
                }
            }
            for j in 0..4 {
                let sc = ss[j] - 2.0 * dot[j];
                if sc < best_sc {
                    best_sc = sc;
                    best = e0 * 4 + j;
                }
            }
        }
        let _ = self.size;
        best
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn elu_is_expm1_below_zero() {
        let mut x = [1.5f32, 0.0, -1.0];
        elu_inplace(&mut x);
        assert_eq!(x[0], 1.5);
        assert_eq!(x[1], 0.0);
        assert!((x[2] - (-0.632_120_6)).abs() < 1e-6);
    }

    #[test]
    fn gelu_erf_known_values() {
        assert_eq!(gelu_erf(0.0), 0.0);
        assert!((gelu_erf(1.0) - 0.841_344_8).abs() < 1e-6);
        assert!((gelu_erf(-3.0) - (-0.004_049_7)).abs() < 1e-6);
    }

    #[test]
    fn layer_norm_ggml_matches_hand_values() {
        // x = [1, 3], mean = 2, diff = [-1, 1], var = 1, scale = 1 / sqrt(1 + 1e-5).
        let y = layer_norm_ggml(&[1.0, 3.0], 2, &[2.0, 0.5], &[0.25, -0.25], 1e-5);
        let s = (1.0f64 / (1.0f64 + f64::from(1e-5f32)).sqrt()) as f32;
        assert!((y[0] - (-s * 2.0 + 0.25)).abs() < 1e-6);
        assert!((y[1] - (s * 0.5 - 0.25)).abs() < 1e-6);
    }

    #[test]
    fn conv_shapes_follow_ceil_stride() {
        // k = 4, stride 2, replicate padding of constant input gives the constant back.
        let conv = EncConv {
            w_flat: vec![0.25; 4],
            w: Some(Tensor::from_vec(vec![0.25f32; 4], (1, 4), &Device::Cpu).unwrap()),
            bias: None,
            ic: 1,
            oc: 1,
            k: 4,
            stride: 2,
            pad: Pad::Replicate,
        };
        let (y, t) = conv.forward(&[2.0; 8], 8).unwrap();
        assert_eq!(t, 4);
        assert!(y.iter().all(|v| (*v - 2.0).abs() < 1e-6));
        let _ = Pad::Zero;
    }
}
