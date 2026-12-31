//! Talker LM forward pass, after qwentts.cpp `src/talker-weights.h`,
//! `src/talker-forward.h` and the prompt assembly in `src/prompt-builder.h`.
//!
//! Per layer (pre-norm): RMSNorm, Q/K/V projections, per-head QK-RMSNorm, M-RoPE,
//! KV cache write, causal GQA attention, o_proj, residual, RMSNorm, SwiGLU MLP,
//! residual. After the stack: final RMSNorm and the codec head (logits over the
//! codec vocab). Weights stay Q8_0 under `QMatMul`; everything computes in F32.

use candle_core::{Device, Tensor};

use crate::config::TalkerConfig;
use crate::gguf::GgufFile;
use crate::kv_cache::KvCache;
use crate::nn::{
    dot_f32_ggml, ggml_expf, host_f32, load_dense, load_linear, quantize_rows_q8_0,
    rms_norm_with_gain, swiglu, value_sum_ggml_head, Linear,
};
use crate::prompt::{codec_left, codec_prefill, inner_text_ids, CodecSlot, CodecSpecials};
use crate::rope::{MRope, Position};
use crate::{Error, Result};

/// Text-side special token ids (`qwen3-tts.text.*` in the talker GGUF).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSpecials {
    pub tts_pad_id: u32,
    pub tts_bos_id: u32,
    pub tts_eos_id: u32,
}

impl TextSpecials {
    pub fn from_gguf(gguf: &GgufFile) -> Result<Self> {
        Ok(Self {
            tts_pad_id: gguf.get_u32("qwen3-tts.text.tts_pad_id")?,
            tts_bos_id: gguf.get_u32("qwen3-tts.text.tts_bos_id")?,
            tts_eos_id: gguf.get_u32("qwen3-tts.text.tts_eos_id")?,
        })
    }
}

/// Codec control ids (`qwen3-tts.codec.*` in the talker GGUF).
pub fn codec_specials_from_gguf(gguf: &GgufFile) -> Result<CodecSpecials> {
    Ok(CodecSpecials {
        pad_id: gguf.get_u32("qwen3-tts.codec.pad_id")?,
        bos_id: gguf.get_u32("qwen3-tts.codec.bos_id")?,
        eos_id: gguf.get_u32("qwen3-tts.codec.eos_id")?,
        think_id: gguf.get_u32("qwen3-tts.codec.think_id")?,
        nothink_id: gguf.get_u32("qwen3-tts.codec.nothink_id")?,
        think_bos_id: gguf.get_u32("qwen3-tts.codec.think_bos_id")?,
        think_eos_id: gguf.get_u32("qwen3-tts.codec.think_eos_id")?,
    })
}

/// Codec language id for `name` (case-insensitive). `auto` maps to `None`,
/// matching the prompt builder: the prefill then has no language slot.
pub fn language_id(gguf: &GgufFile, name: &str) -> Result<Option<u32>> {
    let lc = name.to_ascii_lowercase();
    if lc == "auto" {
        return Ok(None);
    }
    let names = gguf.get_string_array("qwen3-tts.codec.language_names")?;
    let ids = gguf.get_u32_array("qwen3-tts.codec.language_ids")?;
    if names.len() != ids.len() {
        return Err(Error::Config("language arrays differ in length".into()));
    }
    names
        .iter()
        .position(|n| *n == lc)
        .map(|i| Some(ids[i]))
        .ok_or_else(|| Error::Config(format!("unknown language '{name}'")))
}

#[derive(Debug)]
enum QkvProj {
    Fused {
        qkv: Linear,
        qo: usize,
        ko: usize,
        vo: usize,
    },
    Split {
        q: Linear,
        k: Linear,
        v: Linear,
    },
}

#[derive(Debug)]
enum GateUpProj {
    Fused {
        gate_up: Linear,
        go: usize,
        uo: usize,
    },
    Split {
        gate: Linear,
        up: Linear,
    },
}

/// Per-layer weights (`talker.blk.{l}.*`).
#[derive(Debug)]
pub struct TalkerLayer {
    input_norm: Vec<f32>,
    post_attn_norm: Vec<f32>,
    qkv: QkvProj,
    o: Linear,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
    gate_up: GateUpProj,
    down: Linear,
}

/// Quantized embedding table kept in compact GGUF layout (`Q4_K`, `Q8_0`, etc.) so huge vocab
/// tables like `talker.text_embd.weight` (`151936 x 2048` = 1.24 GB as F32) stay ~175-330 MB in
/// RAM and dequantize only the ~30 requested token rows per verse on demand.
struct QuantizedEmbedding {
    vocab: usize,
    dim: usize,
    row_bytes: usize,
    dtype: candle_core::quantized::GgmlDType,
    data: Vec<u8>,
    device: Device,
}

impl std::fmt::Debug for QuantizedEmbedding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuantizedEmbedding")
            .field("vocab", &self.vocab)
            .field("dim", &self.dim)
            .field("dtype", &self.dtype)
            .field("bytes", &self.data.len())
            .finish()
    }
}

impl QuantizedEmbedding {
    fn from_qtensor(qt: &candle_core::quantized::QTensor, device: &Device) -> Result<Self> {
        let (vocab, dim) = qt.shape().dims2()?;
        let dtype = qt.dtype();
        let blk = dtype.block_size();
        if dim % blk != 0 {
            return Err(Error::Config(format!(
                "embedding width {dim} not divisible by block_size {blk} for {dtype:?}"
            )));
        }
        let row_bytes = (dim / blk) * dtype.type_size();
        let data = qt.data()?.into_owned();
        if data.len() < vocab * row_bytes {
            return Err(Error::Config(format!(
                "embedding byte size {} < expected {}",
                data.len(),
                vocab * row_bytes
            )));
        }
        Ok(Self {
            vocab,
            dim,
            row_bytes,
            dtype,
            data,
            device: device.clone(),
        })
    }

    fn index_select(&self, ids: &[u32]) -> Result<Tensor> {
        let mut packed = Vec::with_capacity(ids.len() * self.row_bytes);
        for &id in ids {
            let row = id as usize;
            if row >= self.vocab {
                return Err(Error::Config(format!(
                    "text token id {row} out of range for vocab {}",
                    self.vocab
                )));
            }
            let off = row * self.row_bytes;
            packed.extend_from_slice(&self.data[off..off + self.row_bytes]);
        }
        let storage = candle_core::quantized::QStorage::from_data(
            std::borrow::Cow::Owned(packed),
            &Device::Cpu,
            self.dtype,
        )?;
        let qt = candle_core::quantized::QTensor::new(storage, &[ids.len(), self.dim])?;
        Ok(qt.dequantize(&self.device)?)
    }
}

/// All talker weights (`talker.*` tensor names, as in talker-weights.h).
#[derive(Debug)]
pub struct TalkerWeights {
    cfg: TalkerConfig,
    codec_embedding: Tensor,
    text_embedding: QuantizedEmbedding,
    text_fc1: Linear,
    text_fc2: Linear,
    codec_head: Linear,
    norm: Vec<f32>,
    /// Acoustic codec tables `code_pred.codec_embd.{g}` for code groups 1..K
    /// (index `g - 1`). Used for decode inputs and reference-code sums.
    acoustic_embedding: Vec<Tensor>,
    layers: Vec<TalkerLayer>,
}

impl TalkerWeights {
    pub fn load(gguf: &GgufFile, cfg: &TalkerConfig, device: &Device) -> Result<Self> {
        if cfg.num_hidden_layers == 0 || cfg.num_attention_heads % cfg.num_key_value_heads != 0 {
            return Err(Error::Config("invalid talker head layout".into()));
        }
        let codec_embedding = load_dense(gguf, "talker.codec_embd.weight", device)?;
        let text_q = gguf.load_qtensor("talker.text_embd.weight", &Device::Cpu)?;
        let text_embedding = QuantizedEmbedding::from_qtensor(&text_q, device)?;
        let text_fc1 = load_linear(
            gguf,
            "talker.text_proj.fc1.weight",
            Some("talker.text_proj.fc1.bias"),
            device,
        )?;
        let text_fc2 = load_linear(
            gguf,
            "talker.text_proj.fc2.weight",
            Some("talker.text_proj.fc2.bias"),
            device,
        )?;
        let codec_head = load_linear(gguf, "talker.codec_head.weight", None, device)?;
        let norm = host_f32(&load_dense(gguf, "talker.output_norm.weight", device)?)?;
        let mut acoustic_embedding = Vec::new();
        for g in 0..cfg.num_code_groups.saturating_sub(1) {
            acoustic_embedding.push(load_dense(
                gguf,
                &format!("code_pred.codec_embd.{g}.weight"),
                device,
            )?);
        }
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers as usize);
        for l in 0..cfg.num_hidden_layers {
            let p = |s: &str| format!("talker.blk.{l}.{s}");
            let q = load_linear(gguf, &p("attn_q.weight"), None, device)?;
            let k = load_linear(gguf, &p("attn_k.weight"), None, device)?;
            let v = load_linear(gguf, &p("attn_v.weight"), None, device)?;
            let qkv = match (q.cpu_q8_out(), k.cpu_q8_out(), v.cpu_q8_out()) {
                (Some(qo), Some(ko), Some(vo)) => match Linear::concat_cpu_q8(&[&q, &k, &v]) {
                    Some(qkv) => QkvProj::Fused { qkv, qo, ko, vo },
                    None => QkvProj::Split { q, k, v },
                },
                _ => QkvProj::Split { q, k, v },
            };
            let gate = load_linear(gguf, &p("ffn_gate.weight"), None, device)?;
            let up = load_linear(gguf, &p("ffn_up.weight"), None, device)?;
            let gate_up = match (gate.cpu_q8_out(), up.cpu_q8_out()) {
                (Some(go), Some(uo)) => match Linear::concat_cpu_q8(&[&gate, &up]) {
                    Some(gate_up) => GateUpProj::Fused { gate_up, go, uo },
                    None => GateUpProj::Split { gate, up },
                },
                _ => GateUpProj::Split { gate, up },
            };
            layers.push(TalkerLayer {
                input_norm: host_f32(&load_dense(gguf, &p("attn_norm.weight"), device)?)?,
                post_attn_norm: host_f32(&load_dense(gguf, &p("ffn_norm.weight"), device)?)?,
                qkv,
                o: load_linear(gguf, &p("attn_output.weight"), None, device)?,
                q_norm: host_f32(&load_dense(gguf, &p("attn_q_norm.weight"), device)?)?,
                k_norm: host_f32(&load_dense(gguf, &p("attn_k_norm.weight"), device)?)?,
                gate_up,
                down: load_linear(gguf, &p("ffn_down.weight"), None, device)?,
            });
        }
        Ok(Self {
            cfg: cfg.clone(),
            codec_embedding,
            text_embedding,
            text_fc1,
            text_fc2,
            codec_head,
            norm,
            acoustic_embedding,
            layers,
        })
    }

    pub fn config(&self) -> &TalkerConfig {
        &self.cfg
    }
}

/// Output of the codec-side prefill assembly (`prompt-builder.h`, plain layout).
#[derive(Debug)]
pub struct PrefillEmbeds {
    /// `[T_ctx, hidden]` input embeddings for the talker prefill.
    pub input_embed: Tensor,
    /// `[1, hidden]` projected tts_pad, the overlay used once text runs out.
    pub tts_pad_embed: Tensor,
    /// `[T_trailing, hidden]` text overlay, row `t` added to the decode input after frame `t`
    /// (`tts_pad` in non-ICL mode, a single row). Past the last row `tts_pad_embed` is used.
    pub trailing_text_hidden: Tensor,
}

/// Reference clone input for the ICL prefill (`prompt-builder.h`, `icl` branch).
#[derive(Debug, Clone, Copy)]
pub struct IclReference<'a> {
    /// Chat-wrapped reference ids (`prompt::ref_prompt_ids`).
    pub wrapped_ids: &'a [u32],
    /// Reference codes, `[num_code_groups, frames]` group-major (`ref-codes` golden layout).
    pub codes: &'a [u32],
    /// Number of reference frames.
    pub frames: usize,
    /// Speaker x-vector `[hidden]` that replaces the codec row of the speaker slot.
    pub speaker: &'a [f32],
}

/// Result of one forward: `(hidden, logits)`.
/// `hidden` is `[T, hidden]` after the final norm; `logits` is `[vocab]` for the last row.
pub type ForwardOutput = (Tensor, Tensor);

#[derive(Debug)]
pub struct Talker {
    weights: TalkerWeights,
    rope: MRope,
}

/// Sum group-major codec rows without materializing one index tensor,
/// one output and one addition tensor per group. Keep the addition order
/// identical to the model, including copying group zero verbatim.
fn sum_cpu_embeddings(
    semantic: &Tensor,
    acoustic: &[Tensor],
    codes: &[u32],
    frames: usize,
) -> Result<Tensor> {
    let width = semantic.dim(1)?;
    if frames == 0 || width == 0 || codes.len() != (acoustic.len() + 1) * frames {
        return Err(Error::Config("invalid codec embedding shape".into()));
    }
    let mut sum = vec![0.0f32; frames * width];
    for (group, table) in std::iter::once(semantic).chain(acoustic).enumerate() {
        let (storage, layout) = table.storage_and_layout();
        let candle_core::Storage::Cpu(cpu) = &*storage else {
            return Err(Error::Config("expected CPU codec table".into()));
        };
        let (start, end) = layout
            .contiguous_offsets()
            .ok_or_else(|| Error::Config("expected contiguous codec table".into()))?;
        let data = &cpu.as_slice::<f32>()?[start..end];
        let (rows, cols) = table.dims2()?;
        let ids = &codes[group * frames..(group + 1) * frames];
        for (&id, dst) in ids.iter().zip(sum.chunks_exact_mut(width)) {
            if id as usize >= rows || cols != width {
                return Err(Error::Config(format!(
                    "invalid codec row {id} for group {group}"
                )));
            }
            let offset = id as usize * width;
            let src = &data[offset..offset + width];
            if group == 0 {
                dst.copy_from_slice(src);
            } else {
                for (d, s) in dst.iter_mut().zip(src) {
                    *d += s;
                }
            }
        }
    }
    Ok(Tensor::from_vec(sum, (frames, width), &Device::Cpu)?)
}

impl Talker {
    pub fn new(weights: TalkerWeights) -> Result<Self> {
        let cfg = &weights.cfg;
        let rope = MRope::new(
            cfg.head_dim as usize,
            cfg.rope_theta,
            cfg.mrope_section,
            cfg.mrope_interleaved,
        )?;
        Ok(Self { weights, rope })
    }

    pub fn config(&self) -> &TalkerConfig {
        &self.weights.cfg
    }

    /// Projects text ids through the text table and the 2-layer MLP
    /// (`fc1` -> SiLU -> `fc2`), giving `[n, hidden]`.
    pub fn project_text(&self, ids: &[u32]) -> Result<Tensor> {
        let w = &self.weights;
        let emb = w.text_embedding.index_select(ids)?;
        let h = w.text_fc1.forward(&emb)?;
        let h = crate::nn::silu(&h)?;
        w.text_fc2.forward(&h)
    }

    /// Codec-table embeddings for `ids`, giving `[n, hidden]`.
    pub fn codec_embed(&self, ids: &[u32]) -> Result<Tensor> {
        let w = &self.weights;
        let idx = Tensor::from_vec(ids.to_vec(), ids.len(), w.codec_embedding.device())?;
        Ok(w.codec_embedding.index_select(&idx, 0)?)
    }

    /// Acoustic-group table `group` (0-based: code group `group + 1`) for `ids`, `[n, hidden]`.
    pub fn acoustic_embed(&self, group: usize, ids: &[u32]) -> Result<Tensor> {
        let table = self
            .weights
            .acoustic_embedding
            .get(group)
            .ok_or_else(|| Error::Config(format!("no acoustic codec table {group}")))?;
        let idx = Tensor::from_vec(ids.to_vec(), ids.len(), table.device())?;
        Ok(table.index_select(&idx, 0)?)
    }

    pub(crate) fn frame_embeddings(&self, codes: &[u32], frames: usize) -> Result<Tensor> {
        let w = &self.weights;
        if w.codec_embedding.device().is_cpu() {
            return sum_cpu_embeddings(&w.codec_embedding, &w.acoustic_embedding, codes, frames);
        }
        let mut sum = self.codec_embed(&codes[..frames])?;
        for (g, ids) in codes[frames..].chunks_exact(frames).enumerate() {
            sum = (sum + self.acoustic_embed(g, ids)?)?;
        }
        Ok(sum)
    }

    /// ICL clone prefill (`prompt-builder.h`, `icl` branch, no instruct).
    ///
    /// Layout: role text (3) | codec prefill + speaker slot + codec_pad, text stream
    /// tts_pad..tts_bos (n+1) | aligned block of `1 + frames` rows. The block's text
    /// stream is `ref_body ++ utt_body ++ tts_eos`; its codec stream is codec_bos followed
    /// by the 16-group sum of each reference frame. Text rows past the codec length become
    /// `trailing_text_hidden`; a shorter text stream is padded with tts_pad.
    pub fn build_icl_prefill(
        &self,
        prompt_ids: &[u32],
        reference: &IclReference,
        language: Option<u32>,
        codec: &CodecSpecials,
        text: &TextSpecials,
    ) -> Result<PrefillEmbeds> {
        let hidden = self.weights.cfg.hidden_size as usize;
        let groups = self.weights.cfg.num_code_groups as usize;
        if prompt_ids.len() <= 8 || reference.wrapped_ids.len() <= 8 {
            return Err(Error::Config("ICL prompt too short".into()));
        }
        if reference.frames == 0 || reference.codes.len() != groups * reference.frames {
            return Err(Error::Config(
                "ICL reference codes have the wrong shape".into(),
            ));
        }
        if reference.speaker.len() != hidden {
            return Err(Error::Config(
                "speaker embedding has the wrong length".into(),
            ));
        }
        let utt = inner_text_ids(prompt_ids);
        let rf = inner_text_ids(reference.wrapped_ids);
        let frames = reference.frames;

        let special = self.project_text(&[text.tts_bos_id, text.tts_eos_id, text.tts_pad_id])?;
        let (bos, eos, pad) = (
            special.narrow(0, 0, 1)?,
            special.narrow(0, 1, 1)?,
            special.narrow(0, 2, 1)?,
        );
        let device = pad.device().clone();
        let codec_bos = self.codec_embed(&[codec.bos_id])?;

        // Codec prefix: prefill slots, speaker row, codec_pad. Text: tts_pad.., tts_bos last.
        let slots = codec_left(
            &codec_prefill(codec, language, Some(CodecSlot::RefSpeaker)),
            codec,
        );
        let n_left = slots.len();
        let mut rows = Vec::with_capacity(n_left);
        for slot in &slots {
            rows.push(match slot {
                CodecSlot::Token(id) => self.codec_embed(&[*id])?,
                CodecSlot::RefSpeaker => {
                    Tensor::from_slice(reference.speaker, (1, hidden), &device)?
                }
            });
        }
        let text_left = Tensor::cat(&[pad.repeat((n_left - 1, 1))?, bos.clone()], 0)?;
        let left = (Tensor::cat(&rows, 0)? + text_left)?;
        let role = self.project_text(&prompt_ids[0..3])?;

        // Codec stream: codec_bos, then the 16-group sum for each reference frame.
        let sum = self.frame_embeddings(reference.codes, frames)?;
        let codec_stream = Tensor::cat(&[codec_bos, sum], 0)?;

        // Text stream: projected `ref_body ++ utt_body`, then tts_eos.
        let mut text_ids = rf.to_vec();
        text_ids.extend_from_slice(utt);
        let text_lens = text_ids.len() + 1;
        let text_stream = Tensor::cat(&[self.project_text(&text_ids)?, eos], 0)?;
        let t_icl = frames + 1;
        let (aligned, trailing) = if text_lens >= t_icl {
            let aligned = text_stream.narrow(0, 0, t_icl)?;
            let trailing = if text_lens > t_icl {
                text_stream.narrow(0, t_icl, text_lens - t_icl)?
            } else {
                pad.clone()
            };
            (aligned, trailing)
        } else {
            let aligned = Tensor::cat(&[text_stream, pad.repeat((t_icl - text_lens, 1))?], 0)?;
            (aligned, pad.clone())
        };
        let block = (aligned + codec_stream)?;

        let input_embed = Tensor::cat(&[role, left, block], 0)?;
        Ok(PrefillEmbeds {
            input_embed,
            tts_pad_embed: pad,
            trailing_text_hidden: trailing,
        })
    }

    /// Input embeddings for the plain (no reference voice, no speaker) prefill.
    /// `prompt_ids` is the chat-wrapped text (`prompt::text_prompt_ids`), whose
    /// first 3 and last 5 ids are role and wrapper tokens.
    ///
    /// Layout, as in prompt-builder.h:
    /// role text (3) | codec prefill with tts_pad..tts_bos text (n+1) |
    /// utterance text + codec_pad (N) | tts_eos + codec_pad | tts_pad + codec_bos.
    pub fn build_prefill(
        &self,
        prompt_ids: &[u32],
        language: Option<u32>,
        codec: &CodecSpecials,
        text: &TextSpecials,
    ) -> Result<PrefillEmbeds> {
        let n = prompt_ids.len();
        if n <= 8 {
            return Err(Error::Config(format!("prompt too short ({n} ids)")));
        }
        let n_text = n - 8;
        let hidden = self.weights.cfg.hidden_size as usize;

        let special = self.project_text(&[text.tts_bos_id, text.tts_eos_id, text.tts_pad_id])?;
        let (bos, eos, pad) = (
            special.narrow(0, 0, 1)?,
            special.narrow(0, 1, 1)?,
            special.narrow(0, 2, 1)?,
        );
        let codec_pad = self.codec_embed(&[codec.pad_id])?;
        let codec_bos = self.codec_embed(&[codec.bos_id])?;

        let slots = codec_left(&codec_prefill(codec, language, None), codec);
        let mut ids = Vec::with_capacity(slots.len());
        for slot in &slots {
            match slot {
                CodecSlot::Token(id) => ids.push(*id),
                CodecSlot::RefSpeaker => {
                    return Err(Error::Config("plain prefill has no speaker slot".into()))
                }
            }
        }
        let n_left = ids.len();
        // Text stream over the codec-left rows: tts_pad for all but the last, tts_bos last.
        let text_left = Tensor::cat(&[pad.repeat((n_left - 1, 1))?, bos.clone()], 0)?;
        let left = (self.codec_embed(&ids)? + text_left)?;

        let role = self.project_text(&prompt_ids[0..3])?;
        let body = (self.project_text(&prompt_ids[3..3 + n_text])?
            + codec_pad.broadcast_as((n_text, hidden))?)?;
        let eos_row = (eos + &codec_pad)?;
        let final_row = (pad.clone() + &codec_bos)?;

        let input_embed = Tensor::cat(&[role, left, body, eos_row, final_row], 0)?;
        Ok(PrefillEmbeds {
            input_embed,
            tts_pad_embed: pad.clone(),
            trailing_text_hidden: pad,
        })
    }

    /// Prefill: resets `cache` and runs all `embeds` rows at positions `0..T`.
    pub fn prefill(&mut self, embeds: &Tensor, cache: &mut KvCache) -> Result<ForwardOutput> {
        cache.reset();
        let t = embeds.dim(0)?;
        let positions: Vec<Position> = (0..t as u32).map(|p| [p, p, p]).collect();
        self.forward(embeds, &positions, cache)
    }

    /// Prefill suffix `embeds` (`[T, hidden]`) starting at KV position `start`, reusing
    /// positions `0..start` already populated in `cache` from an identical prefix.
    pub fn prefill_from(
        &mut self,
        embeds: &Tensor,
        start: usize,
        cache: &mut KvCache,
    ) -> Result<ForwardOutput> {
        let t = embeds.dim(0)?;
        let positions: Vec<Position> = (start..start + t)
            .map(|p| [p as u32, p as u32, p as u32])
            .collect();
        self.forward(embeds, &positions, cache)
    }

    /// One decode step on `embed` (`[1, hidden]`) at the cache's current length.
    pub fn decode_step(&mut self, embed: &Tensor, cache: &mut KvCache) -> Result<ForwardOutput> {
        let p = cache.len() as u32;
        self.forward(embed, &[[p, p, p]], cache)
    }

    /// Forward over `input` `[T, hidden]` with one position per row, appending
    /// `T` positions to `cache` (which must hold exactly the preceding context).
    pub fn forward(
        &mut self,
        input: &Tensor,
        positions: &[Position],
        cache: &mut KvCache,
    ) -> Result<ForwardOutput> {
        let (out, _) = self.forward_traced(input, positions, cache, &[])?;
        Ok(out)
    }

    /// Like [`Talker::forward`], also returning the hidden state after each layer
    /// listed in `taps` (`[T, hidden]` each, in the order given).
    pub fn forward_traced(
        &mut self,
        input: &Tensor,
        positions: &[Position],
        cache: &mut KvCache,
        taps: &[usize],
    ) -> Result<(ForwardOutput, Vec<Tensor>)> {
        self.forward_inner(input, positions, cache, taps, None)
    }

    /// Like [`Talker::forward`], also returning every intra-layer stage tensor in the
    /// oracle's tap order ([`STAGES_PER_LAYER`] per layer; see `layer_forward`). Debug only.
    pub fn forward_staged(
        &mut self,
        input: &Tensor,
        positions: &[Position],
        cache: &mut KvCache,
    ) -> Result<(ForwardOutput, Vec<Vec<f32>>)> {
        let mut stages = Vec::new();
        let (out, _) = self.forward_inner(input, positions, cache, &[], Some(&mut stages))?;
        Ok((out, stages))
    }

    fn forward_inner(
        &mut self,
        input: &Tensor,
        positions: &[Position],
        cache: &mut KvCache,
        taps: &[usize],
        mut stages: Option<&mut Vec<Vec<f32>>>,
    ) -> Result<(ForwardOutput, Vec<Tensor>)> {
        let cfg = &self.weights.cfg;
        let t = input.dim(0)?;
        if t != positions.len() || t == 0 {
            return Err(Error::Config(format!(
                "forward got {} positions for {t} rows",
                positions.len()
            )));
        }
        let start = cache.len();
        if cache.n_layers() != self.weights.layers.len() {
            return Err(Error::Config("kv cache layer count mismatch".into()));
        }
        let mut x = input.clone();
        let mut tapped = Vec::with_capacity(taps.len());
        for (l, layer) in self.weights.layers.iter().enumerate() {
            x = layer_forward(
                layer,
                &x,
                positions,
                &self.rope,
                cfg,
                cache,
                l,
                start,
                stages.as_deref_mut(),
            )?;
            if taps.contains(&l) {
                tapped.push(x.clone());
            }
        }
        cache.advance(t)?;
        let h = rms_norm_with_gain(&x, &self.weights.norm, cfg.rms_norm_eps)?;
        let last = h.narrow(0, t - 1, 1)?;
        let logits = self.weights.codec_head.forward(&last)?.squeeze(0)?;
        Ok(((h, logits), tapped))
    }
}

/// Intra-layer stage taps per layer, in the oracle's order (`talker-forward.h` `TK_TAP`):
/// attn_norm, q_proj, k_proj, v_proj, q_norm, k_norm, q_rope, k_rope, scores, probs, attn
/// (before o_proj), o_proj, x_attn, ffn_norm, gate, up, silu*up, down, x_out.
pub const STAGES_PER_LAYER: usize = 19;

fn push_stage(stages: &mut Option<&mut Vec<Vec<f32>>>, t: &Tensor) -> Result<()> {
    if let Some(s) = stages.as_deref_mut() {
        s.push(host_f32(t)?);
    }
    Ok(())
}

/// One decoder layer. `start` is the cache length before this forward.
#[allow(clippy::too_many_arguments)]
fn layer_forward(
    layer: &TalkerLayer,
    x: &Tensor,
    positions: &[Position],
    rope: &MRope,
    cfg: &TalkerConfig,
    cache: &KvCache,
    l: usize,
    start: usize,
    mut stages: Option<&mut Vec<Vec<f32>>>,
) -> Result<Tensor> {
    let t = x.dim(0)?;
    let (nq, nkv, hd) = (
        cfg.num_attention_heads as usize,
        cfg.num_key_value_heads as usize,
        cfg.head_dim as usize,
    );
    let eps = cfg.rms_norm_eps;

    let h = rms_norm_with_gain(x, &layer.input_norm, eps)?;
    push_stage(&mut stages, &h)?;
    let (q, k, v) = match &layer.qkv {
        QkvProj::Fused { qkv, qo, ko, vo } => {
            let all = qkv.forward(&h)?;
            let q = all.narrow(1, 0, *qo)?.contiguous()?;
            let k = all.narrow(1, *qo, *ko)?.contiguous()?;
            let v = all.narrow(1, *qo + *ko, *vo)?.contiguous()?;
            (q, k, v)
        }
        QkvProj::Split { q, k, v } => {
            if q.is_cpu_q8() && k.is_cpu_q8() && v.is_cpu_q8() {
                let hv = host_f32(&h)?;
                let hq = quantize_rows_q8_0(&hv, layer.input_norm.len())?;
                (
                    q.forward_q8(&hq, &h)?,
                    k.forward_q8(&hq, &h)?,
                    v.forward_q8(&hq, &h)?,
                )
            } else {
                (q.forward(&h)?, k.forward(&h)?, v.forward(&h)?)
            }
        }
    };
    push_stage(&mut stages, &q)?;
    push_stage(&mut stages, &k)?;
    push_stage(&mut stages, &v)?;
    let q = q.reshape((t, nq, hd))?;
    let k = k.reshape((t, nkv, hd))?;
    let v = v.reshape((t, nkv, hd))?;
    let q = rms_norm_with_gain(&q, &layer.q_norm, eps)?;
    let k = rms_norm_with_gain(&k, &layer.k_norm, eps)?;
    push_stage(&mut stages, &q)?;
    push_stage(&mut stages, &k)?;
    let q = rope.apply(&q, positions)?;
    let k = rope.apply(&k, positions)?;
    push_stage(&mut stages, &q)?;
    push_stage(&mut stages, &k)?;

    // Cache layout is [heads, T, hd].
    let k_c = k.transpose(0, 1)?.contiguous()?;
    let v_c = v.transpose(0, 1)?.contiguous()?;
    cache.write(l, &k_c, &v_c)?;
    let total = start + t;
    let q_h = q.transpose(0, 1)?.contiguous()?;
    // Read the cache in place on the CPU; the copying view is only the non-CPU fallback.
    let in_place = cache.with_host_layer(l, |k, v, stride| -> Result<Vec<f32>> {
        let qv = host_f32(&q_h)?;
        let shape = Shape {
            nq,
            t,
            hd,
            group: nq / nkv,
            start,
            stride,
            total,
        };
        Ok(attention_core(&qv, k, v, &shape, stages.as_deref_mut()))
    })?;
    let attn = match in_place {
        Some(out) => Tensor::from_vec(out?, (nq, t, hd), q.device())?,
        None => {
            let (k_all, v_all) = cache.view(l, total)?;
            attention(&q_h, &k_all, &v_all, nq / nkv, start, stages.as_deref_mut())?
        }
    };
    let attn = attn.transpose(0, 1)?.contiguous()?.reshape((t, nq * hd))?;
    push_stage(&mut stages, &attn)?;
    let o = layer.o.forward(&attn)?;
    push_stage(&mut stages, &o)?;
    let x = (x + o)?;
    push_stage(&mut stages, &x)?;

    let h2 = rms_norm_with_gain(&x, &layer.post_attn_norm, eps)?;
    push_stage(&mut stages, &h2)?;
    let (gate, up) = match &layer.gate_up {
        GateUpProj::Fused { gate_up, go, uo } => {
            let all = gate_up.forward(&h2)?;
            let gate = all.narrow(1, 0, *go)?.contiguous()?;
            let up = all.narrow(1, *go, *uo)?.contiguous()?;
            (gate, up)
        }
        GateUpProj::Split { gate, up } => {
            if gate.is_cpu_q8() && up.is_cpu_q8() {
                let h2v = host_f32(&h2)?;
                let h2q = quantize_rows_q8_0(&h2v, layer.post_attn_norm.len())?;
                (gate.forward_q8(&h2q, &h2)?, up.forward_q8(&h2q, &h2)?)
            } else {
                (gate.forward(&h2)?, up.forward(&h2)?)
            }
        }
    };
    push_stage(&mut stages, &gate)?;
    push_stage(&mut stages, &up)?;
    let mlp = swiglu(&gate, &up)?;
    push_stage(&mut stages, &mlp)?;
    let down = layer.down.forward(&mlp)?;
    push_stage(&mut stages, &down)?;
    let out = (x + down)?;
    push_stage(&mut stages, &out)?;
    Ok(out)
}

/// Causal GQA attention in the arithmetic order of the oracle's F32 chain
/// (`talker_attn_f32`, ggml CPU kernels on arm64):
/// - QK^T: `ggml_vec_dot_f32` over `head_dim`, then `scores * (1/sqrt(hd))`.
/// - softmax (`ggml_compute_forward_soft_max_f32`): max over the row, `ggml_v_expf`
///   of `s - max`, sums of exp in chunks of four (`vaddvq`) accumulated in f64, then
///   every probability times `(f32)(1/sum)`. Keys past the causal limit are `-inf`
///   (exp 0), so the padded window adds nothing and only the chunk grid matters.
/// - softmax * V: `mul_mat(vt, probs)` over the padded window is `ggml_vec_dot_f32` (four
///   4-lane accumulators per 16 keys, `x0+=x2; x1+=x3; x0+=x1`, pairwise horizontal add), see
///   [`value_sum_ggml`]. Masked keys have probability 0, so the pad length does not matter.
///
/// `q` is `[nq, T, hd]`, `k`/`v` are `[nkv, S, hd]` with `S = start + T`. Query row
/// `i` may see keys `0..=start+i`. Query head `h` reads kv head `h / group`.
fn attention(
    q: &Tensor,
    k: &Tensor,
    v: &Tensor,
    group: usize,
    start: usize,
    stages: Option<&mut Vec<Vec<f32>>>,
) -> Result<Tensor> {
    let (nq, t, hd) = q.dims3()?;
    let (_nkv, s, _) = k.dims3()?;
    let qv = host_f32(q)?;
    let kv = host_f32(k)?;
    let vv = host_f32(v)?;
    let shape = Shape {
        nq,
        t,
        hd,
        group,
        start,
        stride: s,
        total: s,
    };
    let out = attention_core(&qv, &kv, &vv, &shape, stages);
    Ok(Tensor::from_vec(out, (nq, t, hd), q.device())?)
}

/// Attention geometry. Keys/values are `[kv_heads][stride][hd]` with `total` valid rows.
struct Shape {
    nq: usize,
    t: usize,
    hd: usize,
    group: usize,
    start: usize,
    stride: usize,
    total: usize,
}

/// Causal attention over host slices, in the oracle's exact reduction order (see
/// `attend_row`). Heads are independent, so without debug taps they run in parallel and give
/// bit-identical results to the sequential order.
fn attention_core(
    qv: &[f32],
    kv: &[f32],
    vv: &[f32],
    sh: &Shape,
    stages: Option<&mut Vec<Vec<f32>>>,
) -> Vec<f32> {
    let Shape { nq, t, hd, .. } = *sh;
    let mut out = vec![0f32; nq * t * hd];
    match stages {
        None => {
            use rayon::prelude::*;
            out.par_chunks_mut(t * hd)
                .enumerate()
                .for_each(|(h, head_out)| {
                    for i in 0..t {
                        attend_row(qv, kv, vv, sh, h, i, &mut head_out[i * hd..(i + 1) * hd]);
                    }
                });
        }
        Some(st) => {
            let s = sh.total;
            let mut raw_scores = vec![0f32; nq * t * s];
            let mut probs = vec![0f32; nq * t * s];
            for h in 0..nq {
                for i in 0..t {
                    let dst = &mut out[(h * t + i) * hd..(h * t + i + 1) * hd];
                    let (dots, p) = attend_row(qv, kv, vv, sh, h, i, dst);
                    let o = (h * t + i) * s;
                    raw_scores[o..o + dots.len()].copy_from_slice(&dots);
                    probs[o..o + p.len()].copy_from_slice(&p);
                }
            }
            st.push(raw_scores);
            st.push(probs);
        }
    }
    out
}

/// One query row of head `h`: scores, ggml softmax, value sum into `dst`. Returns the raw
/// scores and probabilities for debug taps.
fn attend_row(
    qv: &[f32],
    kv: &[f32],
    vv: &[f32],
    sh: &Shape,
    h: usize,
    i: usize,
    dst: &mut [f32],
) -> (Vec<f32>, Vec<f32>) {
    let Shape {
        t,
        hd,
        group,
        start,
        stride,
        ..
    } = *sh;
    let scale = 1.0f32 / (hd as f32).sqrt();
    let kvh = h / group;
    let allowed = start + i + 1;
    let qrow = &qv[(h * t + i) * hd..(h * t + i + 1) * hd];
    let dots: Vec<f32> = (0..allowed)
        .map(|key| {
            let krow = &kv[(kvh * stride + key) * hd..(kvh * stride + key + 1) * hd];
            dot_f32_ggml(qrow, krow)
        })
        .collect();
    let mut p: Vec<f32> = dots.iter().map(|d| d * scale).collect();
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
    let v_head = &vv[kvh * stride * hd..(kvh * stride + allowed) * hd];
    value_sum_ggml_head(&p, v_head, hd, dst);
    (dots, p)
}

#[cfg(test)]
mod embedding_tests {
    use super::*;

    #[test]
    fn cpu_codec_sum_preserves_group_order_and_checks_bounds() -> Result<()> {
        let semantic = Tensor::new(&[[9.0f32, 9.0], [1.0e20, 2.0], [3.0, 4.0]], &Device::Cpu)?
            .narrow(0, 1, 2)?;
        let a = Tensor::new(&[[-1.0e20f32, 3.0], [2.0, 1.0]], &Device::Cpu)?;
        let b = Tensor::new(&[[1.0f32, 4.0], [2.0, 5.0]], &Device::Cpu)?;
        let tables = [a, b];
        let sum = sum_cpu_embeddings(&semantic, &tables, &[1, 0, 1, 0, 0, 1], 2)?;
        assert_eq!(sum.to_vec2::<f32>()?, vec![vec![6.0, 9.0], vec![2.0, 10.0]]);
        assert!(sum_cpu_embeddings(&semantic, &tables, &[1, 2, 0], 1).is_err());
        Ok(())
    }
}
