#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Sampling chain: hand-computed stage cases, tie-breaking, determinism, and the
//! step-0 check against the talker prefill logits golden (no model needed).

use std::path::PathBuf;

use metanoia_qwen::philox::uniform_at;
use metanoia_qwen::sampling::{
    apply_repetition_penalty, apply_suppress, argmax, sample_sub, sample_top_k_p, SubParams,
    TalkerParams,
};

const NEG_INF: f32 = f32::NEG_INFINITY;

fn talker(temperature: f32, top_k: i32, top_p: f32, rep: f32) -> TalkerParams {
    TalkerParams {
        temperature,
        top_k,
        top_p,
        repetition_penalty: rep,
    }
}

fn sub(temperature: f32, top_k: i32, top_p: f32) -> SubParams {
    SubParams {
        temperature,
        top_k,
        top_p,
    }
}

/// Logits whose softmax is exactly [0.5, 0.3, 0.2].
fn probs_532() -> Vec<f32> {
    vec![0.5f32.ln(), 0.3f32.ln(), 0.2f32.ln()]
}

#[test]
fn suppress_masks_range_except_keep() {
    let mut l = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    apply_suppress(&mut l, 2, 5, Some(3));
    assert_eq!(l, [1.0, 2.0, NEG_INF, 4.0, NEG_INF]);
}

#[test]
fn suppress_clamps_bounds() {
    let mut l = vec![1.0, 2.0, 3.0];
    apply_suppress(&mut l, -5, 10, None);
    assert_eq!(l, [NEG_INF, NEG_INF, NEG_INF]);
    let mut m = vec![1.0, 2.0];
    apply_suppress(&mut m, 5, 1, None);
    assert_eq!(m, [1.0, 2.0]);
}

#[test]
fn repetition_penalty_once_per_unique_token() {
    // 0 is seen twice and must be penalized once; out-of-range ids are ignored.
    let mut l = vec![2.0, -1.0, 3.0];
    apply_repetition_penalty(&mut l, &[0, 0, 1, 1, 5, -1], 2.0);
    assert_eq!(l, [1.0, -2.0, 3.0]);
}

#[test]
fn repetition_penalty_noop_at_one_or_empty_history() {
    let mut l = vec![2.0, -1.0];
    apply_repetition_penalty(&mut l, &[0], 1.0);
    apply_repetition_penalty(&mut l, &[], 2.0);
    assert_eq!(l, [2.0, -1.0]);
}

#[test]
fn argmax_first_of_ties() {
    assert_eq!(argmax(&[1.0, 3.0, 3.0, 0.0]), 1);
}

#[test]
fn greedy_returns_argmax_without_draw() {
    let mut l = vec![0.1, 0.9, 0.5];
    // History would penalize token 1 if the penalty ran; greedy must ignore it.
    let d = sample_top_k_p(&mut l, &talker(0.0, 0, 1.0, 1.05), &[1], 42, 0);
    assert_eq!(d.token, 1);
    assert_eq!(d.u, -1.0);
}

#[test]
fn temperature_divides_by_reciprocal_then_top_k_one_is_argmax() {
    // top_k = 1 keeps only the maximum, whatever the uniform is.
    for subseq in 0..32 {
        let mut l = vec![0.1, 0.9, 0.5];
        let d = sample_top_k_p(&mut l, &talker(0.9, 1, 1.0, 1.0), &[], 42, subseq);
        assert_eq!(d.token, 1);
        assert!((0.0..1.0).contains(&d.u));
    }
}

#[test]
fn top_k_ties_at_cutoff_survive() {
    // Three tokens tie at the k-th value (k = 1 -> threshold is the max).
    // Index 3 is strictly below and must never be drawn.
    for seed in 0..64 {
        let mut l = vec![1.0, 1.0, 1.0, 0.0];
        let d = sample_top_k_p(&mut l, &talker(1.0, 1, 1.0, 1.0), &[], seed, 0);
        assert!(d.token < 3, "seed {seed} drew {}", d.token);
    }
}

#[test]
fn top_p_keeps_first_crossing_token() {
    // Probs [0.5, 0.3, 0.2]. top_p = 0.6: cum before token 2 is 0.8 >= 0.6, so only
    // tokens 0 and 1 survive. top_p = 0.4: cum before token 1 is 0.5 >= 0.4, so
    // only token 0 survives.
    for seed in 0..64 {
        let mut l = probs_532();
        let d = sample_top_k_p(&mut l, &talker(1.0, 0, 0.6, 1.0), &[], seed, 0);
        assert!(d.token < 2, "top_p 0.6 drew {}", d.token);

        let mut m = probs_532();
        let e = sample_top_k_p(&mut m, &talker(1.0, 0, 0.4, 1.0), &[], seed, 0);
        assert_eq!(e.token, 0, "top_p 0.4 drew {}", e.token);
    }
}

#[test]
fn top_p_sort_ties_keep_ascending_index() {
    // Two equal probabilities 0.5/0.5. Stable order puts index 0 first, so with
    // top_p = 0.5 token 1 (cum before = 0.5 >= 0.5) is dropped.
    for seed in 0..64 {
        let mut l = vec![0.0, 0.0];
        let d = sample_top_k_p(&mut l, &talker(1.0, 0, 0.5, 1.0), &[], seed, 0);
        assert_eq!(d.token, 0);
    }
}

#[test]
fn talker_draw_matches_hand_cdf_on_uniform() {
    // Index-order CDF against u * sum. Probs [0.2, 0.5, 0.3] in index order:
    // cum = [0.2, 0.7, 1.0], so token = first i with cum[i] >= u.
    let logits = [0.2f32.ln(), 0.5f32.ln(), 0.3f32.ln()];
    for subseq in 0..64i64 {
        let u = uniform_at(7, subseq, 0);
        let want = if u <= 0.2 {
            0
        } else if u <= 0.7 {
            1
        } else {
            2
        };
        let mut l = logits.to_vec();
        let d = sample_top_k_p(&mut l, &talker(1.0, 0, 1.0, 1.0), &[], 7, subseq);
        assert_eq!(d.token, want, "subseq {subseq} u {u}");
        assert_eq!(d.u.to_bits(), u.to_bits());
    }
}

#[test]
fn talker_is_deterministic_for_seed_and_subseq() {
    let base = vec![0.3, 1.2, -0.4, 0.8, 0.1];
    let p = talker(0.9, 3, 0.9, 1.05);
    for subseq in 0..16 {
        let mut a = base.clone();
        let mut b = base.clone();
        let da = sample_top_k_p(&mut a, &p, &[1, 3], 42, subseq);
        let db = sample_top_k_p(&mut b, &p, &[1, 3], 42, subseq);
        assert_eq!(da, db);
    }
}

#[test]
fn sub_top_k_one_and_greedy_are_argmax() {
    let l = [0.1, 0.9, 0.5];
    for seed in 0..16 {
        assert_eq!(sample_sub(&l, &sub(0.9, 1, 1.0), seed, 3), 1);
    }
    assert_eq!(sample_sub(&l, &sub(0.0, 50, 1.0), 42, 0), 1);
}

#[test]
fn sub_top_k_matches_full_sort_with_ties_and_masked_logits() {
    // Keep the best logit and all ties at the second-largest value.
    let full = [-1.0, 0.0, 1.0, -2.0, -0.0, 0.0, -3.0];
    let masked = [NEG_INF, 0.0, 1.0, NEG_INF, -0.0, 0.0, NEG_INF];
    for p in [1.0, 0.9, 0.7] {
        for seed in 0..256 {
            assert_eq!(
                sample_sub(&full, &sub(0.9, 2, p), seed, 1),
                sample_sub(&masked, &sub(0.9, 0, p), seed, 1),
            );
        }
    }
}

#[test]
fn sub_top_p_crossing_and_ties() {
    // Sorted probs [0.5, 0.3, 0.2]: top_p 0.4 keeps only the first entry.
    for seed in 0..64 {
        assert_eq!(sample_sub(&probs_532(), &sub(1.0, 0, 0.4), seed, 1), 0);
    }
    // Equal values 0/0 keep ascending order; top_p 0.5 drops index 1.
    for seed in 0..64 {
        assert_eq!(sample_sub(&[0.0, 0.0], &sub(1.0, 0, 0.5), seed, 0), 0);
    }
}

#[test]
fn sub_draw_matches_hand_cdf_in_sorted_order() {
    // Sorted descending order is [0, 1, 2] with cum [0.5, 0.8, 1.0]:
    // token = 0 if u < 0.5, 1 if u < 0.8, else 2 (first cum > u).
    for subseq in 0..64i64 {
        let u = uniform_at(9, subseq, 0);
        let want = if u < 0.5 {
            0
        } else if u < 0.8 {
            1
        } else {
            2
        };
        assert_eq!(
            sample_sub(&probs_532(), &sub(1.0, 0, 1.0), 9, subseq),
            want,
            "subseq {subseq} u {u}"
        );
    }
}

#[test]
fn sub_is_deterministic() {
    let l = [0.3, 1.2, -0.4, 0.8, 0.1];
    for subseq in 0..16 {
        let a = sample_sub(&l, &sub(0.9, 3, 0.9), 42, subseq);
        let b = sample_sub(&l, &sub(0.9, 3, 0.9), 42, subseq);
        assert_eq!(a, b);
    }
}

fn read_f32_bin(path: PathBuf) -> Vec<f32> {
    let b = std::fs::read(&path).expect("read bin");
    let nd = i32::from_le_bytes(b[0..4].try_into().expect("4 bytes"));
    let mut n = 1usize;
    for d in 0..nd as usize {
        let s = i32::from_le_bytes(b[4 + 4 * d..8 + 4 * d].try_into().expect("4 bytes"));
        n *= s as usize;
    }
    let off = 4 + 4 * nd as usize;
    b[off..off + 4 * n]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().expect("4 bytes")))
        .collect()
}

#[test]
fn first_semantic_code_matches_golden_step0() {
    // The prefill logits (3072 = codec vocab) go through the suppression step and the
    // talker chain with the golden settings: seed 42, subseq 0, empty history.
    // codes.json row 0 column 0 is the golden step-0 semantic code.
    let dir: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "golden", "plain"]
        .iter()
        .collect();
    let logits = read_f32_bin(dir.join("talker-logits-prefill.bin"));
    assert_eq!(logits.len(), 3072);
    let codes: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("codes.json")).expect("codes"))
            .expect("parse codes");
    let want = codes["codes"][0][0].as_u64().expect("code") as usize;
    assert_eq!(want, 1995);

    // Codec vocab: suppress [vocab - 1024, vocab) except codec_eos (2150 in the
    // talker config). The first token is 1995, below the suppressed range, so the
    // expected result holds whether or not the keep index is correct.
    let p = talker(0.9, 50, 1.0, 1.05);
    for keep in [Some(2150usize), None] {
        let mut l = logits.clone();
        apply_suppress(&mut l, 3072 - 1024, 3072, keep);
        let d = sample_top_k_p(&mut l, &p, &[], 42, 0);
        assert_eq!(d.token, want, "keep {keep:?}: got {} (u {})", d.token, d.u);
    }
}
