#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{dev, note, upsert};
use metanoia_sync::wire::{decode_batch, encode_batch, MAX_FRAME_BYTES};
use metanoia_sync::{OpLog, VersionVector};
use serde_json::json;

#[test]
fn batch_roundtrips_through_length_prefixed_frames() {
    let mut log = OpLog::new(dev("a"));
    let ops = vec![
        upsert(&mut log, 1, note("n1"), json!({"content": "hi"})),
        upsert(&mut log, 2, note("n2"), json!({"content": "héllo ✓"})),
    ];
    let bytes = encode_batch(&ops).unwrap();
    assert_eq!(decode_batch(&bytes).unwrap(), ops);
    assert_eq!(decode_batch(&[]).unwrap(), Vec::new());
}

#[test]
fn truncated_frames_are_rejected() {
    let mut log = OpLog::new(dev("a"));
    let ops = vec![upsert(&mut log, 1, note("n1"), json!({"content": "x"}))];
    let bytes = encode_batch(&ops).unwrap();
    assert!(decode_batch(&bytes[..2]).is_err());
    assert!(decode_batch(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn oversized_length_prefix_is_rejected_before_allocation() {
    let len = u32::try_from(MAX_FRAME_BYTES + 1).unwrap();
    let mut bytes = len.to_be_bytes().to_vec();
    bytes.extend_from_slice(b"{}");
    assert!(decode_batch(&bytes).is_err());
}

#[test]
fn version_vector_survives_json() {
    let mut log = OpLog::new(dev("a"));
    upsert(&mut log, 1, note("n1"), json!({"c": 1}));
    upsert(&mut log, 2, note("n2"), json!({"c": 2}));
    let vv = log.version_vector();
    let text = serde_json::to_string(&vv).unwrap();
    let back: VersionVector = serde_json::from_str(&text).unwrap();
    assert_eq!(back, vv);
    assert_eq!(back.get(&dev("a")), 2);
}
