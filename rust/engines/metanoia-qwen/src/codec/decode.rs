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

use std::sync::OnceLock;

use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::{DType, Device, Tensor};
use rayon::prelude::*;

use super::exact::{dot_generic_f32, matmul_f16_nt, matmul_f32_nt};
use crate::config::{CodecConfig, CodecDecoderConfig};
use crate::gguf::GgufFile;
use crate::nn::{f16_to_f32, f32_to_f16, ggml_expf, quantize_rows_q8_0, Linear};
use crate::{Error, Result};

mod stream;
pub use stream::DecoderStream;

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
/// Default buffered-decode chunk: 24 s at 12.5 frames/s.
const DEFAULT_CHUNK_FRAMES: usize = 300;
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
pub(super) type Frames = Vec<f32>;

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
pub(super) fn load_linear_2d(gguf: &GgufFile, name: &str) -> Result<Linear> {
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
pub(super) fn f32_tensor(gguf: &GgufFile, name: &str, len: usize) -> Result<Vec<f32>> {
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
pub(super) fn linear(l: &Linear, x: &[f32], t: usize) -> Result<Frames> {
    l.forward_slice(x, t)
}

/// Adds a per-channel bias to `[t, c]` activations in place.
pub(super) fn add_bias(x: &mut [f32], c: usize, bias: &[f32]) {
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
pub(super) fn layer_norm_rows(x: &[f32], c: usize, gain: &[f32], bias: &[f32], eps: f32) -> Frames {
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

/// Rounds an f32 to the nearest f16 (ties to even) and back, as the hardware `__fp16` cast.
#[inline(always)]
pub(super) fn round_f16(x: f32) -> f32 {
    let b = x.to_bits();
    let abs = b & 0x7fff_ffff;
    if (0x3880_0000..0x4780_0000).contains(&abs) {
        let r = (b + 0x0fff + ((b >> 13) & 1)) & !0x1fff;
        f32::from_bits(r)
    } else if abs == 0 {
        x
    } else {
        f16_to_f32(f32_to_f16(x))
    }
}

/// Precomputed 64K-entry `GGML_GELU_FP16` table, indexed by fp16 bit pattern.
fn gelu_f16_table() -> &'static [f32; 65536] {
    static TABLE: OnceLock<Box<[f32; 65536]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        const SQRT_2_OVER_PI: f32 = 0.797_884_6;
        const COEF_A: f32 = 0.044_715;
        let mut t = vec![0f32; 65536];
        for (bits, slot) in t.iter_mut().enumerate() {
            let v = f16_to_f32(bits as u16);
            *slot =
                round_f16(0.5 * v * (1.0 + (SQRT_2_OVER_PI * v * (1.0 + COEF_A * v * v)).tanh()));
        }
        // Safe: length is 65536.
        t.into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| unreachable!())
    })
}

/// GELU as ggml's CPU backend evaluates it (`GGML_GELU_FP16`): the input is rounded to f16,
/// the tanh-approximated GELU of that value is rounded to f16 again (a 64K-entry table),
/// saturating to 0 below -10 and to `x` above 10.
#[inline]
fn gelu(x: f32) -> f32 {
    if x <= -10.0 {
        return 0.0;
    }
    if x >= 10.0 {
        return x;
    }
    gelu_f16_table()[usize::from(f32_to_f16(x))]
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

/// Rows processed per GEMM call (bounds the im2col scratch).
const ROW_CHUNK: usize = 4096;

/// Rounds every element to f16 precision (ggml's `im2col` writes F16 activations).
pub(super) fn round_f16_vec(x: &[f32]) -> Vec<f32> {
    if x.len() < 8192 {
        x.iter().map(|&v| round_f16(v)).collect()
    } else {
        x.par_iter().map(|&v| round_f16(v)).collect()
    }
}

/// `a [m, k] x w^T` with `w` stored `[n, k]`; returns `[m, n]` row-major (candle gemm, threaded).
pub(super) fn matmul_nt(a: Vec<f32>, m: usize, k: usize, w: &Tensor) -> Result<Frames> {
    let at = Tensor::from_vec(a, (m, k), &Device::Cpu)?;
    let y = at.matmul(&w.t()?)?;
    Ok(y.flatten_all()?.to_vec1::<f32>()?)
}

/// `a [m, k] x w^T` borrowing `a` without an extra `Vec` clone.
pub(super) fn matmul_nt_slice(a: &[f32], m: usize, k: usize, w: &Tensor) -> Result<Frames> {
    let at = Tensor::from_slice(a, (m, k), &Device::Cpu)?;
    let y = at.matmul(&w.t()?)?;
    Ok(y.flatten_all()?.to_vec1::<f32>()?)
}

/// Adds a per-channel bias in parallel.
pub(super) fn add_bias_par(x: &mut [f32], c: usize, bias: &[f32]) {
    let rows = (8192 / c).max(1);
    x.par_chunks_mut(c * rows)
        .for_each(|blk| add_bias(blk, c, bias));
}

/// Causal Conv1d (stride 1) as ggml runs it: F16 weights and F16 im2col activations,
/// f32 accumulation (GEMM over `[k * ic]`), bias added afterwards.
#[derive(Debug)]
struct ConvF16 {
    /// `[oc, k * ic]`, tap-major within a row, F16-rounded.
    w: Tensor,
    /// Channel-major host copy of the weights, kept only for the bit-exact path.
    w_flat: Option<Vec<f32>>,
    bias: Vec<f32>,
    ic: usize,
    oc: usize,
    k: usize,
    dilation: usize,
}

impl ConvF16 {
    /// `w` is PyTorch `[oc, ic, k]`.
    fn new(
        w: &[f32],
        oc: usize,
        ic: usize,
        k: usize,
        dilation: usize,
        bias: Vec<f32>,
        exact: bool,
    ) -> Result<Self> {
        if w.len() != oc * ic * k || bias.len() != oc {
            return Err(Error::Config(format!(
                "conv weight of length {} is not [{oc}, {ic}, {k}]",
                w.len()
            )));
        }
        let mut p = vec![0f32; oc * k * ic];
        for o in 0..oc {
            for i in 0..ic {
                for j in 0..k {
                    p[(o * k + j) * ic + i] = round_f16(w[(o * ic + i) * k + j]);
                }
            }
        }
        Ok(Self {
            w: Tensor::from_vec(p.clone(), (oc, k * ic), &Device::Cpu)?,
            // ggml's im2col row order is channel-major (`ic * k + tap`): PyTorch's own layout.
            w_flat: exact.then(|| w.iter().map(|v| round_f16(*v)).collect()),
            bias,
            ic,
            oc,
            k,
            dilation,
        })
    }

    fn forward(&self, x: &[f32], t: usize) -> Result<Frames> {
        dims_check(x.len(), t, self.ic)?;
        let (ic, k, d) = (self.ic, self.k, self.dilation);
        let pad = (k - 1) * d;
        // Only pay for software f16 activation rounding on the bit-exact parity path.
        let xr_owned;
        let xr: &[f32] = if self.w_flat.is_some() {
            xr_owned = round_f16_vec(x);
            &xr_owned
        } else {
            x
        };
        let mut out = Vec::with_capacity(t * self.oc);
        // The bit-exact path depends on the whole product's row count: one chunk.
        let chunk = if self.w_flat.is_some() { t } else { ROW_CHUNK };
        for n0 in (0..t).step_by(chunk) {
            let n1 = (n0 + chunk).min(t);
            let rows = n1 - n0;
            let mut y = match &self.w_flat {
                Some(wf) => {
                    let mut col = vec![0f32; rows * k * ic];
                    col.par_chunks_mut(k * ic).enumerate().for_each(|(r, row)| {
                        let n = n0 + r;
                        for j in 0..k {
                            let src = n + j * d;
                            if src >= pad {
                                let s = src - pad;
                                for i in 0..ic {
                                    row[i * k + j] = xr[s * ic + i];
                                }
                            }
                        }
                    });
                    matmul_f16_nt(&col, rows, k * ic, wf, self.oc)
                }
                None if k == 1 => matmul_nt_slice(&xr[n0 * ic..n1 * ic], rows, ic, &self.w)?,
                None => {
                    let mut col = vec![0f32; rows * k * ic];
                    col.par_chunks_mut(k * ic).enumerate().for_each(|(r, row)| {
                        let n = n0 + r;
                        for j in 0..k {
                            let src = n + j * d;
                            if src >= pad {
                                let s = src - pad;
                                row[j * ic..(j + 1) * ic]
                                    .copy_from_slice(&xr[s * ic..(s + 1) * ic]);
                            }
                        }
                    });
                    matmul_nt(col, rows, k * ic, &self.w)?
                }
            };
            add_bias_par(&mut y, self.oc, &self.bias);
            if n0 == 0 && n1 == t {
                return Ok(y);
            }
            out.extend_from_slice(&y);
        }
        Ok(out)
    }
}

/// Causal ConvTranspose1d as ggml runs it: f32 GEMM into `[k * oc]` columns, col2im
/// overlap-add, right trim, then bias.
#[derive(Debug)]
struct TConv {
    /// `[k * oc, ic]`, row `j * oc + o`.
    w: Tensor,
    /// Host copy of `w`, kept only for the bit-exact path.
    w_flat: Option<Vec<f32>>,
    bias: Vec<f32>,
    ic: usize,
    oc: usize,
    k: usize,
    stride: usize,
    trim: usize,
}

impl TConv {
    /// `w` is PyTorch `[ic, oc, k]`.
    #[allow(clippy::too_many_arguments)]
    fn new(
        w: &[f32],
        ic: usize,
        oc: usize,
        k: usize,
        stride: usize,
        trim: usize,
        bias: Vec<f32>,
        exact: bool,
    ) -> Result<Self> {
        if w.len() != ic * oc * k || bias.len() != oc || stride == 0 || k < stride || trim > k {
            return Err(Error::Config(format!(
                "transposed conv weight of length {} is not [{ic}, {oc}, {k}]",
                w.len()
            )));
        }
        let mut p = vec![0f32; k * oc * ic];
        for i in 0..ic {
            for o in 0..oc {
                for j in 0..k {
                    p[(j * oc + o) * ic + i] = w[(i * oc + o) * k + j];
                }
            }
        }
        Ok(Self {
            w: Tensor::from_vec(p.clone(), (k * oc, ic), &Device::Cpu)?,
            w_flat: exact.then_some(p),
            bias,
            ic,
            oc,
            k,
            stride,
            trim,
        })
    }

    fn forward(&self, x: &[f32], t: usize) -> Result<Frames> {
        dims_check(x.len(), t, self.ic)?;
        let (ic, oc, k, stride) = (self.ic, self.oc, self.k, self.stride);
        let keep = (t - 1) * stride + k - self.trim;
        let mut out = vec![0f32; keep * oc];
        let frames = if self.w_flat.is_some() {
            t
        } else {
            (ROW_CHUNK / 2).max(1)
        };
        for n0 in (0..t).step_by(frames) {
            let n1 = (n0 + frames).min(t);
            let col = match &self.w_flat {
                Some(wf) => matmul_f32_nt(&x[n0 * ic..n1 * ic], n1 - n0, ic, wf, k * oc),
                None => matmul_nt_slice(&x[n0 * ic..n1 * ic], n1 - n0, ic, &self.w)?,
            };
            let r0 = n0 * stride;
            let r1 = keep.min((n1 - 1) * stride + k);
            if r0 >= r1 {
                continue;
            }
            out[r0 * oc..r1 * oc]
                .par_chunks_mut(oc)
                .enumerate()
                .for_each(|(idx, row)| {
                    let r = r0 + idx;
                    let nmax = (r / stride).min(n1 - 1);
                    let nmin = if r >= k { (r - k) / stride + 1 } else { 0 }.max(n0);
                    for n in nmin..=nmax {
                        let j = r - n * stride;
                        let base = (n - n0) * k * oc + j * oc;
                        for (d, s) in row.iter_mut().zip(&col[base..base + oc]) {
                            *d += s;
                        }
                    }
                });
        }
        add_bias_par(&mut out, oc, &self.bias);
        Ok(out)
    }
}

/// SnakeBeta in place, parallel over rows. Uses 4-wide NEON vectorized `sin` on ARM64
/// (eliminating tens of millions of scalar `libm::sinf` calls per clip).
fn snake_inplace(x: &mut [f32], c: usize, p: &SnakeParams) {
    let rows = (8192 / c).max(1);
    x.par_chunks_mut(c * rows).for_each(|blk| {
        for row in blk.chunks_exact_mut(c) {
            snake_row(row, &p.a, &p.inv_b);
        }
    });
}

#[inline]
fn snake_row(row: &mut [f32], a: &[f32], inv_b: &[f32]) {
    #[cfg(target_arch = "aarch64")]
    {
        snake_row_neon(row, a, inv_b);
    }
    #[cfg(not(target_arch = "aarch64"))]
    for (v, (ai, bi)) in row.iter_mut().zip(a.iter().zip(inv_b)) {
        let s = (ai * *v).sin();
        *v += s * s * bi;
    }
}

/// 4-wide ARM64 NEON SnakeBeta: `v += sin^2(a * v) * inv_b`.
/// Range-reduces `u = a * v` by `pi` (`k = vrndnq_f32(u / pi)`, `r = u - k * pi`,
/// `sin(u)^2 = sin(r)^2` so sign of `k` cancels out completely!), then evaluates
/// the degree-9 Taylor/minimax polynomial on `[-pi/2, pi/2]` (max abs error < 2e-7).
#[cfg(target_arch = "aarch64")]
#[allow(unsafe_code)]
#[inline]
fn snake_row_neon(row: &mut [f32], a: &[f32], inv_b: &[f32]) {
    use std::arch::aarch64::{vdupq_n_f32, vfmaq_f32, vld1q_f32, vmulq_f32, vrndnq_f32, vst1q_f32};
    let n = row.len().min(a.len()).min(inv_b.len());
    let np = n & !3;
    // SAFETY: `np <= n <= min(row.len(), a.len(), inv_b.len())`, so 4-float loads/stores are in bounds.
    unsafe {
        let inv_pi = vdupq_n_f32(std::f32::consts::FRAC_1_PI);
        // Cody-Waite split of -pi into high + low parts for accurate range reduction.
        let neg_pi_hi = vdupq_n_f32(-3.141_601_6_f32);
        let neg_pi_lo = vdupq_n_f32(8.908_91e-6_f32);
        let c1 = vdupq_n_f32(1.0_f32);
        let c3 = vdupq_n_f32(-0.166_666_67_f32);
        let c5 = vdupq_n_f32(0.008_333_334_f32);
        let c7 = vdupq_n_f32(-0.000_198_412_7_f32);
        let c9 = vdupq_n_f32(2.755_732e-6_f32);

        let rp = row.as_mut_ptr();
        let ap = a.as_ptr();
        let bp = inv_b.as_ptr();
        let mut i = 0;
        while i < np {
            let v = vld1q_f32(rp.add(i));
            let va = vld1q_f32(ap.add(i));
            let vb = vld1q_f32(bp.add(i));
            let u = vmulq_f32(va, v);
            let k = vrndnq_f32(vmulq_f32(u, inv_pi));
            let r = vfmaq_f32(vfmaq_f32(u, k, neg_pi_hi), k, neg_pi_lo);
            let r2 = vmulq_f32(r, r);
            // Horner: sin(r) = r * (1 + r2 * (c3 + r2 * (c5 + r2 * (c7 + r2 * c9))))
            let p = vfmaq_f32(c7, r2, c9);
            let p = vfmaq_f32(c5, r2, p);
            let p = vfmaq_f32(c3, r2, p);
            let p = vfmaq_f32(c1, r2, p);
            let s = vmulq_f32(r, p);
            let s2 = vmulq_f32(s, s);
            let y = vfmaq_f32(v, s2, vb);
            vst1q_f32(rp.add(i), y);
            i += 4;
        }
        for k in np..n {
            let v = *rp.add(k);
            let s = (*ap.add(k) * v).sin();
            *rp.add(k) = v + s * s * *bp.add(k);
        }
    }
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
    /// `[hidden, dim]` projection weights (F32 in the GGUF).
    sem_proj: Vec<f32>,
    aco_proj: Vec<f32>,
}

impl Quantizer {
    /// `codes` is `[t, 16]` frame-major. Returns `[t, hidden]`.
    fn decode(&self, codes: &[[u32; NUM_CODEBOOKS]], hidden: usize) -> Result<Frames> {
        let t = codes.len();
        let group = |books: &[Vec<f32>], first: usize, proj: &[f32]| -> Result<Frames> {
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
            Ok(matmul_f32_nt(&sum, t, self.dim, proj, hidden))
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

/// NEOX rotary embedding applied in place to `[t, heads * head_dim]`, position = frame index.
/// Same arithmetic as ggml `rope_cache_init` + `rotate_pairs`: the angle of pair `i` is the
/// running f32 product `pos * theta_scale^i`, `cosf`/`sinf` of it, fused rotation.
pub(super) fn rope_neox(x: &mut [f32], t: usize, heads: usize, head_dim: usize, theta: f32) {
    let half = head_dim / 2;
    let d = heads * head_dim;
    let theta_scale = theta.powf(-2.0 / head_dim as f32);
    for n in 0..t {
        let mut ang = n as f32;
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

/// Causal attention over a sliding window of `window` frames (keys `q - window + 1 ..= q`),
/// with ggml's accumulation order. Scores are `mul_mat(K, Q)` over `head_dim` and the value
/// sum is `mul_mat(V^T, softmax)` over all `t` keys, each a `ggml_vec_dot_f32`. The softmax
/// follows `ggml_soft_max_ext`
/// (`ggml_v_expf`, four-wide chunked f64 sum, multiply by the reciprocal).
pub(super) fn attention(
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
    out.par_chunks_mut(d).enumerate().for_each(|(tq, orow)| {
        let lo = (tq + 1).saturating_sub(window);
        let mut vcol = vec![0f32; t];
        let mut p = vec![0f32; t];
        for h in 0..heads {
            let qrow = &q[tq * d + h * head_dim..tq * d + (h + 1) * head_dim];
            p.iter_mut().for_each(|x| *x = 0.0);
            for tk in lo..=tq {
                let krow = &k[tk * d + h * head_dim..tk * d + (h + 1) * head_dim];
                p[tk] = dot_generic_f32(qrow, krow) * scale;
            }
            let max = p[lo..=tq].iter().fold(f32::NEG_INFINITY, |m, s| m.max(*s));
            for s in p[lo..=tq].iter_mut() {
                *s = ggml_expf(*s - max);
            }
            let mut sum = 0f64;
            for c in (0..=tq).step_by(4) {
                let at = |i: usize| if i >= lo && i <= tq { p[i] } else { 0.0 };
                sum += f64::from((at(c) + at(c + 1)) + (at(c + 2) + at(c + 3)));
            }
            let inv = (1.0f64 / sum) as f32;
            for s in p[lo..=tq].iter_mut() {
                *s *= inv;
            }
            for (dd, o) in orow[h * head_dim..(h + 1) * head_dim]
                .iter_mut()
                .enumerate()
            {
                for (tk, vc) in vcol.iter_mut().enumerate() {
                    *vc = if tk >= lo && tk <= tq {
                        v[tk * d + h * head_dim + dd]
                    } else {
                        0.0
                    };
                }
                // Masked keys carry probability 0 and add nothing; zero-fill keeps lane order.
                let pr: &[f32] = &p;
                *o = dot_generic_f32(&vcol, pr);
            }
        }
    });
    out
}

impl Transformer {
    fn forward(&self, x: &[f32], t: usize) -> Result<Frames> {
        self.forward_traced(x, t, None)
    }

    /// Forward pass; when `trace` is set, the input projection and every layer output are pushed.
    fn forward_traced(
        &self,
        x: &[f32],
        t: usize,
        mut trace: Option<&mut Vec<Frames>>,
    ) -> Result<Frames> {
        let mut h = linear(&self.input_proj, x, t)?;
        add_bias(&mut h, self.hidden, &self.input_bias);
        if let Some(tr) = trace.as_deref_mut() {
            tr.push(h.clone());
        }
        for layer in &self.layers {
            let ln1 = rms_norm_rows(&h, self.hidden, &layer.input_norm, self.eps);
            let (mut q, mut k, v) =
                if layer.q.is_cpu_q8() && layer.k.is_cpu_q8() && layer.v.is_cpu_q8() {
                    let xq = quantize_rows_q8_0(&ln1, self.hidden)?;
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
            let (g, u) = if layer.gate.is_cpu_q8() && layer.up.is_cpu_q8() {
                let xq = quantize_rows_q8_0(&ln2, self.hidden)?;
                (
                    layer.gate.forward_q8_slice(&xq, &ln2, t)?,
                    layer.up.forward_q8_slice(&xq, &ln2, t)?,
                )
            } else {
                (linear(&layer.gate, &ln2, t)?, linear(&layer.up, &ln2, t)?)
            };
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
            if let Some(tr) = trace.as_deref_mut() {
                tr.push(h.clone());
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
        self.forward_traced(x, t, c, None)
    }

    fn forward_traced(
        &self,
        x: &[f32],
        t: usize,
        c: usize,
        mut trace: Option<&mut Vec<Frames>>,
    ) -> Result<Frames> {
        let mut tap = |v: &[f32]| {
            if let Some(tr) = trace.as_deref_mut() {
                tr.push(v.to_vec());
            }
        };
        // Depthwise conv (ggml: F16 weights, F16 im2col activations, f32 accumulation).
        let xr = round_f16_vec(x);
        let mut y = vec![0f32; t * c];
        let pad = CONVNEXT_KERNEL - 1;
        y.par_chunks_mut(c).enumerate().for_each(|(n, row)| {
            for (ch, yv) in row.iter_mut().enumerate() {
                let w = &self.dw_w[ch * CONVNEXT_KERNEL..(ch + 1) * CONVNEXT_KERNEL];
                // ggml sums the seven f32 products in f64 (`ggml_vec_dot_f16` leftovers).
                let mut acc = 0f64;
                for (j, wj) in w.iter().enumerate() {
                    if n + j >= pad {
                        acc += f64::from(wj * xr[(n + j - pad) * c + ch]);
                    }
                }
                *yv = acc as f32 + self.dw_b[ch];
            }
        });
        tap(&y);
        let y = layer_norm_rows(&y, c, &self.norm_w, &self.norm_b, CONVNEXT_EPS);
        tap(&y);
        let mut y = linear(&self.pw1, &y, t)?;
        add_bias(&mut y, self.pw1_b.len(), &self.pw1_b);
        tap(&y);
        for v in y.iter_mut() {
            *v = gelu(*v);
        }
        tap(&y);
        let mut y = linear(&self.pw2, &y, t)?;
        add_bias(&mut y, c, &self.pw2_b);
        tap(&y);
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
    conv1: ConvF16,
    act2: SnakeParams,
    conv2: ConvF16,
}

/// One DAC upsampling block: snake, causal transposed conv, three residual units.
#[derive(Debug)]
struct DacBlock {
    snake: SnakeParams,
    tconv: TConv,
    in_ch: usize,
    out_ch: usize,
    res: Vec<ResUnit>,
}

/// DAC acoustic decoder.
#[derive(Debug)]
struct Dac {
    pre: ConvF16,
    blocks: Vec<DacBlock>,
    snake_post: SnakeParams,
    post: ConvF16,
}

/// Full codec decoder: codes `[T, 16]` to `T * 1920` samples at 24 kHz.
#[derive(Debug)]
pub struct CodecDecoder {
    cfg: CodecDecoderConfig,
    quantizer: Quantizer,
    pre_conv: ConvF16,
    transformer: Transformer,
    upsample_tconv: Vec<TConv>,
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
            sem_proj: f32_tensor(gguf, "tok_dec.vq_first.output_proj.weight", hidden * dim)?,
            aco_proj: f32_tensor(gguf, "tok_dec.vq_rest.output_proj.weight", hidden * dim)?,
        };

        let hid = cfg.hidden_size as usize;
        let latent = cfg.latent_dim as usize;
        let heads = cfg.num_attention_heads as usize;
        let head_dim = cfg.head_dim as usize;
        if cfg.num_key_value_heads as usize != heads {
            return Err(Error::Config("codec transformer expects no GQA".into()));
        }
        let pre_conv = ConvF16::new(
            &f32_tensor(gguf, "tok_dec.pre_conv.weight", hidden * 3 * latent)?,
            latent,
            hidden,
            3,
            1,
            f32_tensor(gguf, "tok_dec.pre_conv.bias", latent)?,
            true,
        )?;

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
            upsample_tconv.push(TConv::new(
                &f32_tensor(
                    gguf,
                    &format!("{p}.conv.weight"),
                    latent * latent * UPSAMPLE_RATIO,
                )?,
                latent,
                latent,
                UPSAMPLE_RATIO,
                UPSAMPLE_RATIO,
                0,
                f32_tensor(gguf, &format!("{p}.conv.bias"), latent)?,
                true,
            )?);
            upsample_convnext.push(ConvNext {
                dw_w: f32_tensor(
                    gguf,
                    &format!("{p}.dwconv.weight"),
                    latent * CONVNEXT_KERNEL,
                )?
                .into_iter()
                .map(round_f16)
                .collect(),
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
        let dac_pre = ConvF16::new(
            &f32_tensor(
                gguf,
                "tok_dec.dec.0.conv.weight",
                ch[0] * latent * CONVNEXT_KERNEL,
            )?,
            ch[0],
            latent,
            CONVNEXT_KERNEL,
            1,
            f32_tensor(gguf, "tok_dec.dec.0.conv.bias", ch[0])?,
            false,
        )?;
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
                    conv1: ConvF16::new(
                        &f32_tensor(
                            gguf,
                            &format!("{rp}.conv1.weight"),
                            out_ch * out_ch * CONVNEXT_KERNEL,
                        )?,
                        out_ch,
                        out_ch,
                        CONVNEXT_KERNEL,
                        dilation,
                        f32_tensor(gguf, &format!("{rp}.conv1.bias"), out_ch)?,
                        false,
                    )?,
                    act2: load_snake(gguf, &format!("{rp}.act2"), out_ch)?,
                    conv2: ConvF16::new(
                        &f32_tensor(gguf, &format!("{rp}.conv2.weight"), out_ch * out_ch)?,
                        out_ch,
                        out_ch,
                        1,
                        1,
                        f32_tensor(gguf, &format!("{rp}.conv2.bias"), out_ch)?,
                        false,
                    )?,
                });
            }
            blocks.push(DacBlock {
                snake: load_snake(gguf, &format!("{p}.snake"), in_ch)?,
                tconv: TConv::new(
                    &f32_tensor(gguf, &format!("{p}.conv_t.weight"), in_ch * out_ch * kernel)?,
                    in_ch,
                    out_ch,
                    kernel,
                    stride,
                    kernel - stride,
                    f32_tensor(gguf, &format!("{p}.conv_t.bias"), out_ch)?,
                    false,
                )?,
                in_ch,
                out_ch,
                res,
            });
        }
        let dac = Dac {
            pre: dac_pre,
            blocks,
            snake_post: load_snake(gguf, "tok_dec.dec.5.snake", ch[4])?,
            post: ConvF16::new(
                &f32_tensor(gguf, "tok_dec.dec.6.conv.weight", ch[4] * CONVNEXT_KERNEL)?,
                1,
                ch[4],
                CONVNEXT_KERNEL,
                1,
                f32_tensor(gguf, "tok_dec.dec.6.conv.bias", 1)?,
                false,
            )?,
        };

        Ok(Self {
            cfg,
            quantizer,
            pre_conv,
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

    /// One-shot decode of `codes` (frame-major, `T` rows of 16 codebook ids) to `T * 1920`
    /// samples in [-1, 1]: `pipeline_codec_decode` of qwentts.cpp.
    pub fn decode_offline(&self, codes: &[[u32; NUM_CODEBOOKS]]) -> Result<Vec<f32>> {
        let t0 = codes.len();
        if t0 == 0 {
            return Err(Error::Config("cannot decode zero frames".into()));
        }
        let hidden = self.cfg.vq_hidden_dim as usize;
        let latent = self.cfg.latent_dim as usize;

        // RVQ -> pre-conv (causal k=3, hidden -> latent) -> transformer.
        let q = self.quantizer.decode(codes, hidden)?;
        let mut h = self.pre_conv.forward(&q, t0)?;
        h = self.transformer.forward(&h, t0)?;
        let mut t = t0;

        // Upsampling: 2 x (causal transposed conv k=2 s=2, ConvNeXt).
        for (tc, cn) in self.upsample_tconv.iter().zip(&self.upsample_convnext) {
            h = tc.forward(&h, t)?;
            t *= UPSAMPLE_RATIO;
            h = cn.forward(&h, t, latent)?;
        }

        h = self.run_dac(h, t)?;

        if h.len() != t0 * HOP_LENGTH {
            return Err(Error::Config(format!(
                "decoder produced {} samples, expected {}",
                h.len(),
                t0 * HOP_LENGTH
            )));
        }
        Ok(h.into_iter().map(|v| v.clamp(-1.0, 1.0)).collect())
    }

    /// DAC acoustic decoder over upsampled `[t, 1024]` activations; returns `t * 480` samples.
    fn run_dac(&self, mut h: Frames, mut t: usize) -> Result<Frames> {
        let dac = &self.dac;
        h = dac.pre.forward(&h, t)?;
        for blk in &dac.blocks {
            snake_inplace(&mut h, blk.in_ch, &blk.snake);
            h = blk.tconv.forward(&h, t)?;
            t *= blk.tconv.stride;
            let c = blk.out_ch;
            for ru in &blk.res {
                let mut a = h.clone();
                snake_inplace(&mut a, c, &ru.act1);
                let mut a = ru.conv1.forward(&a, t)?;
                snake_inplace(&mut a, c, &ru.act2);
                let a = ru.conv2.forward(&a, t)?;
                h.par_iter_mut()
                    .zip(a.par_iter())
                    .for_each(|(s, v)| *s += v);
            }
        }
        snake_inplace(&mut h, DAC_CHANNELS[4], &dac.snake_post);
        dac.post.forward(&h, t)
    }

    /// Runs only the DAC on C++'s upsample output (parity debugging); clamped like `decode`.
    pub fn debug_dac(&self, up: &[f32], t: usize) -> Result<Vec<f32>> {
        Ok(self
            .run_dac(up.to_vec(), t)?
            .into_iter()
            .map(|v| v.clamp(-1.0, 1.0))
            .collect())
    }

    /// Intermediate activations for parity debugging: `(name, data)` for the quantizer
    /// (`[t, 512]`), pre-conv (`[t, 1024]`), transformer (`[t, 1024]`) and upsample
    /// (`[4t, 1024]`) outputs, all time-first.
    pub fn debug_stages(
        &self,
        codes: &[[u32; NUM_CODEBOOKS]],
    ) -> Result<Vec<(&'static str, Vec<f32>)>> {
        let t0 = codes.len();
        let hidden = self.cfg.vq_hidden_dim as usize;
        let latent = self.cfg.latent_dim as usize;
        let q = self.quantizer.decode(codes, hidden)?;
        let pre = self.pre_conv.forward(&q, t0)?;
        let tfm = self.transformer.forward(&pre, t0)?;
        let mut h = tfm.clone();
        let mut t = t0;
        for (tc, cn) in self.upsample_tconv.iter().zip(&self.upsample_convnext) {
            h = tc.forward(&h, t)?;
            t *= UPSAMPLE_RATIO;
            h = cn.forward(&h, t, latent)?;
        }
        Ok(vec![
            ("quant", q),
            ("preconv", pre),
            ("tfm", tfm),
            ("up", h),
        ])
    }

    /// First upsample block on `[t, 1024]` transformer output with every ConvNeXt stage:
    /// `[tconv, dw, ln, pw1, gelu, pw2, block]`, all time-first.
    pub fn debug_upsample_block0(&self, x: &[f32], t: usize) -> Result<Vec<Vec<f32>>> {
        let latent = self.cfg.latent_dim as usize;
        let tc = self.upsample_tconv[0].forward(x, t)?;
        let mut trace = vec![tc.clone()];
        let out = self.upsample_convnext[0].forward_traced(
            &tc,
            t * UPSAMPLE_RATIO,
            latent,
            Some(&mut trace),
        )?;
        trace.push(out);
        Ok(trace)
    }

    /// Runs only the upsample stage on `[t, 1024]` transformer output (parity debugging).
    pub fn debug_upsample(&self, x: &[f32], t: usize) -> Result<Vec<f32>> {
        let latent = self.cfg.latent_dim as usize;
        let mut h = x.to_vec();
        let mut t = t;
        for (tc, cn) in self.upsample_tconv.iter().zip(&self.upsample_convnext) {
            h = tc.forward(&h, t)?;
            t *= UPSAMPLE_RATIO;
            h = cn.forward(&h, t, latent)?;
        }
        Ok(h)
    }

    /// Runs only the transformer on `[t, 1024]` input (parity debugging).
    pub fn debug_transformer(&self, x: &[f32], t: usize) -> Result<Vec<Vec<f32>>> {
        let mut trace = Vec::new();
        let out = self.transformer.forward_traced(x, t, Some(&mut trace))?;
        trace.push(out);
        Ok(trace)
    }

    /// Chunked decode with rolling left context, `codec_chunked_decode` of qwentts.cpp
    /// (default chunk 24 s = 300 frames, left context `2 * sliding_window` frames).
    pub fn decode(&self, codes: &[[u32; NUM_CODEBOOKS]]) -> Result<Vec<f32>> {
        let left_ctx = 2 * self.cfg.sliding_window as usize;
        self.decode_chunked(codes, DEFAULT_CHUNK_FRAMES, left_ctx)
    }

    /// Chunked decode with explicit chunk size and left-context length (in frames).
    pub fn decode_chunked(
        &self,
        codes: &[[u32; NUM_CODEBOOKS]],
        chunk_frames: usize,
        left_ctx: usize,
    ) -> Result<Vec<f32>> {
        let total = codes.len();
        if total == 0 {
            return Err(Error::Config("cannot decode zero frames".into()));
        }
        let chunk = chunk_frames.max(1);
        let mut out = Vec::with_capacity(total * HOP_LENGTH);
        let mut start = 0;
        while start < total {
            let end = (start + chunk).min(total);
            let ctx = if start > left_ctx { left_ctx } else { start };
            let wav = self.decode_offline(&codes[start - ctx..end])?;
            out.extend_from_slice(&wav[ctx * HOP_LENGTH..]);
            start = end;
        }
        Ok(out)
    }

    /// In-context-learning clone decode: the tail of the reference codes (at most the left
    /// context) primes the decoder, then its samples are stripped
    /// (`tts_slot_complete` in qwentts.cpp `pipeline-tts.cpp`).
    pub fn decode_with_reference(
        &self,
        ref_codes: &[[u32; NUM_CODEBOOKS]],
        codes: &[[u32; NUM_CODEBOOKS]],
    ) -> Result<Vec<f32>> {
        let left_ctx = 2 * self.cfg.sliding_window as usize;
        let seed = ref_codes.len().min(left_ctx);
        let mut all = Vec::with_capacity(seed + codes.len());
        all.extend_from_slice(&ref_codes[ref_codes.len() - seed..]);
        all.extend_from_slice(codes);
        let mut audio = self.decode_chunked(&all, DEFAULT_CHUNK_FRAMES, left_ctx)?;
        audio.drain(..seed * HOP_LENGTH);
        Ok(audio)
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
