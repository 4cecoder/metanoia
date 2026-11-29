//! Wire format: each op is one JSON document. Batches are concatenated
//! frames, each a 4-byte big-endian length followed by the JSON bytes.

use crate::error::SyncError;
use crate::op::Op;

/// Refuses any frame larger than this, before allocating for it.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

pub fn encode_batch(ops: &[Op]) -> Result<Vec<u8>, SyncError> {
    let mut out = Vec::new();
    for op in ops {
        let body = serde_json::to_vec(op)?;
        let len = u32::try_from(body.len())
            .ok()
            .filter(|_| body.len() <= MAX_FRAME_BYTES)
            .ok_or_else(|| SyncError::Frame(format!("op of {} bytes is too large", body.len())))?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&body);
    }
    Ok(out)
}

pub fn decode_batch(bytes: &[u8]) -> Result<Vec<Op>, SyncError> {
    let mut ops = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (header, after) = rest
            .split_first_chunk::<4>()
            .ok_or_else(|| SyncError::Frame("truncated length prefix".into()))?;
        let len = u32::from_be_bytes(*header) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(SyncError::Frame(format!(
                "frame of {len} bytes exceeds limit"
            )));
        }
        if after.len() < len {
            return Err(SyncError::Frame("truncated frame body".into()));
        }
        let (body, tail) = after.split_at(len);
        let op: Op = serde_json::from_slice(body)?;
        op.validate()?;
        ops.push(op);
        rest = tail;
    }
    Ok(ops)
}
