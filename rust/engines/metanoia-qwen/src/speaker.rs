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
//! ggml-style mean as sum times 1/n, softmax as exp times 1/sum). Matmul partial
//! sums use [`crate::mel::dot`], not ggml's SIMD reduction order.

use candle_core::Device;

use crate::audio::WavAudio;
use crate::gguf::GgufFile;
use crate::mel::{reflect_pad_1d, MelConstants, SPEAKER_MEL};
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
}

fn cfg_err(msg: impl Into<String>) -> Error {
    Error::Config(format!("speaker encoder: {}", msg.into()))
}

fn load_f32(g: &GgufFile, name: &str) -> Result<(Vec<usize>, Vec<f32>)> {
    let t = g
        .load_qtensor(name, &Device::Cpu)?
        .dequantize(&Device::Cpu)?;
    let dims = t.dims().to_vec();
    let v = t.flatten_all()?.to_vec1::<f32>()?;
    Ok((dims, v))
}

impl Conv1d {
    /// Loads `{prefix}.weight` (candle dims `[oc, ic, k]`) and `{prefix}.bias`.
    fn load(g: &GgufFile, prefix: &str) -> Result<Self> {
        let (wd, w) = load_f32(g, &format!("{prefix}.weight"))?;
        let (bd, b) = load_f32(g, &format!("{prefix}.bias"))?;
        let [oc, ic, k] = wd[..] else {
            return Err(cfg_err(format!("{prefix}.weight is not 3-D")));
        };
        if bd != [oc] {
            return Err(cfg_err(format!("{prefix}.bias shape {bd:?} != [{oc}]")));
        }
        Ok(Self { w, b, k, ic, oc })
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
        let mut col = vec![0f32; t_len * kic];
        for t in 0..t_len {
            for kk in 0..k {
                let s = reflect_index(t + kk * dil, pad, t_len);
                let src = &x[s * ic..(s + 1) * ic];
                let dst = &mut col[t * kic..(t + 1) * kic];
                for (c, &v) in src.iter().enumerate() {
                    dst[kk + k * c] = v;
                }
            }
        }
        let mut out = vec![0f32; t_len * oc];
        for t in 0..t_len {
            let row = &col[t * kic..(t + 1) * kic];
            for o in 0..oc {
                out[t * oc + o] = crate::mel::dot(&self.w[o * kic..(o + 1) * kic], row) + self.b[o];
            }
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

/// Per-channel mean over time, as ggml computes it: sum, then times `1/T`.
fn mean_over_time(x: &[f32], t_len: usize, c: usize) -> Vec<f32> {
    let inv = 1.0f32 / t_len as f32;
    let mut sum = vec![0f32; c];
    for t in 0..t_len {
        for (s, &v) in sum.iter_mut().zip(&x[t * c..(t + 1) * c]) {
            *s += v;
        }
    }
    for s in &mut sum {
        *s *= inv;
    }
    sum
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
        let inv_t = 1.0f32 / t_len as f32;
        let mean = mean_over_time(x, t_len, c);
        let mut var = vec![0f32; c];
        for t in 0..t_len {
            for ch in 0..c {
                let d = x[t * c + ch] - mean[ch];
                var[ch] += d * d;
            }
        }
        let std: Vec<f32> = var.iter().map(|&v| (v * inv_t + 1e-12).sqrt()).collect();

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

        // Softmax over time for each channel: exp(v - max) * (1 / sum).
        let a_c = self.asp_conv.oc;
        for ch in 0..a_c {
            let max = (0..t_len)
                .map(|t| a[t * a_c + ch])
                .fold(f32::NEG_INFINITY, f32::max);
            let mut sum = 0f32;
            for t in 0..t_len {
                let e = (a[t * a_c + ch] - max).exp();
                a[t * a_c + ch] = e;
                sum += e;
            }
            let inv = 1.0f32 / sum;
            for t in 0..t_len {
                a[t * a_c + ch] *= inv;
            }
        }
        let w = a;

        // Weighted mean and std, using the same sum * (1/T) * T chain as ggml.
        let scale_t = t_len as f32;
        let mut wmean = vec![0f32; c];
        for t in 0..t_len {
            for ch in 0..c {
                wmean[ch] += w[t * c + ch] * x[t * c + ch];
            }
        }
        for m in &mut wmean {
            *m = (*m * inv_t) * scale_t;
        }
        let mut wvar = vec![0f32; c];
        for t in 0..t_len {
            for ch in 0..c {
                let d = x[t * c + ch] - wmean[ch];
                wvar[ch] += w[t * c + ch] * (d * d);
            }
        }
        let mut out = Vec::with_capacity(2 * c);
        out.extend_from_slice(&wmean);
        out.extend(wvar.iter().map(|&v| ((v * inv_t) * scale_t + 1e-12).sqrt()));
        Ok(out)
    }
}

/// Convenience: embedding of a WAV already decoded with [`crate::audio::parse_wav`]
/// (resampled to 24 kHz and downmixed as in the C++ reference).
pub fn embed_wav(enc: &SpeakerEncoder, wav: &WavAudio) -> Result<Vec<f32>> {
    enc.embed(&crate::audio::to_mono_at(wav, SPEAKER_SAMPLE_RATE)?)
}
