//! Codec decoder of the Qwen3-TTS 12 Hz tokenizer: codes -> 24 kHz mono waveform.
//!
//! 1:1 with the offline decode path of qwentts.cpp (`pipeline-codec.cpp`
//! `pipeline_codec_decode`), built from its modules:
//! - `quantizer-decode.h`: split RVQ (1 semantic + 15 acoustic codebooks),
//! - `tokenizer-transformer.h`: pre-conv (causal k=3) and the 8-layer
//!   sliding-window transformer bracketed by input/output projections,
//! - `convnext-block.h`: 2 x (causal transposed conv x2, ConvNeXt block),
//! - `dac-decoder-v2.h`: causal conv k=7, 4 x (SnakeBeta, causal transposed
//!   conv, 3 residual units), SnakeBeta, causal conv k=7 to mono,
//! - output clamp to [-1, 1] and the `wav16` writer of `audio-io.h`.
//!
//! Activations are host `f32` buffers in time-first `[T, C]` layout. Linear
//! layers go through [`crate::nn::Linear`] (ggml-exact Q8_0 path). Everything
//! else is plain f32 arithmetic in the same order as the ggml graph.

use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{DType, Device, Tensor};

use crate::config::{CodecConfig, CodecDecoderConfig};
use crate::gguf::GgufFile;
use crate::nn::Linear;
use crate::{Error, Result};

/// Samples per code frame (12.5 Hz frames at 24 kHz).
pub const HOP_LENGTH: usize = 1920;
/// Output sample rate in Hz.
pub const SAMPLE_RATE: u32 = 24_000;
/// Codebooks per frame (1 semantic + 15 acoustic).
pub const NUM_CODEBOOKS: usize = 16;

/// Dimension of the ConvNeXt depthwise kernel and of the causal pre-conv.
const CONVNEXT_KERNEL: usize = 7;
/// LayerNorm epsilon of the ConvNeXt blocks (`ggml_norm(.., 1e-6)`).
const CONVNEXT_EPS: f32 = 1e-6;
/// Denominator guard of SnakeBeta's inverse beta (`1 / (exp(beta) + 1e-9)`).
const SNAKE_BETA_EPS: f32 = 1e-9;
/// Number of upsampling blocks (each 2x) before the DAC stack.
const UPSAMPLE_BLOCKS: usize = 2;
/// Upsampling factor of each upsample block.
const UPSAMPLE_RATIO: usize = 2;
/// DAC stride of each of the four transposed-conv blocks.
const DAC_STRIDES: [usize; 4] = [8, 5, 4, 3];
/// DAC channel widths: entry width, then the width after each block.
const DAC_CHANNELS: [usize; 5] = [1536, 768, 384, 192, 96];
/// Residual-unit dilations of each DAC block.
const DAC_DILATIONS: [usize; 3] = [1, 3, 9];

/// Time-first activations `[t, c]` stored row-major.
type Frames = Vec<f32>;

/// Checks that `len` holds a `[t, c]` activation.
fn dims_check(len: usize, t: usize, c: usize) -> Result<()> {
    if t * c != len {
        return Err(Error::Config(format!(
            "activation length {len} does not match [{t}, {c}]"
        )));
    }
    Ok(())
}

/// Dot product with eight independent accumulators (vectorizes without fast-math).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let chunks_a = a.chunks_exact(8);
    let chunks_b = b.chunks_exact(8);
    let tail: f32 = chunks_a
        .remainder()
        .iter()
        .zip(chunks_b.remainder())
        .map(|(x, y)| x * y)
        .sum();
    for (ca, cb) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for ((s, x), y) in acc.iter_mut().zip(ca).zip(cb) {
            *s += x * y;
        }
    }
    (acc[0] + acc[1] + acc[2] + acc[3]) + (acc[4] + acc[5] + acc[6] + acc[7]) + tail
}

/// Loads a linear weight as a 2-D `[out, in]` matrix. The 1x1 conv projections are stored with a
/// singleton kernel axis; it is dropped and the weight kept in F32 storage then.
fn load_linear_2d(gguf: &GgufFile, name: &str) -> Result<Linear> {
    let q = gguf.load_qtensor(name, &Device::Cpu)?;
    let dims = q.shape().dims().to_vec();
    match dims.as_slice() {
        [_, _] => Ok(Linear::new(q, None)?),
        [out, inp, 1] | [out, 1, inp] => {
            let t = q.dequantize(&Device::Cpu)?.reshape((*out, *inp))?;
            let q2 = QTensor::quantize(&t, GgmlDType::F32)?;
            Ok(Linear::new(q2, None)?)
        }
        other => Err(Error::Config(format!(
            "linear '{name}' has shape {other:?}"
        ))),
    }
}

/// Loads a tensor as f32 and checks its element count.
fn f32_tensor(gguf: &GgufFile, name: &str, len: usize) -> Result<Vec<f32>> {
    let t = gguf
        .load_qtensor(name, &Device::Cpu)?
        .dequantize(&Device::Cpu)?;
    let v = t.to_dtype(DType::F32)?.flatten_all()?.to_vec1::<f32>()?;
    if v.len() != len {
        return Err(Error::Config(format!(
            "tensor '{name}' has {} elements, expected {len}",
            v.len()
        )));
    }
    Ok(v)
}

/// `y = x W^T` for a `[t, in]` activation through a [`Linear`] (bias handled by the caller).
fn linear(l: &Linear, x: &[f32], t: usize) -> Result<Frames> {
    if t == 0 || x.len() % t != 0 {
        return Err(Error::Config(format!(
            "linear input of length {} is not [{t}, _]",
            x.len()
        )));
    }
    let in_dim = x.len() / t;
    let xt = Tensor::from_vec(x.to_vec(), (t, in_dim), &Device::Cpu)?;
    Ok(l.forward(&xt)?.flatten_all()?.to_vec1::<f32>()?)
}

/// Adds a per-channel bias to `[t, c]` activations in place.
fn add_bias(x: &mut [f32], c: usize, bias: &[f32]) {
    for row in x.chunks_exact_mut(c) {
        for (v, b) in row.iter_mut().zip(bias) {
            *v += b;
        }
    }
}

/// RMSNorm over the channel axis of `[t, c]`, then the per-channel gain.
/// Same arithmetic as ggml `rms_norm` followed by `mul`.
fn rms_norm_rows(x: &[f32], c: usize, gain: &[f32], eps: f32) -> Frames {
    let mut out = Vec::with_capacity(x.len());
    for row in x.chunks_exact(c) {
        let ss: f64 = row.iter().map(|v| f64::from(v * v)).sum();
        let mean = (ss / c as f64) as f32;
        let scale = 1.0 / (mean + eps).sqrt();
        out.extend(row.iter().zip(gain).map(|(v, g)| (v * scale) * g));
    }
    out
}

/// LayerNorm over the channel axis of `[t, c]` with affine gain and bias (`ggml_norm` + mul + add).
fn layer_norm_rows(x: &[f32], c: usize, gain: &[f32], bias: &[f32], eps: f32) -> Frames {
    let mut out = Vec::with_capacity(x.len());
    for row in x.chunks_exact(c) {
        let mean = (row.iter().map(|v| f64::from(*v)).sum::<f64>() / c as f64) as f32;
        let var = (row
            .iter()
            .map(|v| {
                let d = f64::from(v - mean);
                d * d
            })
            .sum::<f64>()
            / c as f64) as f32;
        let scale = 1.0 / (var + eps).sqrt();
        out.extend(
            row.iter()
                .zip(gain.iter().zip(bias))
                .map(|(v, (g, b))| ((v - mean) * scale) * g + b),
        );
    }
    out
}

/// Exact tanh-approximated GELU, as ggml's `gelu`.
fn gelu(x: f32) -> f32 {
    const SQRT_2_OVER_PI: f32 = 0.797_884_6;
    const COEF_A: f32 = 0.044_715;
    0.5 * x * (1.0 + (SQRT_2_OVER_PI * x * (1.0 + COEF_A * x * x)).tanh())
}

/// SiLU, `x / (1 + exp(-x))`.
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

/// Causal Conv1d with stride 1: `y[t, o] = b[o] + sum_{i,j} w[o, i, j] * x[t + j*d - (k-1)*d, i]`,
/// zero outside the signal. Matches `qwen_causal_conv1d` with `s = 1`
/// (left pad `(k-1)*d`, no right pad).
///
/// `x` is `[t, ic]`, `w` is PyTorch `[oc, ic, k]` row-major, output is `[t, oc]`.
#[allow(clippy::too_many_arguments)] // mirrors the ggml op signature
pub fn causal_conv1d(
    x: &[f32],
    t: usize,
    ic: usize,
    w: &[f32],
    oc: usize,
    k: usize,
    dilation: usize,
    bias: Option<&[f32]>,
) -> Result<Frames> {
    dims_check(x.len(), t, ic)?;
    if w.len() != oc * ic * k || k == 0 || dilation == 0 {
        return Err(Error::Config(format!(
            "causal conv weight of length {} is not [{oc}, {ic}, {k}]",
            w.len()
        )));
    }
    let pad = (k - 1) * dilation;
    let kk = ic * k;
    let mut out = vec![0f32; t * oc];
    let mut col = vec![0f32; kk];
    for n in 0..t {
        for i in 0..ic {
            for j in 0..k {
                let src = n as isize + (j * dilation) as isize - pad as isize;
                col[i * k + j] = if src >= 0 && (src as usize) < t {
                    x[src as usize * ic + i]
                } else {
                    0.0
                };
            }
        }
        let row = &mut out[n * oc..(n + 1) * oc];
        for (o, y) in row.iter_mut().enumerate() {
            let wo = &w[o * kk..(o + 1) * kk];
            *y = bias.map_or(0.0, |b| b[o]) + dot(wo, &col);
        }
    }
    Ok(out)
}

/// Causal ConvTranspose1d: raw output `(t-1)*stride + k` frames, right-trimmed by
/// `trim` frames, plus bias. Matches `qwen_causal_trans_conv1d`.
///
/// `x` is `[t, ic]`, `w` is PyTorch `[ic, oc, k]` row-major, output is `[t_out, oc]`
/// with `t_out = (t-1)*stride + k - trim`.
#[allow(clippy::too_many_arguments)] // mirrors the ggml op signature
pub fn conv_transpose1d(
    x: &[f32],
    t: usize,
    ic: usize,
    w: &[f32],
    oc: usize,
    k: usize,
    stride: usize,
    trim: usize,
    bias: &[f32],
) -> Result<Frames> {
    dims_check(x.len(), t, ic)?;
    if w.len() != ic * oc * k || bias.len() != oc || t == 0 || stride == 0 || k == 0 {
        return Err(Error::Config(format!(
            "transposed conv weight of length {} is not [{ic}, {oc}, {k}]",
            w.len()
        )));
    }
    let raw = (t - 1) * stride + k;
    if trim > raw {
        return Err(Error::Config(format!(
            "trim {trim} exceeds raw length {raw}"
        )));
    }
    // Permute to [ic, k, oc] so the scatter over output channels is contiguous.
    let mut wp = vec![0f32; ic * k * oc];
    for i in 0..ic {
        for o in 0..oc {
            for j in 0..k {
                wp[(i * k + j) * oc + o] = w[(i * oc + o) * k + j];
            }
        }
    }
    let mut buf = vec![0f32; raw * oc];
    for n in 0..t {
        for i in 0..ic {
            let xv = x[n * ic + i];
            for j in 0..k {
                let dst = &mut buf[(n * stride + j) * oc..(n * stride + j + 1) * oc];
                let src = &wp[(i * k + j) * oc..(i * k + j + 1) * oc];
                for (d, s) in dst.iter_mut().zip(src) {
                    *d += xv * s;
                }
            }
        }
    }
    let keep = raw - trim;
    buf.truncate(keep * oc);
    add_bias(&mut buf, oc, bias);
    Ok(buf)
}

/// SnakeBeta activation over `[t, c]`: `y = x + sin^2(a * x) * inv_b`, per channel.
/// `a = exp(alpha)` and `inv_b = 1 / (exp(beta) + 1e-9)` (see [`SnakeParams::from_alpha_beta`]).
pub fn snake(x: &[f32], c: usize, a: &[f32], inv_b: &[f32]) -> Result<Frames> {
    if c == 0 || x.len() % c != 0 || a.len() != c || inv_b.len() != c {
        return Err(Error::Config("snake parameter width mismatch".into()));
    }
    Ok(x.chunks_exact(c)
        .flat_map(|row| {
            row.iter()
                .zip(a.iter().zip(inv_b))
                .map(|(v, (ai, bi))| {
                    let s = (ai * v).sin();
                    v + s * s * bi
                })
                .collect::<Vec<f32>>()
        })
        .collect())
}

/// Folded SnakeBeta parameters, computed once at load time.
#[derive(Debug, Clone, PartialEq)]
pub struct SnakeParams {
    pub a: Vec<f32>,
    pub inv_b: Vec<f32>,
}

impl SnakeParams {
    /// Folds the raw `alpha` and `beta` of the checkpoint: `a = exp(alpha)`, `inv_b = 1 / (exp(beta) + 1e-9)`.
    pub fn from_alpha_beta(alpha: &[f32], beta: &[f32]) -> Self {
        Self {
            a: alpha.iter().map(|v| v.exp()).collect(),
            inv_b: beta
                .iter()
                .map(|v| 1.0 / (v.exp() + SNAKE_BETA_EPS))
                .collect(),
        }
    }
}

/// Converts decoded samples to 16-bit PCM WAV bytes, byte-identical to
/// `audio_encode_wav_s16` in qwentts.cpp `src/audio-io.h`: 44-byte RIFF header
/// (PCM, mono, 24 kHz), NaN and Inf become 0, samples clamp to [-1, 1], then
/// `(int16)(x * 32767.0f)` (truncation toward zero).
pub fn to_wav16(samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    let byte_rate = SAMPLE_RATE * 2;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for &s in samples {
        let v = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let q = (v * 32767.0) as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

/// Split residual vector quantizer: codebook sums per group, then a 1x1 projection.
#[derive(Debug)]
struct Quantizer {
    codebook_size: usize,
    dim: usize,
    num_semantic: usize,
    sem_codebooks: Vec<Vec<f32>>,
    aco_codebooks: Vec<Vec<f32>>,
    sem_proj: Linear,
    aco_proj: Linear,
}

impl Quantizer {
    /// `codes` is `[t, 16]` frame-major. Returns `[t, hidden]`.
    fn decode(&self, codes: &[[u32; NUM_CODEBOOKS]], hidden: usize) -> Result<Frames> {
        let t = codes.len();
        let group = |books: &[Vec<f32>], first: usize, proj: &Linear| -> Result<Frames> {
            let mut sum = vec![0f32; t * self.dim];
            for (k, book) in books.iter().enumerate() {
                for (n, frame) in codes.iter().enumerate() {
                    let idx = frame[first + k] as usize;
                    if idx >= self.codebook_size {
                        return Err(Error::Config(format!(
                            "code {idx} out of range for codebook size {}",
                            self.codebook_size
                        )));
                    }
                    let row = &book[idx * self.dim..(idx + 1) * self.dim];
                    for (s, v) in sum[n * self.dim..(n + 1) * self.dim].iter_mut().zip(row) {
                        *s += v;
                    }
                }
            }
            linear(proj, &sum, t)
        };
        let sem = group(&self.sem_codebooks, 0, &self.sem_proj)?;
        let aco = group(&self.aco_codebooks, self.num_semantic, &self.aco_proj)?;
        if sem.len() != t * hidden || aco.len() != t * hidden {
            return Err(Error::Config("quantizer projection width mismatch".into()));
        }
        Ok(sem.iter().zip(&aco).map(|(a, b)| a + b).collect())
    }
}

/// One transformer block: pre-norm attention and SwiGLU MLP, both with LayerScale.
#[derive(Debug)]
struct TfmLayer {
    input_norm: Vec<f32>,
    q: Linear,
    k: Linear,
    v: Linear,
    o: Linear,
    attn_scale: Vec<f32>,
    post_norm: Vec<f32>,
    gate: Linear,
    up: Linear,
    down: Linear,
    mlp_scale: Vec<f32>,
}

/// Sliding-window causal transformer (`tok_dec.pre_tfm`), with input and output projections.
#[derive(Debug)]
struct Transformer {
    hidden: usize,
    latent: usize,
    heads: usize,
    head_dim: usize,
    window: usize,
    theta: f32,
    eps: f32,
    input_proj: Linear,
    input_bias: Vec<f32>,
    layers: Vec<TfmLayer>,
    norm: Vec<f32>,
    output_proj: Linear,
    output_bias: Vec<f32>,
}

/// NEOX-style rotary embedding applied in place to `[t, heads * head_dim]`, position = frame index.
fn rope_neox(x: &mut [f32], t: usize, heads: usize, head_dim: usize, theta: f32) {
    let half = head_dim / 2;
    let d = heads * head_dim;
    let freqs: Vec<f32> = (0..half)
        .map(|i| theta.powf(-((2 * i) as f32) / head_dim as f32))
        .collect();
    for n in 0..t {
        for h in 0..heads {
            let base = n * d + h * head_dim;
            for (i, f) in freqs.iter().enumerate() {
                let ang = n as f32 * f;
                let (s, c) = ang.sin_cos();
                let x0 = x[base + i];
                let x1 = x[base + i + half];
                x[base + i] = x0 * c - x1 * s;
                x[base + i + half] = x0 * s + x1 * c;
            }
        }
    }
}

/// Causal attention over a sliding window of `window` frames (keys `q - window + 1 ..= q`).
fn attention(
    q: &[f32],
    k: &[f32],
    v: &[f32],
    t: usize,
    heads: usize,
    head_dim: usize,
    window: usize,
) -> Frames {
    let d = heads * head_dim;
    let scale = 1.0 / (head_dim as f32).sqrt();
    let mut out = vec![0f32; t * d];
    for h in 0..heads {
        for tq in 0..t {
            let lo = (tq + 1).saturating_sub(window);
            let qrow = &q[tq * d + h * head_dim..tq * d + (h + 1) * head_dim];
            let mut scores: Vec<f32> = (lo..=tq)
                .map(|tk| dot(qrow, &k[tk * d + h * head_dim..tk * d + (h + 1) * head_dim]) * scale)
                .collect();
            let max = scores.iter().fold(f32::NEG_INFINITY, |m, s| m.max(*s));
            let mut sum = 0f32;
            for s in scores.iter_mut() {
                *s = (*s - max).exp();
                sum += *s;
            }
            let orow = &mut out[tq * d + h * head_dim..tq * d + (h + 1) * head_dim];
            for (idx, tk) in (lo..=tq).enumerate() {
                let p = scores[idx] / sum;
                let vrow = &v[tk * d + h * head_dim..tk * d + (h + 1) * head_dim];
                for (o, vv) in orow.iter_mut().zip(vrow) {
                    *o += p * vv;
                }
            }
        }
    }
    out
}

impl Transformer {
    fn forward(&self, x: &[f32], t: usize) -> Result<Frames> {
        let mut h = linear(&self.input_proj, x, t)?;
        add_bias(&mut h, self.hidden, &self.input_bias);
        for layer in &self.layers {
            let ln1 = rms_norm_rows(&h, self.hidden, &layer.input_norm, self.eps);
            let mut q = linear(&layer.q, &ln1, t)?;
            let mut k = linear(&layer.k, &ln1, t)?;
            let v = linear(&layer.v, &ln1, t)?;
            rope_neox(&mut q, t, self.heads, self.head_dim, self.theta);
            rope_neox(&mut k, t, self.heads, self.head_dim, self.theta);
            let attn = attention(&q, &k, &v, t, self.heads, self.head_dim, self.window);
            let mut o = linear(&layer.o, &attn, t)?;
            if o.len() != t * self.hidden {
                return Err(Error::Config("attention output width mismatch".into()));
            }
            for row in o.chunks_exact_mut(self.hidden) {
                for (v, s) in row.iter_mut().zip(&layer.attn_scale) {
                    *v *= s;
                }
            }
            for (hv, ov) in h.iter_mut().zip(&o) {
                *hv += ov;
            }

            let ln2 = rms_norm_rows(&h, self.hidden, &layer.post_norm, self.eps);
            let g = linear(&layer.gate, &ln2, t)?;
            let u = linear(&layer.up, &ln2, t)?;
            let act: Frames = g.iter().zip(&u).map(|(a, b)| silu(*a) * b).collect();
            let mut m = linear(&layer.down, &act, t)?;
            for row in m.chunks_exact_mut(self.hidden) {
                for (v, s) in row.iter_mut().zip(&layer.mlp_scale) {
                    *v *= s;
                }
            }
            for (hv, mv) in h.iter_mut().zip(&m) {
                *hv += mv;
            }
        }
        let h = rms_norm_rows(&h, self.hidden, &self.norm, self.eps);
        let mut y = linear(&self.output_proj, &h, t)?;
        add_bias(&mut y, self.latent, &self.output_bias);
        Ok(y)
    }
}

/// ConvNeXt block over `[t, c]`: depthwise causal conv k=7, LayerNorm, pw 4x MLP with GELU, LayerScale, residual.
#[derive(Debug)]
struct ConvNext {
    dw_w: Vec<f32>,
    dw_b: Vec<f32>,
    norm_w: Vec<f32>,
    norm_b: Vec<f32>,
    pw1: Linear,
    pw1_b: Vec<f32>,
    pw2: Linear,
    pw2_b: Vec<f32>,
    gamma: Vec<f32>,
}

impl ConvNext {
    fn forward(&self, x: &[f32], t: usize, c: usize) -> Result<Frames> {
        // Depthwise conv: each channel is its own 1-in 1-out conv with k=7.
        let mut y = vec![0f32; t * c];
        let pad = CONVNEXT_KERNEL - 1;
        for ch in 0..c {
            let w = &self.dw_w[ch * CONVNEXT_KERNEL..(ch + 1) * CONVNEXT_KERNEL];
            for n in 0..t {
                let mut acc = self.dw_b[ch];
                for (j, wj) in w.iter().enumerate() {
                    let src = n as isize + j as isize - pad as isize;
                    if src >= 0 {
                        acc += wj * x[src as usize * c + ch];
                    }
                }
                y[n * c + ch] = acc;
            }
        }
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

/// One DAC residual unit: snake, conv k=7 (dilated), snake, conv k=1, skip.
#[derive(Debug)]
struct ResUnit {
    act1: SnakeParams,
    conv1_w: Vec<f32>,
    conv1_b: Vec<f32>,
    act2: SnakeParams,
    conv2_w: Vec<f32>,
    conv2_b: Vec<f32>,
    dilation: usize,
}

/// One DAC upsampling block: snake, causal transposed conv, three residual units.
#[derive(Debug)]
struct DacBlock {
    snake: SnakeParams,
    tconv_w: Vec<f32>,
    tconv_b: Vec<f32>,
    in_ch: usize,
    out_ch: usize,
    stride: usize,
    res: Vec<ResUnit>,
}

/// DAC acoustic decoder.
#[derive(Debug)]
struct Dac {
    pre_w: Vec<f32>,
    pre_b: Vec<f32>,
    blocks: Vec<DacBlock>,
    snake_post: SnakeParams,
    post_w: Vec<f32>,
    post_b: Vec<f32>,
}

/// Full codec decoder: codes `[T, 16]` to `T * 1920` samples at 24 kHz.
#[derive(Debug)]
pub struct CodecDecoder {
    cfg: CodecDecoderConfig,
    quantizer: Quantizer,
    pre_conv_w: Vec<f32>,
    pre_conv_b: Vec<f32>,
    transformer: Transformer,
    upsample_tconv: Vec<(Vec<f32>, Vec<f32>)>,
    upsample_convnext: Vec<ConvNext>,
    dac: Dac,
}

/// Loads a SnakeBeta activation from `<prefix>.alpha` and `<prefix>.beta`.
fn load_snake(gguf: &GgufFile, prefix: &str, c: usize) -> Result<SnakeParams> {
    let alpha = f32_tensor(gguf, &format!("{prefix}.alpha"), c)?;
    let beta = f32_tensor(gguf, &format!("{prefix}.beta"), c)?;
    Ok(SnakeParams::from_alpha_beta(&alpha, &beta))
}

impl CodecDecoder {
    /// Loads every decoder weight from the tokenizer GGUF.
    pub fn load(gguf: &GgufFile) -> Result<Self> {
        let cfg = CodecConfig::from_gguf(gguf)?.decoder;
        let dim = cfg.codebook_dim_internal as usize;
        let book = cfg.codebook_size as usize;
        let hidden = cfg.vq_hidden_dim as usize;
        let num_q = cfg.num_quantizers as usize;
        let num_sem = cfg.num_semantic_quantizers as usize;
        let num_aco = num_q
            .checked_sub(num_sem)
            .ok_or_else(|| Error::Config("semantic quantizers exceed total".into()))?;
        if num_q != NUM_CODEBOOKS {
            return Err(Error::Config(format!(
                "codec has {num_q} codebooks, expected {NUM_CODEBOOKS}"
            )));
        }

        let quant_books = |prefix: &str, n: usize| -> Result<Vec<Vec<f32>>> {
            (0..n)
                .map(|k| f32_tensor(gguf, &format!("{prefix}.{k}.codebook"), book * dim))
                .collect()
        };
        let quantizer = Quantizer {
            codebook_size: book,
            dim,
            num_semantic: num_sem,
            sem_codebooks: quant_books("tok_dec.vq_first", num_sem)?,
            aco_codebooks: quant_books("tok_dec.vq_rest", num_aco)?,
            sem_proj: load_linear_2d(gguf, "tok_dec.vq_first.output_proj.weight")?,
            aco_proj: load_linear_2d(gguf, "tok_dec.vq_rest.output_proj.weight")?,
        };

        let hid = cfg.hidden_size as usize;
        let latent = cfg.latent_dim as usize;
        let heads = cfg.num_attention_heads as usize;
        let head_dim = cfg.head_dim as usize;
        if cfg.num_key_value_heads as usize != heads {
            return Err(Error::Config("codec transformer expects no GQA".into()));
        }
        let pre_conv_w = f32_tensor(gguf, "tok_dec.pre_conv.weight", hidden * 3 * latent)?;
        let pre_conv_b = f32_tensor(gguf, "tok_dec.pre_conv.bias", latent)?;

        let mut layers = Vec::with_capacity(cfg.num_hidden_layers as usize);
        for l in 0..cfg.num_hidden_layers as usize {
            let p = format!("tok_dec.pre_tfm.blk.{l}");
            layers.push(TfmLayer {
                input_norm: f32_tensor(gguf, &format!("{p}.attn_norm.weight"), hid)?,
                q: load_linear_2d(gguf, &format!("{p}.attn_q.weight"))?,
                k: load_linear_2d(gguf, &format!("{p}.attn_k.weight"))?,
                v: load_linear_2d(gguf, &format!("{p}.attn_v.weight"))?,
                o: load_linear_2d(gguf, &format!("{p}.attn_output.weight"))?,
                attn_scale: f32_tensor(gguf, &format!("{p}.attn_scale"), hid)?,
                post_norm: f32_tensor(gguf, &format!("{p}.ffn_norm.weight"), hid)?,
                gate: load_linear_2d(gguf, &format!("{p}.ffn_gate.weight"))?,
                up: load_linear_2d(gguf, &format!("{p}.ffn_up.weight"))?,
                down: load_linear_2d(gguf, &format!("{p}.ffn_down.weight"))?,
                mlp_scale: f32_tensor(gguf, &format!("{p}.ffn_scale"), hid)?,
            });
        }
        let transformer = Transformer {
            hidden: hid,
            latent,
            heads,
            head_dim,
            window: cfg.sliding_window as usize,
            theta: cfg.rope_theta,
            eps: cfg.rms_norm_eps,
            input_proj: load_linear_2d(gguf, "tok_dec.pre_tfm.input_proj.weight")?,
            input_bias: f32_tensor(gguf, "tok_dec.pre_tfm.input_proj.bias", hid)?,
            layers,
            norm: f32_tensor(gguf, "tok_dec.pre_tfm.norm.weight", hid)?,
            output_proj: load_linear_2d(gguf, "tok_dec.pre_tfm.output_proj.weight")?,
            output_bias: f32_tensor(gguf, "tok_dec.pre_tfm.output_proj.bias", latent)?,
        };

        let mut upsample_tconv = Vec::with_capacity(UPSAMPLE_BLOCKS);
        let mut upsample_convnext = Vec::with_capacity(UPSAMPLE_BLOCKS);
        for i in 0..UPSAMPLE_BLOCKS {
            let p = format!("tok_dec.upsample.{i}");
            upsample_tconv.push((
                f32_tensor(
                    gguf,
                    &format!("{p}.conv.weight"),
                    latent * latent * UPSAMPLE_RATIO,
                )?,
                f32_tensor(gguf, &format!("{p}.conv.bias"), latent)?,
            ));
            upsample_convnext.push(ConvNext {
                dw_w: f32_tensor(
                    gguf,
                    &format!("{p}.dwconv.weight"),
                    latent * CONVNEXT_KERNEL,
                )?,
                dw_b: f32_tensor(gguf, &format!("{p}.dwconv.bias"), latent)?,
                norm_w: f32_tensor(gguf, &format!("{p}.norm.weight"), latent)?,
                norm_b: f32_tensor(gguf, &format!("{p}.norm.bias"), latent)?,
                pw1: load_linear_2d(gguf, &format!("{p}.pwconv1.weight"))?,
                pw1_b: f32_tensor(gguf, &format!("{p}.pwconv1.bias"), 4 * latent)?,
                pw2: load_linear_2d(gguf, &format!("{p}.pwconv2.weight"))?,
                pw2_b: f32_tensor(gguf, &format!("{p}.pwconv2.bias"), latent)?,
                gamma: f32_tensor(gguf, &format!("{p}.gamma"), latent)?,
            });
        }

        let ch = DAC_CHANNELS;
        let dac_pre_w = f32_tensor(
            gguf,
            "tok_dec.dec.0.conv.weight",
            ch[0] * latent * CONVNEXT_KERNEL,
        )?;
        let dac_pre_b = f32_tensor(gguf, "tok_dec.dec.0.conv.bias", ch[0])?;
        let mut blocks = Vec::with_capacity(DAC_STRIDES.len());
        for (i, &stride) in DAC_STRIDES.iter().enumerate() {
            let in_ch = ch[i];
            let out_ch = ch[i + 1];
            let p = format!("tok_dec.dec.{}", i + 1);
            let kernel = 2 * stride;
            let mut res = Vec::with_capacity(DAC_DILATIONS.len());
            for (r, &dilation) in DAC_DILATIONS.iter().enumerate() {
                let rp = format!("{p}.res.{r}");
                res.push(ResUnit {
                    act1: load_snake(gguf, &format!("{rp}.act1"), out_ch)?,
                    conv1_w: f32_tensor(
                        gguf,
                        &format!("{rp}.conv1.weight"),
                        out_ch * out_ch * CONVNEXT_KERNEL,
                    )?,
                    conv1_b: f32_tensor(gguf, &format!("{rp}.conv1.bias"), out_ch)?,
                    act2: load_snake(gguf, &format!("{rp}.act2"), out_ch)?,
                    conv2_w: f32_tensor(gguf, &format!("{rp}.conv2.weight"), out_ch * out_ch)?,
                    conv2_b: f32_tensor(gguf, &format!("{rp}.conv2.bias"), out_ch)?,
                    dilation,
                });
            }
            blocks.push(DacBlock {
                snake: load_snake(gguf, &format!("{p}.snake"), in_ch)?,
                tconv_w: f32_tensor(gguf, &format!("{p}.conv_t.weight"), in_ch * out_ch * kernel)?,
                tconv_b: f32_tensor(gguf, &format!("{p}.conv_t.bias"), out_ch)?,
                in_ch,
                out_ch,
                stride,
                res,
            });
        }
        let dac = Dac {
            pre_w: dac_pre_w,
            pre_b: dac_pre_b,
            blocks,
            snake_post: load_snake(gguf, "tok_dec.dec.5.snake", ch[4])?,
            post_w: f32_tensor(gguf, "tok_dec.dec.6.conv.weight", ch[4] * CONVNEXT_KERNEL)?,
            post_b: f32_tensor(gguf, "tok_dec.dec.6.conv.bias", 1)?,
        };

        Ok(Self {
            cfg,
            quantizer,
            pre_conv_w,
            pre_conv_b,
            transformer,
            upsample_tconv,
            upsample_convnext,
            dac,
        })
    }

    /// Decoder hyperparameters read from the GGUF.
    pub fn config(&self) -> &CodecDecoderConfig {
        &self.cfg
    }

    /// Decodes `codes` (frame-major, `T` rows of 16 codebook ids) to `T * 1920` samples in [-1, 1].
    pub fn decode(&self, codes: &[[u32; NUM_CODEBOOKS]]) -> Result<Vec<f32>> {
        let t0 = codes.len();
        if t0 == 0 {
            return Err(Error::Config("cannot decode zero frames".into()));
        }
        let hidden = self.cfg.vq_hidden_dim as usize;
        let latent = self.cfg.latent_dim as usize;

        // RVQ -> pre-conv (causal k=3, hidden -> latent) -> transformer.
        let q = self.quantizer.decode(codes, hidden)?;
        let mut h = causal_conv1d(
            &q,
            t0,
            hidden,
            &self.pre_conv_w,
            latent,
            3,
            1,
            Some(&self.pre_conv_b),
        )?;
        h = self.transformer.forward(&h, t0)?;
        let mut t = t0;

        // Upsampling: 2 x (causal transposed conv k=2 s=2, ConvNeXt).
        for (i, (w, b)) in self.upsample_tconv.iter().enumerate() {
            h = conv_transpose1d(
                &h,
                t,
                latent,
                w,
                latent,
                UPSAMPLE_RATIO,
                UPSAMPLE_RATIO,
                0,
                b,
            )?;
            t *= UPSAMPLE_RATIO;
            h = self.upsample_convnext[i].forward(&h, t, latent)?;
        }

        // DAC decoder.
        let dac = &self.dac;
        let ch = DAC_CHANNELS;
        h = causal_conv1d(
            &h,
            t,
            latent,
            &dac.pre_w,
            ch[0],
            CONVNEXT_KERNEL,
            1,
            Some(&dac.pre_b),
        )?;
        for blk in &dac.blocks {
            h = snake(&h, blk.in_ch, &blk.snake.a, &blk.snake.inv_b)?;
            let kernel = 2 * blk.stride;
            let trim = kernel - blk.stride;
            h = conv_transpose1d(
                &h,
                t,
                blk.in_ch,
                &blk.tconv_w,
                blk.out_ch,
                kernel,
                blk.stride,
                trim,
                &blk.tconv_b,
            )?;
            t *= blk.stride;
            for ru in &blk.res {
                let c = blk.out_ch;
                let skip = h.clone();
                let a = snake(&h, c, &ru.act1.a, &ru.act1.inv_b)?;
                let a = causal_conv1d(
                    &a,
                    t,
                    c,
                    &ru.conv1_w,
                    c,
                    CONVNEXT_KERNEL,
                    ru.dilation,
                    Some(&ru.conv1_b),
                )?;
                let a = snake(&a, c, &ru.act2.a, &ru.act2.inv_b)?;
                let a = causal_conv1d(&a, t, c, &ru.conv2_w, c, 1, 1, Some(&ru.conv2_b))?;
                h = skip.iter().zip(&a).map(|(s, v)| s + v).collect();
            }
        }
        let c_last = ch[4];
        h = snake(&h, c_last, &dac.snake_post.a, &dac.snake_post.inv_b)?;
        h = causal_conv1d(
            &h,
            t,
            c_last,
            &dac.post_w,
            1,
            CONVNEXT_KERNEL,
            1,
            Some(&dac.post_b),
        )?;

        if h.len() != t0 * HOP_LENGTH {
            return Err(Error::Config(format!(
                "decoder produced {} samples, expected {}",
                h.len(),
                t0 * HOP_LENGTH
            )));
        }
        Ok(h.into_iter().map(|v| v.clamp(-1.0, 1.0)).collect())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn snake_matches_hand_value() {
        // x = 0.5, a = 2, inv_b = 1: 0.5 + sin(1)^2.
        let y = snake(&[0.5], 1, &[2.0], &[1.0]).unwrap();
        let expect = 0.5 + 1f32.sin() * 1f32.sin();
        assert!((y[0] - expect).abs() < 1e-6);
    }

    #[test]
    fn wav16_header_and_rounding() {
        let w = to_wav16(&[1.0, -1.0, 0.0, 2.0, f32::NAN]);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(w.len(), 44 + 10);
        let s: Vec<i16> = w[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(s, vec![32767, -32767, 0, 32767, 0]);
    }
}
