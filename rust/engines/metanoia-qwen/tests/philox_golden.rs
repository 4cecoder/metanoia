#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Philox4x32-10 against the qwen-oracle golden (`philox-seed42.json`).
//! Exact compare on all 64 subsequences: four u32 words each, and the f32 bit patterns.

use std::path::PathBuf;

use metanoia_qwen::philox::{block, uniform_at, uniform_fill};

fn golden() -> serde_json::Value {
    let p: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "golden",
        "plain",
        "philox-seed42.json",
    ]
    .iter()
    .collect();
    let text = std::fs::read_to_string(&p).expect("read philox golden");
    serde_json::from_str(&text).expect("parse philox golden")
}

fn u32_of(v: &serde_json::Value) -> u32 {
    u32::try_from(v.as_u64().expect("u64")).expect("u32")
}

#[test]
fn first_64_outputs_match_seed42_golden() {
    let g = golden();
    assert_eq!(g["seed"].as_i64(), Some(42));
    assert_eq!(g["n"].as_u64(), Some(64));
    let words = g["u32_xyzw"].as_array().expect("u32_xyzw");
    let bits = g["f32_bits_u"].as_array().expect("f32_bits_u");
    assert_eq!(words.len(), 64);
    assert_eq!(bits.len(), 64);

    for k in 0..64usize {
        let want = words[k].as_array().expect("row");
        let got = block(42, k as i64, 0);
        let got_row = [got.x, got.y, got.z, got.w];
        for lane in 0..4 {
            let w = u32_of(&want[lane]);
            assert_eq!(
                got_row[lane], w,
                "word mismatch at subseq {k} lane {lane}: got {} want {w}",
                got_row[lane]
            );
        }
        let u = uniform_at(42, k as i64, 0);
        let want_bits = u32_of(&bits[k]);
        assert_eq!(
            u.to_bits(),
            want_bits,
            "uniform bits mismatch at subseq {k}: got {:#010x} want {want_bits:#010x}",
            u.to_bits()
        );
    }
}

#[test]
fn uniform_fill_matches_per_subsequence_draws() {
    let mut out = [0f32; 8];
    uniform_fill(42, 3, 0, &mut out);
    for (k, &u) in out.iter().enumerate() {
        assert_eq!(u.to_bits(), uniform_at(42, 3 + k as i64, 0).to_bits());
        assert!((0.0..1.0).contains(&u));
    }
}
