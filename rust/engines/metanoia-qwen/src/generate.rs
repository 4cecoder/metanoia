//! Talker generation loop pieces: next-frame input embedding and a teacher-forced
//! stepper. Ports the frame post of `pipeline-tts.cpp` (`tts_engine_step`: c0 sampling,
//! subsequence counter, `prev_ids` / `prev_overlay`) and the decode input of
//! `talker-forward.h` (`talker_forward_decode`).
//!
//! Teacher forcing: the talker is run step by step, but after each step the next input
//! is built from the golden frame codes instead of the sampled ones. Logits, sampling
//! and the Philox subsequence schedule are unchanged, so each step is a local check.

use std::time::{Duration, Instant};

use candle_core::Tensor;

use crate::kv_cache::KvCache;
use crate::prompt::CodecSpecials;
use crate::sampling::{apply_suppress, sample_top_k_p, TalkerParams};
use crate::talker::{PrefillEmbeds, Talker};
use crate::{Error, Result};

/// Codec groups per frame (1 semantic + 15 acoustic) for the 12 Hz talker.
pub const FRAME_CODES: usize = 16;

/// Size of the codec-side suppression tail `[vocab - 1024, vocab)` (pipeline-tts.cpp).
pub const SUPPRESS_TAIL: usize = 1024;

/// Philox subsequence for the talker c0 draw of `step`.
///
/// Each frame consumes one talker draw and `num_code_groups - 1` code-predictor draws
/// (`s.subseq_counter += num_codebooks - 1`), so the talker draw of frame `t` is at
/// `t * num_code_groups`, which is `16 t` for this model. The counter starts at 0 at
/// prefill, so step 0 uses subsequence 0.
pub fn c0_subseq(step: usize, num_code_groups: usize) -> i64 {
    step as i64 * num_code_groups as i64
}

/// Borrowed pieces the next-frame embedding needs: the talker tables and the overlay rows.
#[derive(Debug, Clone, Copy)]
pub struct OverlayCtx<'a> {
    pub talker: &'a Talker,
    /// `[T_trailing, hidden]` trailing text rows (`PrefillEmbeds::trailing_text_hidden`).
    pub trailing: &'a Tensor,
    /// `[1, hidden]` tts_pad row (`PrefillEmbeds::tts_pad_embed`).
    pub tts_pad: &'a Tensor,
}

impl<'a> OverlayCtx<'a> {
    pub fn from_prefill(talker: &'a Talker, prefill: &'a PrefillEmbeds) -> Self {
        Self {
            talker,
            trailing: &prefill.trailing_text_hidden,
            tts_pad: &prefill.tts_pad_embed,
        }
    }
}

/// Decode input for the frame `frame_codes` produced at frame index `step`:
/// `codec_embd[c0] + sum_{g=1..15} code_pred.codec_embd[g-1][codes[g]] + overlay(step)`,
/// summed in that order (the ggml graph adds in the same order). The overlay is
/// `trailing[step]` while `step` is inside the trailing rows, `tts_pad` afterwards.
/// Returns `[1, hidden]`.
pub fn next_input_embedding(
    frame_codes: &[u32; FRAME_CODES],
    step: usize,
    ctx: &OverlayCtx,
) -> Result<Tensor> {
    let talker = ctx.talker;
    let mut x = talker.codec_embed(&frame_codes[0..1])?;
    for g in 1..FRAME_CODES {
        let part = talker.acoustic_embed(g - 1, &frame_codes[g..g + 1])?;
        x = (x + part)?;
    }
    let trailing_rows = ctx.trailing.dim(0)?;
    let overlay = if step < trailing_rows {
        ctx.trailing.narrow(0, step, 1)?
    } else {
        ctx.tts_pad.clone()
    };
    Ok((x + overlay)?)
}

/// Sampler and model settings shared by every step of a run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunConfig {
    pub seed: i64,
    pub params: TalkerParams,
    pub codec: CodecSpecials,
}

/// One teacher-forced step.
#[derive(Debug, Clone)]
pub struct StepRecord {
    pub step: usize,
    /// Golden semantic code for this step.
    pub golden: u32,
    /// Semantic code sampled from the Rust logits.
    pub sampled: u32,
    /// Rank of `golden` in the suppressed logits (0 = largest, ties not counted).
    pub golden_rank: usize,
    /// Indices of the 5 largest suppressed logits, descending.
    pub top5: [usize; 5],
    /// Suppressed logits before repetition penalty and temperature `[vocab]`.
    pub logits: Vec<f32>,
    /// Post-norm hidden state of the last position that produced `logits` `[hidden]`.
    pub hidden: Vec<f32>,
    /// Wall time of the forward pass (prefill or decode) plus sampling.
    pub elapsed: Duration,
}

/// Result of a teacher-forced run.
#[derive(Debug, Clone)]
pub struct TeacherForcedOutput {
    /// One record per golden frame.
    pub steps: Vec<StepRecord>,
    /// Semantic code sampled one step past the last golden frame (the stop check). Equal to
    /// the codec EOS id when the run reproduces the oracle's stop.
    pub terminal_sampled: u32,
    /// Wall time of prefill.
    pub prefill_elapsed: Duration,
}

/// Teacher-forced talker run over a golden code matrix.
#[derive(Debug)]
pub struct TeacherForcedRun<'a> {
    talker: &'a mut Talker,
    cfg: RunConfig,
}

impl<'a> TeacherForcedRun<'a> {
    pub fn new(talker: &'a mut Talker, cfg: RunConfig) -> Self {
        Self { talker, cfg }
    }

    /// Prefill, then for each golden frame `t`: logits (prefill for `t = 0`, otherwise
    /// decode of the golden frame `t - 1`), suppression, sampling with
    /// `c0_subseq(t)`, record. The repetition history is the golden semantic codes so far.
    pub fn run(
        &mut self,
        prefill: &PrefillEmbeds,
        golden: &[[u32; FRAME_CODES]],
    ) -> Result<TeacherForcedOutput> {
        let groups = self.talker.config().num_code_groups as usize;
        if groups != FRAME_CODES {
            return Err(Error::Config(format!(
                "teacher forcing needs {FRAME_CODES} code groups, model has {groups}"
            )));
        }
        if golden.is_empty() {
            return Err(Error::Config("no golden frames".into()));
        }
        let eos = self.cfg.codec.eos_id as usize;
        let t_ctx = prefill.input_embed.dim(0)?;
        let n = golden.len();
        let cfg = self.talker.config().clone();
        let mut cache = KvCache::new(
            cfg.num_hidden_layers as usize,
            cfg.num_key_value_heads as usize,
            cfg.head_dim as usize,
            t_ctx + n + 1,
            prefill.input_embed.device(),
        )?;

        let started = Instant::now();
        let (mut hidden_t, mut logits_t) = self.talker.prefill(&prefill.input_embed, &mut cache)?;
        let prefill_elapsed = started.elapsed();

        let mut steps = Vec::with_capacity(n);
        let mut history: Vec<i32> = Vec::with_capacity(n);
        let mut terminal_sampled = 0u32;
        for t in 0..=n {
            let started = Instant::now();
            if t > 0 {
                let ctx = OverlayCtx::from_prefill(self.talker, prefill);
                let embed = next_input_embedding(&golden[t - 1], t - 1, &ctx)?;
                let (h, lg) = self.talker.decode_step(&embed, &mut cache)?;
                hidden_t = h;
                logits_t = lg;
            }
            let mut raw: Vec<f32> = logits_t.to_vec1()?;
            let vocab = raw.len();
            let lo = vocab.saturating_sub(SUPPRESS_TAIL) as i64;
            apply_suppress(&mut raw, lo, vocab as i64, Some(eos));
            let mut work = raw.clone();
            let draw = sample_top_k_p(
                &mut work,
                &self.cfg.params,
                &history,
                self.cfg.seed,
                c0_subseq(t, groups),
            );
            let sampled = draw.token as u32;
            if t == n {
                terminal_sampled = sampled;
                break;
            }
            let golden_c0 = golden[t][0];
            let top5 = top_k_indices(&raw);
            let golden_val = raw
                .get(golden_c0 as usize)
                .copied()
                .unwrap_or(f32::NEG_INFINITY);
            let golden_rank = raw.iter().filter(|&&v| v > golden_val).count();
            let hidden: Vec<f32> = hidden_t
                .narrow(0, hidden_t.dim(0)? - 1, 1)?
                .flatten_all()?
                .to_vec1()?;
            steps.push(StepRecord {
                step: t,
                golden: golden_c0,
                sampled,
                golden_rank,
                top5,
                logits: raw,
                hidden,
                elapsed: started.elapsed(),
            });
            history.push(golden_c0 as i32);
        }
        Ok(TeacherForcedOutput {
            steps,
            terminal_sampled,
            prefill_elapsed,
        })
    }
}

/// Indices of the `k` largest values, descending (ties keep ascending index order).
pub fn top_k_indices(logits: &[f32]) -> [usize; 5] {
    let mut idx: Vec<usize> = (0..logits.len()).collect();
    idx.sort_by(|&a, &b| logits[b].total_cmp(&logits[a]));
    let mut out = [0usize; 5];
    for (slot, i) in out.iter_mut().zip(idx) {
        *slot = i;
    }
    out
}
