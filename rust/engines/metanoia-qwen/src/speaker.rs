//! Speaker encoder (ECAPA-TDNN x-vector) for voice cloning.
//!
//! Mirrors qwentts.cpp `speaker-encoder-weights.h` (tensor layout and names),
//! `speaker-encoder-forward.h` (the forward graph) and the embedding path of
//! `speaker-encoder-extract.h`. Input is the 24 kHz mono waveform (see
//! [`crate::audio::read_mono`]); output is the speaker embedding (1024 floats
//! for the 0.6B Base talker).
//!
//! Layout: every activation is row-major `[T][C]` (channels fastest), the same
//! memory order as the ggml tensors `ne = (C, T)`. A conv weight `[oc][ic][k]`
//! (candle order) has its input index `j = k + K * ic` contiguous per output
//! channel, which is the im2col order used by the C++ `spk_conv1d_same`.
//!
//! Arithmetic follows the C++ graph op by op (reflect pad, bias after matmul,
//! `ggml_vec_dot_f16` for F16 conv weights and `ggml_vec_dot_f32` for F32,
//! ggml-style f64-summed mean divided by `T`, and NEON `ggml_vec_soft_max_f32`).

use candle_core::quantized::GgmlDType;
use candle_core::Device;
use rayon::prelude::*;

use crate::audio::WavAudio;
use crate::gguf::GgufFile;
use crate::mel::{reflect_pad_1d, MelConstants, SPEAKER_MEL};
use crate::nn::{dot_f32_ggml, f16_to_f32, f32_to_f16, ggml_expf};
use crate::{Error, Result};

/// Mel bins fed to the encoder.
const MEL_DIM: usize = 128;
/// Channel width of the SE-Res2Net stacks.
const HIDDEN: usize = 512;
/// Res2Net scale: 8 chunks, 7 dilated branches.
const RES2NET_SCALE: usize = 8;
/// Dilations of the three SE-Res2Net blocks (`spk_enc.blk.1..3`).
const BLOCK_DILATIONS: [(usize, usize); 3] = [(1, 2), (2, 3), (3, 4)];
/// Sample rate the encoder expects.
pub const SPEAKER_SAMPLE_RATE: u32 = 24_000;

/// Intermediate tensors of one forward pass, for golden bisection.
#[derive(Debug, Clone)]
pub struct SpeakerTrace {
    pub n_frames: usize,
    /// Log-mel `[n_frames][128]`.
    pub mel: Vec<f32>,
    /// After conv0 TDNN (k=5) + ReLU, `[n_frames][512]`.
    pub frontend: Vec<f32>,
    /// After the third SE-Res2Net block, `[n_frames][512]`.
    pub block3: Vec<f32>,
    /// After MFA (k=1, 1536 -> 1536) + ReLU, `[n_frames][1536]`.
    pub mfa: Vec<f32>,
    /// Attentive statistics `[mean(1536), std(1536)]`.
    pub asp: Vec<f32>,
    /// Final speaker embedding, `[enc_dim]`.
    pub embedding: Vec<f32>,
}

/// Dense 1-D convolution with "same" padding, weights in GGUF order.
#[derive(Debug, Clone)]
struct Conv1d {
    /// Row-major `[oc][k + K * ic]`, i.e. the GGUF byte order.
    w: Vec<f32>,
    b: Vec<f32>,
    k: usize,
    ic: usize,
    oc: usize,
    /// True when the GGUF weight tensor is stored as F16 (ggml converts
    /// activations to F16 and accumulates in binary16 via `tinyBLAS` / `ggml_vec_dot_f16`).
    is_f16: bool,
}

fn cfg_err(msg: impl Into<String>) -> Error {
    Error::Config(format!("speaker encoder: {}", msg.into()))
}

fn load_tensor(g: &GgufFile, name: &str) -> Result<(GgmlDType, Vec<usize>, Vec<f32>)> {
    let q = g.load_qtensor(name, &Device::Cpu)?;
    let dtype = q.dtype();
    let t = q.dequantize(&Device::Cpu)?;
    let dims = t.dims().to_vec();
    let v = t.flatten_all()?.to_vec1::<f32>()?;
    Ok((dtype, dims, v))
}

/// Branchless IEEE 754 `f64` -> binary16 rounding (round to nearest, ties to even),
/// returned as an exact `f64`. Exact for all finite binary16 values (`|x| < 65520`)
/// including subnormals, and mathematically bit-exact with ARM `vfmaq_f16` when paired
/// with `f64::mul_add` (zero double-rounding). Compiles to branchless 2-wide NEON SIMD.
#[inline(always)]
fn round_f16_branchless_f64(x: f64) -> f64 {
    let b = x.to_bits();
    let abs = b & 0x7fff_ffff_ffff_ffff;
    // Normal path (|x| >= 2^-14): round 52-bit f64 mantissa to 10-bit f16 mantissa (ties to even).
    let norm = f64::from_bits(
        (b.wrapping_add(0x0000_01ff_ffff_ffff)
            .wrapping_add((b >> 42) & 1))
            & !0x0000_03ff_ffff_ffff,
    );
    // Subnormal path (|x| < 2^-14): ULP of [2^28, 2^29) in f64 is 2^-24 (f16 subnormal step).
    // 2^28 in f64 is biased exponent 1023 + 28 = 1051 = 0x41b.
    let magic = f64::from_bits((b & 0x8000_0000_0000_0000) | 0x41b0_0000_0000_0000);
    let sub = (x + magic) - magic;
    if abs < 0x3f10_0000_0000_0000 {
        sub
    } else {
        norm
    }
}

/// Fast exact IEEE 754 `f32` to binary16 rounding (returned as exact `f32`).
#[inline(always)]
fn round_f16_exact_f32(x: f32) -> f32 {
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

/// `ggml_vec_dot_f16` (ARM NEON FP16, `GGML_F16_STEP = 32`, `GGML_F16_ARR = 4`).
/// Both `w` and `x` hold exact binary16 values in `f32`.
fn dot_f16_ggml(w: &[f32], x: &[f32]) -> f32 {
    let n = w.len().min(x.len());
    let np = n & !31;
    let mut s0 = [0.0f64; 8];
    let mut s1 = [0.0f64; 8];
    let mut s2 = [0.0f64; 8];
    let mut s3 = [0.0f64; 8];
    for (wc, xc) in w[..np].chunks_exact(32).zip(x[..np].chunks_exact(32)) {
        for q in 0..8 {
            s0[q] = round_f16_branchless_f64(f64::from(wc[q]).mul_add(f64::from(xc[q]), s0[q]));
            s1[q] =
                round_f16_branchless_f64(f64::from(wc[8 + q]).mul_add(f64::from(xc[8 + q]), s1[q]));
            s2[q] = round_f16_branchless_f64(
                f64::from(wc[16 + q]).mul_add(f64::from(xc[16 + q]), s2[q]),
            );
            s3[q] = round_f16_branchless_f64(
                f64::from(wc[24 + q]).mul_add(f64::from(xc[24 + q]), s3[q]),
            );
        }
    }
    let mut acc = [0.0f32; 8];
    for q in 0..8 {
        let a = round_f16_branchless_f64(s0[q] + s2[q]);
        let b = round_f16_branchless_f64(s1[q] + s3[q]);
        acc[q] = round_f16_branchless_f64(a + b) as f32;
    }
    let t = [
        acc[0] + acc[4],
        acc[1] + acc[5],
        acc[2] + acc[6],
        acc[3] + acc[7],
    ];
    let mut sumf = f64::from((t[0] + t[1]) + (t[2] + t[3]));
    for (&wi, &xi) in w[np..n].iter().zip(&x[np..n]) {
        sumf += f64::from(wi * xi);
    }
    sumf as f32
}

/// Computes `dot_f16_ggml(w, x0)` and `dot_f16_ggml(w, x1)` in a single pass over `w`,
/// halving weight bandwidth while preserving bit-exact `vfmaq_f16` accumulation.
#[inline]
fn dot_f16_ggml_x2(w: &[f32], x0: &[f32], x1: &[f32]) -> (f32, f32) {
    let n = w.len().min(x0.len()).min(x1.len());
    let np = n & !31;
    let mut a0 = [0.0f64; 8];
    let mut a1 = [0.0f64; 8];
    let mut a2 = [0.0f64; 8];
    let mut a3 = [0.0f64; 8];
    let mut b0 = [0.0f64; 8];
    let mut b1 = [0.0f64; 8];
    let mut b2 = [0.0f64; 8];
    let mut b3 = [0.0f64; 8];
    for ((wc, c0), c1) in w[..np]
        .chunks_exact(32)
        .zip(x0[..np].chunks_exact(32))
        .zip(x1[..np].chunks_exact(32))
    {
        for q in 0..8 {
            let w0 = f64::from(wc[q]);
            let w1 = f64::from(wc[8 + q]);
            let w2 = f64::from(wc[16 + q]);
            let w3 = f64::from(wc[24 + q]);
            a0[q] = round_f16_branchless_f64(w0.mul_add(f64::from(c0[q]), a0[q]));
            b0[q] = round_f16_branchless_f64(w0.mul_add(f64::from(c1[q]), b0[q]));
            a1[q] = round_f16_branchless_f64(w1.mul_add(f64::from(c0[8 + q]), a1[q]));
            b1[q] = round_f16_branchless_f64(w1.mul_add(f64::from(c1[8 + q]), b1[q]));
            a2[q] = round_f16_branchless_f64(w2.mul_add(f64::from(c0[16 + q]), a2[q]));
            b2[q] = round_f16_branchless_f64(w2.mul_add(f64::from(c1[16 + q]), b2[q]));
            a3[q] = round_f16_branchless_f64(w3.mul_add(f64::from(c0[24 + q]), a3[q]));
            b3[q] = round_f16_branchless_f64(w3.mul_add(f64::from(c1[24 + q]), b3[q]));
        }
    }
    let reduce = |s0: [f64; 8], s1: [f64; 8], s2: [f64; 8], s3: [f64; 8], x: &[f32]| -> f32 {
        let mut acc = [0.0f32; 8];
        for q in 0..8 {
            let u = round_f16_branchless_f64(s0[q] + s2[q]);
            let v = round_f16_branchless_f64(s1[q] + s3[q]);
            acc[q] = round_f16_branchless_f64(u + v) as f32;
        }
        let t = [
            acc[0] + acc[4],
            acc[1] + acc[5],
            acc[2] + acc[6],
            acc[3] + acc[7],
        ];
        let mut sumf = f64::from((t[0] + t[1]) + (t[2] + t[3]));
        for (&wi, &xi) in w[np..n].iter().zip(&x[np..n]) {
            sumf += f64::from(wi * xi);
        }
        sumf as f32
    };
    (reduce(a0, a1, a2, a3, x0), reduce(b0, b1, b2, b3, x1))
}

impl Conv1d {
    /// Loads `{prefix}.weight` (candle dims `[oc, ic, k]`) and `{prefix}.bias`.
    fn load(g: &GgufFile, prefix: &str) -> Result<Self> {
        let (wdt, wd, w) = load_tensor(g, &format!("{prefix}.weight"))?;
        let (_bdt, bd, b) = load_tensor(g, &format!("{prefix}.bias"))?;
        let [oc, ic, k] = wd[..] else {
            return Err(cfg_err(format!("{prefix}.weight is not 3-D")));
        };
        if bd != [oc] {
            return Err(cfg_err(format!("{prefix}.bias shape {bd:?} != [{oc}]")));
        }
        Ok(Self {
            w,
            b,
            k,
            ic,
            oc,
            is_f16: wdt == GgmlDType::F16,
        })
    }

    /// `y[t][o] = sum_j w[o][j] * col[t][j] + b[o]` with `col` the reflect-padded
    /// im2col of `x` (`[t_len][ic]`). Padding is `(k - 1) * dil / 2`, as in C++.
    fn same(&self, x: &[f32], t_len: usize, dil: usize) -> Result<Vec<f32>> {
        if x.len() != t_len * self.ic {
            return Err(cfg_err(format!(
                "conv input has {} values, expected {t_len} x {}",
                x.len(),
                self.ic
            )));
        }
        let (k, ic, oc) = (self.k, self.ic, self.oc);
        let kic = k * ic;
        let pad = (k - 1) * dil / 2;
        if pad > 0 && t_len <= pad {
            return Err(cfg_err(format!(
                "reflect pad {pad} needs more than {t_len} frames"
            )));
        }
        let col_owned: Vec<f32>;
        let col: &[f32] = if k == 1 {
            if self.is_f16 {
                col_owned = x.par_iter().map(|&v| round_f16_exact_f32(v)).collect();
                &col_owned
            } else {
                x
            }
        } else {
            let mut buf = vec![0f32; t_len * kic];
            let is_f16 = self.is_f16;
            buf.par_chunks_mut(kic).enumerate().for_each(|(t, dst)| {
                for kk in 0..k {
                    let s = reflect_index(t + kk * dil, pad, t_len);
                    let src = &x[s * ic..(s + 1) * ic];
                    if is_f16 {
                        for (c, &v) in src.iter().enumerate() {
                            dst[kk + k * c] = round_f16_exact_f32(v);
                        }
                    } else {
                        for (c, &v) in src.iter().enumerate() {
                            dst[kk + k * c] = v;
                        }
                    }
                }
            });
            col_owned = buf;
            &col_owned
        };
        let mut out = vec![0f32; t_len * oc];
        let is_f16 = self.is_f16;
        let w = &self.w;
        let b = &self.b;
        if is_f16 {
            // Process 2 frames per task chunk so each weight row is read once for 2 frames.
            out.par_chunks_mut(2 * oc)
                .enumerate()
                .for_each(|(pair_idx, out_pair)| {
                    let t0 = pair_idx * 2;
                    if out_pair.len() == 2 * oc {
                        let (out0, out1) = out_pair.split_at_mut(oc);
                        let row0 = &col[t0 * kic..(t0 + 1) * kic];
                        let row1 = &col[(t0 + 1) * kic..(t0 + 2) * kic];
                        for o in 0..oc {
                            let wrow = &w[o * kic..(o + 1) * kic];
                            let (d0, d1) = dot_f16_ggml_x2(wrow, row0, row1);
                            let bo = b[o];
                            out0[o] = d0 + bo;
                            out1[o] = d1 + bo;
                        }
                    } else {
                        let row0 = &col[t0 * kic..(t0 + 1) * kic];
                        for o in 0..oc {
                            let wrow = &w[o * kic..(o + 1) * kic];
                            out_pair[o] = dot_f16_ggml(wrow, row0) + b[o];
                        }
                    }
                });
        } else {
            out.par_chunks_mut(oc).enumerate().for_each(|(t, out_row)| {
                let row = &col[t * kic..(t + 1) * kic];
                for o in 0..oc {
                    let wrow = &w[o * kic..(o + 1) * kic];
                    out_row[o] = dot_f32_ggml(wrow, row) + b[o];
                }
            });
        }
        Ok(out)
    }
}

/// Maps padded position `p` (0-based, in `[0, t_len + 2 * pad)`) to a source
/// frame index using reflection without edge repetition.
fn reflect_index(p: usize, pad: usize, t_len: usize) -> usize {
    let s = p as isize - pad as isize;
    let n = t_len as isize;
    let r = if s < 0 {
        -s
    } else if s >= n {
        2 * (n - 1) - s
    } else {
        s
    };
    r as usize
}

fn relu_inplace(v: &mut [f32]) {
    for x in v {
        if *x < 0.0 {
            *x = 0.0;
        }
    }
}

/// Conv1d + ReLU (`spk_tdnn`).
fn tdnn(conv: &Conv1d, x: &[f32], t_len: usize, dil: usize) -> Result<Vec<f32>> {
    let mut y = conv.same(x, t_len, dil)?;
    relu_inplace(&mut y);
    Ok(y)
}

/// SE-Res2Net block: tdnn1 (k=1) -> Res2Net (k=3, dilated) -> tdnn2 (k=1) -> SE, plus residual.
#[derive(Debug, Clone)]
struct Block {
    tdnn1: Conv1d,
    res2net: Vec<Conv1d>,
    tdnn2: Conv1d,
    se_fc1: Conv1d,
    se_fc2: Conv1d,
    dilation: usize,
}

impl Block {
    fn load(g: &GgufFile, idx: usize, dilation: usize) -> Result<Self> {
        let p = format!("spk_enc.blk.{idx}");
        let res2net = (0..RES2NET_SCALE - 1)
            .map(|i| Conv1d::load(g, &format!("{p}.res2net.{i}")))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            tdnn1: Conv1d::load(g, &format!("{p}.tdnn1"))?,
            res2net,
            tdnn2: Conv1d::load(g, &format!("{p}.tdnn2"))?,
            se_fc1: Conv1d::load(g, &format!("{p}.se.conv1"))?,
            se_fc2: Conv1d::load(g, &format!("{p}.se.conv2"))?,
            dilation,
        })
    }

    fn forward(&self, x: &[f32], t_len: usize) -> Result<Vec<f32>> {
        let c = x.len() / t_len;
        let mut h = tdnn(&self.tdnn1, x, t_len, 1)?;
        h = self.res2net_forward(&h, t_len, c)?;
        h = tdnn(&self.tdnn2, &h, t_len, 1)?;
        h = self.se_forward(&h, t_len, c)?;
        for (y, r) in h.iter_mut().zip(x) {
            *y += r;
        }
        Ok(h)
    }

    /// Chunk 0 passes through; chunk i (i >= 1) goes through branch i-1, with
    /// the previous branch output added to it for i >= 2. Outputs concatenate
    /// along channels.
    fn res2net_forward(&self, x: &[f32], t_len: usize, c: usize) -> Result<Vec<f32>> {
        let cs = c / RES2NET_SCALE;
        let mut out = vec![0f32; t_len * c];
        let mut prev: Vec<f32> = Vec::new();
        for i in 0..RES2NET_SCALE {
            let mut chunk: Vec<f32> = (0..t_len)
                .flat_map(|t| x[t * c + i * cs..t * c + (i + 1) * cs].iter().copied())
                .collect();
            let y = if i == 0 {
                chunk
            } else {
                if i >= 2 {
                    for (a, b) in chunk.iter_mut().zip(&prev) {
                        *a += b;
                    }
                }
                let mut y = self.res2net[i - 1].same(&chunk, t_len, self.dilation)?;
                relu_inplace(&mut y);
                y
            };
            for t in 0..t_len {
                out[t * c + i * cs..t * c + (i + 1) * cs].copy_from_slice(&y[t * cs..(t + 1) * cs]);
            }
            prev = y;
        }
        Ok(out)
    }

    /// Squeeze-excitation: temporal mean -> 1x1 conv + ReLU -> 1x1 conv + sigmoid,
    /// then scale every frame by the per-channel gate.
    fn se_forward(&self, x: &[f32], t_len: usize, c: usize) -> Result<Vec<f32>> {
        let mean = mean_over_time(x, t_len, c);
        let mut h = tdnn(&self.se_fc1, &mean, 1, 1)?;
        h = self.se_fc2.same(&h, 1, 1)?;
        let gate: Vec<f32> = h.iter().map(|&v| 1.0 / (1.0 + (-v).exp())).collect();
        let mut out = x.to_vec();
        for t in 0..t_len {
            for (y, g) in out[t * c..(t + 1) * c].iter_mut().zip(&gate) {
                *y *= g;
            }
        }
        Ok(out)
    }
}

/// Per-channel mean over time, as ggml computes it (`ggml_vec_sum_f32` in f64,
/// cast to f32, then divided by `T` in f32).
fn mean_over_time(x: &[f32], t_len: usize, c: usize) -> Vec<f32> {
    let mut sum = vec![0.0f64; c];
    for t in 0..t_len {
        for (s, &v) in sum.iter_mut().zip(&x[t * c..(t + 1) * c]) {
            *s += f64::from(v);
        }
    }
    let denom = t_len as f32;
    sum.into_iter().map(|s| (s as f32) / denom).collect()
}

/// Speaker encoder weights and forward pass. Build once with [`SpeakerEncoder::load`].
#[derive(Debug, Clone)]
pub struct SpeakerEncoder {
    mel: MelConstants,
    conv0: Conv1d,
    blocks: Vec<Block>,
    mfa: Conv1d,
    asp_tdnn: Conv1d,
    asp_conv: Conv1d,
    fc: Conv1d,
}

impl SpeakerEncoder {
    /// Loads the encoder from a talker GGUF. Returns `Ok(None)` when the file has no
    /// speaker encoder (CustomVoice and VoiceDesign checkpoints).
    pub fn load(g: &GgufFile) -> Result<Option<Self>> {
        if !g.has_tensor("spk_enc.conv0.weight") {
            return Ok(None);
        }
        if g.has_key("qwen3-tts.spk_enc.sample_rate") {
            let sr = g.get_u32("qwen3-tts.spk_enc.sample_rate")?;
            if sr != SPEAKER_SAMPLE_RATE {
                return Err(cfg_err(format!(
                    "sample_rate {sr}, expected {SPEAKER_SAMPLE_RATE}"
                )));
            }
        }
        let conv0 = Conv1d::load(g, "spk_enc.conv0")?;
        let blocks = BLOCK_DILATIONS
            .iter()
            .map(|&(idx, dil)| Block::load(g, idx, dil))
            .collect::<Result<Vec<_>>>()?;
        let mfa = Conv1d::load(g, "spk_enc.mfa")?;
        let asp_tdnn = Conv1d::load(g, "spk_enc.asp.tdnn")?;
        let asp_conv = Conv1d::load(g, "spk_enc.asp.conv")?;
        let fc = Conv1d::load(g, "spk_enc.fc")?;

        // Check the channel chain once so forward never sees a mismatched shape.
        let hidden3 = 3 * mfa.oc;
        let chain_ok = conv0.ic == MEL_DIM
            && conv0.oc == HIDDEN
            && blocks
                .iter()
                .all(|b| b.tdnn1.ic == HIDDEN && b.tdnn2.oc == HIDDEN)
            && mfa.ic == 3 * HIDDEN
            && asp_tdnn.ic == hidden3
            && asp_conv.ic == asp_tdnn.oc
            && asp_conv.oc == mfa.oc
            && fc.ic == 2 * mfa.oc;
        if !chain_ok {
            return Err(cfg_err(
                "tensor shapes do not form the expected ECAPA chain",
            ));
        }
        Ok(Some(Self {
            mel: MelConstants::new(SPEAKER_MEL),
            conv0,
            blocks,
            mfa,
            asp_tdnn,
            asp_conv,
            fc,
        }))
    }

    /// Output embedding width.
    pub fn embedding_dim(&self) -> usize {
        self.fc.oc
    }

    /// Embedding of a 24 kHz mono waveform (the C++ `speaker_encoder_extract`).
    pub fn embed(&self, audio_24k: &[f32]) -> Result<Vec<f32>> {
        Ok(self.trace(audio_24k)?.embedding)
    }

    /// Full forward pass, keeping the intermediate tensors.
    pub fn trace(&self, audio_24k: &[f32]) -> Result<SpeakerTrace> {
        let padded = reflect_pad_1d(audio_24k, SPEAKER_MEL.center_pad())?;
        let mel = self.mel.log_mel(&padded)?;
        let t = mel.len() / MEL_DIM;

        let frontend = tdnn(&self.conv0, &mel, t, 1)?;
        let b1 = self.blocks[0].forward(&frontend, t)?;
        let b2 = self.blocks[1].forward(&b1, t)?;
        let block3 = self.blocks[2].forward(&b2, t)?;

        let mut cat = vec![0f32; t * 3 * HIDDEN];
        for ti in 0..t {
            let dst = &mut cat[ti * 3 * HIDDEN..(ti + 1) * 3 * HIDDEN];
            dst[..HIDDEN].copy_from_slice(&b1[ti * HIDDEN..(ti + 1) * HIDDEN]);
            dst[HIDDEN..2 * HIDDEN].copy_from_slice(&b2[ti * HIDDEN..(ti + 1) * HIDDEN]);
            dst[2 * HIDDEN..].copy_from_slice(&block3[ti * HIDDEN..(ti + 1) * HIDDEN]);
        }
        let mfa = tdnn(&self.mfa, &cat, t, 1)?;
        let asp = self.attentive_pooling(&mfa, t)?;
        let embedding = self.fc.same(&asp, 1, 1)?;

        Ok(SpeakerTrace {
            n_frames: t,
            mel,
            frontend,
            block3,
            mfa,
            asp,
            embedding,
        })
    }

    /// Attentive statistics pooling over `[t][c]` -> `[2c]` (`[mean, std]`).
    /// Attention input is `[x, mean, std]` (unweighted stats); weights are a
    /// softmax over time per channel; the output statistics are weighted.
    fn attentive_pooling(&self, x: &[f32], t_len: usize) -> Result<Vec<f32>> {
        let c = x.len() / t_len;
        let scale_t = t_len as f32;
        let mean = mean_over_time(x, t_len, c);
        let mut var = vec![0.0f64; c];
        for t in 0..t_len {
            for ch in 0..c {
                let d = x[t * c + ch] - mean[ch];
                var[ch] += f64::from(d * d);
            }
        }
        let std: Vec<f32> = var
            .iter()
            .map(|&v| ((v as f32) / scale_t + 1e-12).sqrt())
            .collect();

        let mut cat = vec![0f32; t_len * 3 * c];
        for t in 0..t_len {
            let dst = &mut cat[t * 3 * c..(t + 1) * 3 * c];
            dst[..c].copy_from_slice(&x[t * c..(t + 1) * c]);
            dst[c..2 * c].copy_from_slice(&mean);
            dst[2 * c..].copy_from_slice(&std);
        }
        let mut a = tdnn(&self.asp_tdnn, &cat, t_len, 1)?;
        for v in &mut a {
            *v = v.tanh();
        }
        let mut a = self.asp_conv.same(&a, t_len, 1)?;

        // Softmax over time for each channel, matching `ggml_compute_forward_soft_max_f32`
        // (`ggml_vec_soft_max_f32` NEON: 4-wide `ggml_expf` + `vaddvq_f32` into f64 sum,
        // scalar `expf` tail, then `inv = (f32)(1.0 / sum)`).
        let a_c = self.asp_conv.oc;
        let t_vec = t_len & !3;
        for ch in 0..a_c {
            let max = (0..t_len)
                .map(|t| a[t * a_c + ch])
                .fold(f32::NEG_INFINITY, f32::max);
            let mut sum = 0.0f64;
            for t in (0..t_vec).step_by(4) {
                let v0 = ggml_expf(a[t * a_c + ch] - max);
                let v1 = ggml_expf(a[(t + 1) * a_c + ch] - max);
                let v2 = ggml_expf(a[(t + 2) * a_c + ch] - max);
                let v3 = ggml_expf(a[(t + 3) * a_c + ch] - max);
                a[t * a_c + ch] = v0;
                a[(t + 1) * a_c + ch] = v1;
                a[(t + 2) * a_c + ch] = v2;
                a[(t + 3) * a_c + ch] = v3;
                sum += f64::from((v0 + v1) + (v2 + v3));
            }
            for t in t_vec..t_len {
                let e = (a[t * a_c + ch] - max).exp();
                a[t * a_c + ch] = e;
                sum += f64::from(e);
            }
            let inv = (1.0f64 / sum) as f32;
            for t in 0..t_len {
                a[t * a_c + ch] *= inv;
            }
        }
        let w = a;

        // Weighted mean and std, matching `ggml_mean` + `ggml_scale(T)`.
        let mut wmean_sum = vec![0.0f64; c];
        for t in 0..t_len {
            for ch in 0..c {
                wmean_sum[ch] += f64::from(w[t * c + ch] * x[t * c + ch]);
            }
        }
        let wmean: Vec<f32> = wmean_sum
            .into_iter()
            .map(|s| ((s as f32) / scale_t) * scale_t)
            .collect();
        let mut wvar_sum = vec![0.0f64; c];
        for t in 0..t_len {
            for ch in 0..c {
                let d = x[t * c + ch] - wmean[ch];
                wvar_sum[ch] += f64::from(w[t * c + ch] * (d * d));
            }
        }
        let mut out = Vec::with_capacity(2 * c);
        out.extend_from_slice(&wmean);
        out.extend(
            wvar_sum
                .iter()
                .map(|&v| ((((v as f32) / scale_t) * scale_t) + 1e-12).sqrt()),
        );
        Ok(out)
    }
}

/// Convenience: embedding of a WAV already decoded with [`crate::audio::parse_wav`]
/// (resampled to 24 kHz and downmixed as in the C++ reference).
pub fn embed_wav(enc: &SpeakerEncoder, wav: &WavAudio) -> Result<Vec<f32>> {
    enc.embed(&crate::audio::to_mono_at(wav, SPEAKER_SAMPLE_RATE)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_f16_fast_matches_exact_f16_on_normals_and_edges() {
        assert_eq!(round_f16_exact_f32(0.0), 0.0);
        assert_eq!(round_f16_exact_f32(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(round_f16_exact_f32(1.0), 1.0);
        assert_eq!(round_f16_exact_f32(-2.0), -2.0);
        // Ties to even at 1 + 2^-11 and 1 + 3*2^-11.
        assert_eq!(round_f16_exact_f32(1.0 + 2f32.powi(-11)), 1.0);
        assert_eq!(
            round_f16_exact_f32(1.0 + 3.0 * 2f32.powi(-11)),
            1.0 + 2f32.powi(-9)
        );
        assert_eq!(round_f16_branchless_f64(1.0 + 2f64.powi(-11)), 1.0);
        assert_eq!(
            round_f16_branchless_f64(1.0 + 3.0 * 2f64.powi(-11)),
            1.0 + 2f64.powi(-9)
        );
        // Subnormal boundary: 2^-24 is smallest positive subnormal, 2^-25 ties to 0.
        assert_eq!(round_f16_exact_f32(2f32.powi(-24)), 2f32.powi(-24));
        assert_eq!(round_f16_exact_f32(2f32.powi(-25)), 0.0);
        assert_eq!(round_f16_branchless_f64(2f64.powi(-24)), 2f64.powi(-24));
        assert_eq!(round_f16_branchless_f64(2f64.powi(-25)), 0.0);
        // Overflow to +inf.
        assert_eq!(round_f16_exact_f32(70000.0), f32::INFINITY);
        // Exact agreement with f16_to_f32(f32_to_f16(v)) on normal values.
        for v in [-12.5f32, -0.05, 0.001, 0.3333, 42.75, 1024.5] {
            let want = f16_to_f32(f32_to_f16(v));
            assert_eq!(round_f16_exact_f32(v), want);
            assert_eq!(round_f16_branchless_f64(f64::from(v)), f64::from(want));
        }
    }

    #[test]
    fn dot_f16_ggml_matches_exact_small_vectors() {
        // 32 elements: all 1.0 * 0.5 = 16.0.
        let w = vec![1.0f32; 32];
        let x = vec![0.5f32; 32];
        assert_eq!(dot_f16_ggml(&w, &x), 16.0);
        // Tail elements (35 total): 16.0 + 3 * 0.25 = 16.75.
        let w2 = vec![1.0f32; 35];
        let mut x2 = vec![0.5f32; 32];
        x2.extend([0.25f32; 3]);
        assert_eq!(dot_f16_ggml(&w2, &x2), 16.75);
    }
}
