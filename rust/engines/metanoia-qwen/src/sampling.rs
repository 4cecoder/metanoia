//! Token sampling: 1:1 port of qwentts.cpp `src/sampling.h` (talker c0) and the
//! sub-talker tail of `src/sampling-graph.h` (code predictor, codes 1..15).
//!
//! Two draw orders exist upstream and both are kept:
//! - Talker ([`sample_top_k_p`]): repetition penalty -> temperature -> top-k ->
//!   top-p -> exp -> CDF in vocabulary index order against `u * sum`.
//! - Sub-talker ([`sample_sub`]): temperature (divide) -> descending sort ->
//!   top-k / top-p masks -> softmax -> CDF in sorted order against `u`.
//!
//! Uniforms come from [`crate::philox`]. Float ops are f32 throughout, in the same
//! operation order as the C++ (reciprocal multiply for talker temperature, true
//! division for the sub-talker).
//!
//! Known tie-breaking deviation: the C++ top-p `std::sort` is unstable, so equal
//! probabilities may order differently. Here ties keep ascending index order.
//! This only matters for exact probability ties at the nucleus boundary.

use crate::philox::uniform_at;

/// Talker chain controls (`--temp`, `--top-k`, `--top-p`, `--rep-pen`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TalkerParams {
    pub temperature: f32,
    pub top_k: i32,
    pub top_p: f32,
    pub repetition_penalty: f32,
}

/// Sub-talker chain controls (`--sub-temp`, `--sub-top-k`, `--sub-top-p`). No repetition penalty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubParams {
    pub temperature: f32,
    pub top_k: i32,
    pub top_p: f32,
}

/// Result of one talker draw. `u` is `-1` on the greedy path (no draw consumed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draw {
    pub token: usize,
    pub u: f32,
}

/// Masks `logits[lo..hi)` to `-inf` except index `keep` (C++ `apply_suppress`).
/// Bounds are clamped to `[0, V)` like the C++ code.
pub fn apply_suppress(logits: &mut [f32], lo: i64, hi: i64, keep: Option<usize>) {
    let v = logits.len() as i64;
    let lo = lo.max(0);
    let hi = hi.min(v);
    for i in lo..hi {
        let i = i as usize;
        if Some(i) == keep {
            continue;
        }
        if let Some(slot) = logits.get_mut(i) {
            *slot = f32::NEG_INFINITY;
        }
    }
}

/// HF repetition penalty over unique history tokens: `s < 0 -> s * p`, else `s / p`.
/// Each token is penalized once, regardless of how often it occurs in history.
pub fn apply_repetition_penalty(logits: &mut [f32], history: &[i32], penalty: f32) {
    if penalty == 1.0 || history.is_empty() {
        return;
    }
    let mut seen = vec![false; logits.len()];
    for &tok in history {
        let Ok(t) = usize::try_from(tok) else {
            continue;
        };
        let Some(flag) = seen.get_mut(t) else {
            continue;
        };
        if *flag {
            continue;
        }
        *flag = true;
        if let Some(s) = logits.get_mut(t) {
            *s = if *s < 0.0 { *s * penalty } else { *s / penalty };
        }
    }
}

/// Index of the first maximum (C++ `std::max_element`).
pub fn argmax(logits: &[f32]) -> usize {
    let mut best = 0usize;
    let mut best_v = f32::NEG_INFINITY;
    for (i, &v) in logits.iter().enumerate() {
        if i == 0 || v > best_v {
            best = i;
            best_v = v;
        }
    }
    best
}

/// Talker sampler (C++ `sample_top_k_p`). Mutates `logits` in place.
///
/// `temperature <= 0` returns the argmax with no penalty and no draw. Otherwise
/// the chain runs and one Philox uniform from `(seed, subseq, ctr 0)` picks the token.
pub fn sample_top_k_p(
    logits: &mut [f32],
    p: &TalkerParams,
    history: &[i32],
    seed: i64,
    subseq: i64,
) -> Draw {
    if logits.is_empty() {
        return Draw { token: 0, u: -1.0 };
    }
    if p.temperature <= 0.0 {
        return Draw {
            token: argmax(logits),
            u: -1.0,
        };
    }
    let v = logits.len();
    apply_repetition_penalty(logits, history, p.repetition_penalty);

    let inv_temp = 1.0_f32 / p.temperature;
    for l in logits.iter_mut() {
        *l *= inv_temp;
    }

    // top-k: keep every logit >= the k-th largest (ties at the cutoff survive).
    if p.top_k > 0 && (p.top_k as usize) < v {
        let k = p.top_k as usize;
        let mut tmp = logits.to_vec();
        tmp.select_nth_unstable_by(k - 1, |a, b| b.total_cmp(a));
        let threshold = tmp.get(k - 1).copied().unwrap_or(f32::NEG_INFINITY);
        for l in logits.iter_mut() {
            if *l < threshold {
                *l = f32::NEG_INFINITY;
            }
        }
    }

    // top-p: softmax over the full vocabulary, then drop tokens whose cumulative
    // probability before them is already >= top_p (first crossing token is kept).
    if p.top_p > 0.0 && p.top_p < 1.0 {
        let mut max_logit = f32::NEG_INFINITY;
        for &l in logits.iter() {
            if l > max_logit {
                max_logit = l;
            }
        }
        let mut sum_exp = 0.0_f32;
        for &l in logits.iter() {
            sum_exp += (l - max_logit).exp();
        }
        let inv_sum = 1.0_f32 / sum_exp;

        // Relative cutoff exp(-16): smaller tokens cannot reach the nucleus boundary.
        let cutoff = max_logit - 16.0;
        let mut sorted: Vec<(usize, f32)> = Vec::new();
        for (i, l) in logits.iter_mut().enumerate() {
            if *l >= cutoff {
                sorted.push((i, (*l - max_logit).exp() * inv_sum));
            } else {
                *l = f32::NEG_INFINITY;
            }
        }
        sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut cum = 0.0_f32;
        for (i, &(id, prob)) in sorted.iter().enumerate() {
            if i > 0 && cum >= p.top_p {
                if let Some(slot) = logits.get_mut(id) {
                    *slot = f32::NEG_INFINITY;
                }
            }
            cum += prob;
        }
    }

    // Unnormalized exponentials; draw u * sum against the running prefix sum.
    let mut max_val = f32::NEG_INFINITY;
    for &l in logits.iter() {
        if l > max_val {
            max_val = l;
        }
    }
    let mut sum = 0.0_f32;
    for l in logits.iter_mut() {
        *l = (*l - max_val).exp();
        sum += *l;
    }

    let u = uniform_at(seed, subseq, 0);
    let r = u * sum;
    let mut acc = 0.0_f32;
    for (i, &l) in logits.iter().enumerate() {
        acc += l;
        if acc >= r {
            return Draw { token: i, u };
        }
    }
    Draw { token: v - 1, u }
}

/// Sub-talker draw (sampling-graph.h FULL tail, one slot, one codebook).
///
/// `subseq` must be the draw's own subsequence (`subseq_base + 1 + g` upstream).
/// Greedy (`temperature <= 0`) takes the top of the descending order, which is the argmax.
pub fn sample_sub(logits: &[f32], p: &SubParams, seed: i64, subseq: i64) -> usize {
    let n = logits.len();
    if n == 0 {
        return 0;
    }
    if p.temperature <= 0.0 {
        return argmax(logits);
    }
    let cur: Vec<f32> = logits.iter().map(|&l| l / p.temperature).collect();

    // Only sort and normalize top-k survivors. Keep both signs of zero
    // at the cutoff and use the original index to break total_cmp ties.
    // This runs 15 times per frame.
    let mut order: Vec<usize> = (0..n).collect();
    let descending = |&a: &usize, &b: &usize| cur[b].total_cmp(&cur[a]);
    let k = p.top_k as usize;
    if p.top_k > 0 && k < n {
        let (_, &mut index, _) = order.select_nth_unstable_by(k - 1, descending);
        let cutoff = cur[index];
        order.retain(|&i| cur[i].partial_cmp(&cutoff) != Some(std::cmp::Ordering::Less));
    }
    order.sort_unstable_by(|a, b| descending(a, b).then_with(|| a.cmp(b)));
    let mut cand: Vec<f32> = order.iter().map(|&i| cur[i]).collect();

    // top-p: nucleus over the softmax of the top-k survivors, keep while the
    // cumulative probability before the entry is strictly below top_p.
    if p.top_p > 0.0 && p.top_p < 1.0 {
        let probs = softmax(&cand);
        let mut before = 0.0_f32;
        for (i, prob) in probs.iter().enumerate() {
            let keep = before < p.top_p;
            if !keep {
                if let Some(c) = cand.get_mut(i) {
                    *c = f32::NEG_INFINITY;
                }
            }
            before += prob;
        }
    }

    // Draw: first sorted position whose cumulative probability exceeds u.
    let u = uniform_at(seed, subseq, 0);
    let probs = softmax(&cand);
    let mut cum = 0.0_f32;
    for (&token, prob) in order.iter().zip(&probs) {
        cum += prob;
        if cum > u {
            return token;
        }
    }
    // If rounding leaves the CDF below u, the original full sort falls
    // back to its final entry, even if that entry was masked by top-k.
    (0..n).max_by(descending).unwrap_or(n - 1)
}

/// Softmax with max subtraction; `-inf` entries get probability 0.
fn softmax(x: &[f32]) -> Vec<f32> {
    let mut max = f32::NEG_INFINITY;
    for &v in x {
        if v > max {
            max = v;
        }
    }
    let e: Vec<f32> = x.iter().map(|&v| (v - max).exp()).collect();
    let mut sum = 0.0_f32;
    for &v in &e {
        sum += v;
    }
    e.into_iter().map(|v| v / sum).collect()
}
