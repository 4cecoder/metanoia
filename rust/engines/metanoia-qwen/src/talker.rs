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
    dot_f32_ggml, ggml_expf, host_f32, load_dense, load_linear, rms_norm, swiglu, Linear,
};
use crate::prompt::{codec_left, codec_prefill, CodecSlot, CodecSpecials};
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

/// Per-layer weights (`talker.blk.{l}.*`).
#[derive(Debug)]
pub struct TalkerLayer {
    input_norm: Tensor,
    post_attn_norm: Tensor,
    q: Linear,
    k: Linear,
    v: Linear,
    o: Linear,
    q_norm: Tensor,
    k_norm: Tensor,
    gate: Linear,
    up: Linear,
    down: Linear,
}

/// All talker weights (`talker.*` tensor names, as in talker-weights.h).
#[derive(Debug)]
pub struct TalkerWeights {
    cfg: TalkerConfig,
    codec_embedding: Tensor,
    text_embedding: Tensor,
    text_fc1: Linear,
    text_fc2: Linear,
    codec_head: Linear,
    norm: Tensor,
    layers: Vec<TalkerLayer>,
}

impl TalkerWeights {
    pub fn load(gguf: &GgufFile, cfg: &TalkerConfig, device: &Device) -> Result<Self> {
        if cfg.num_hidden_layers == 0 || cfg.num_attention_heads % cfg.num_key_value_heads != 0 {
            return Err(Error::Config("invalid talker head layout".into()));
        }
        let codec_embedding = load_dense(gguf, "talker.codec_embd.weight", device)?;
        let text_embedding = load_dense(gguf, "talker.text_embd.weight", device)?;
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
        let norm = load_dense(gguf, "talker.output_norm.weight", device)?;
        let mut layers = Vec::with_capacity(cfg.num_hidden_layers as usize);
        for l in 0..cfg.num_hidden_layers {
            let p = |s: &str| format!("talker.blk.{l}.{s}");
            layers.push(TalkerLayer {
                input_norm: load_dense(gguf, &p("attn_norm.weight"), device)?,
                post_attn_norm: load_dense(gguf, &p("ffn_norm.weight"), device)?,
                q: load_linear(gguf, &p("attn_q.weight"), None, device)?,
                k: load_linear(gguf, &p("attn_k.weight"), None, device)?,
                v: load_linear(gguf, &p("attn_v.weight"), None, device)?,
                o: load_linear(gguf, &p("attn_output.weight"), None, device)?,
                q_norm: load_dense(gguf, &p("attn_q_norm.weight"), device)?,
                k_norm: load_dense(gguf, &p("attn_k_norm.weight"), device)?,
                gate: load_linear(gguf, &p("ffn_gate.weight"), None, device)?,
                up: load_linear(gguf, &p("ffn_up.weight"), None, device)?,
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
    /// `[1, hidden]` trailing overlay for the first generation step (tts_pad in non-ICL mode).
    pub trailing_text_hidden: Tensor,
}

/// Result of one forward: `(hidden, logits)`.
/// `hidden` is `[T, hidden]` after the final norm; `logits` is `[vocab]` for the last row.
pub type ForwardOutput = (Tensor, Tensor);

#[derive(Debug)]
pub struct Talker {
    weights: TalkerWeights,
    rope: MRope,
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
        let device = w.text_embedding.device();
        let idx = Tensor::from_vec(ids.to_vec(), ids.len(), device)?;
        let emb = w.text_embedding.index_select(&idx, 0)?;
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
            x = layer_forward(layer, &x, positions, &self.rope, cfg, cache, l, start)?;
            if taps.contains(&l) {
                tapped.push(x.clone());
            }
        }
        cache.advance(t)?;
        let h = rms_norm(&x, &self.weights.norm, cfg.rms_norm_eps)?;
        let last = h.narrow(0, t - 1, 1)?;
        let logits = self.weights.codec_head.forward(&last)?.squeeze(0)?;
        Ok(((h, logits), tapped))
    }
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
) -> Result<Tensor> {
    let t = x.dim(0)?;
    let (nq, nkv, hd) = (
        cfg.num_attention_heads as usize,
        cfg.num_key_value_heads as usize,
        cfg.head_dim as usize,
    );
    let eps = cfg.rms_norm_eps;

    let h = rms_norm(x, &layer.input_norm, eps)?;
    let q = layer.q.forward(&h)?.reshape((t, nq, hd))?;
    let k = layer.k.forward(&h)?.reshape((t, nkv, hd))?;
    let v = layer.v.forward(&h)?.reshape((t, nkv, hd))?;
    let q = rms_norm(&q, &layer.q_norm, eps)?;
    let k = rms_norm(&k, &layer.k_norm, eps)?;
    let q = rope.apply(&q, positions)?;
    let k = rope.apply(&k, positions)?;

    // Cache layout is [heads, T, hd].
    let k_c = k.transpose(0, 1)?.contiguous()?;
    let v_c = v.transpose(0, 1)?.contiguous()?;
    cache.write(l, &k_c, &v_c)?;
    let total = start + t;
    let (k_all, v_all) = cache.view(l, total)?;

    let attn = attention(
        &q.transpose(0, 1)?.contiguous()?,
        &k_all,
        &v_all,
        nq / nkv,
        start,
    )?;
    let attn = attn.transpose(0, 1)?.contiguous()?.reshape((t, nq * hd))?;
    let x = (x + layer.o.forward(&attn)?)?;

    let h2 = rms_norm(&x, &layer.post_attn_norm, eps)?;
    let mlp = swiglu(&layer.gate.forward(&h2)?, &layer.up.forward(&h2)?)?;
    Ok((x + layer.down.forward(&mlp)?)?)
}

/// Causal GQA attention in the arithmetic order of the oracle's F32 chain
/// (`talker_attn_f32`, ggml CPU kernels on arm64):
/// - QK^T: `ggml_vec_dot_f32` over `head_dim`, then `scores * (1/sqrt(hd))`.
/// - softmax (`ggml_compute_forward_soft_max_f32`): max over the row, `ggml_v_expf`
///   of `s - max`, sums of exp in chunks of four (`vaddvq`) accumulated in f64, then
///   every probability times `(f32)(1/sum)`. Keys past the causal limit are `-inf`
///   (exp 0), so the padded window adds nothing and only the chunk grid matters.
/// - softmax * V: llamafile tinyBLAS, four lanes fed by keys `k % 4`, fused
///   multiply-add in key order, reduced as `(l0 + l1) + (l2 + l3)`.
///
/// `q` is `[nq, T, hd]`, `k`/`v` are `[nkv, S, hd]` with `S = start + T`. Query row
/// `i` may see keys `0..=start+i`. Query head `h` reads kv head `h / group`.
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
            for (d, o) in dst.iter_mut().enumerate() {
                let mut acc = [0f32; 4];
                for (key, &w) in p.iter().enumerate() {
                    let val = vv[(kvh * s + key) * hd + d];
                    acc[key % 4] = w.mul_add(val, acc[key % 4]);
                }
                *o = (acc[0] + acc[1]) + (acc[2] + acc[3]);
            }
        }
    }
    Ok(Tensor::from_vec(out, (nq, t, hd), q.device())?)
}
