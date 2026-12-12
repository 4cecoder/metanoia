//! Per-Layer N-gram Embedding (PLE / Engram) standalone `pread` sidecar lookup.
//!
//! Binary `.ple` format (`PLE00001`, little-endian):
//! - `[0..8]`   magic       : `b"PLE00001"`
//! - `[8..12]`  num_buckets : `u32` (> 0)
//! - `[12..16]` dim         : `u32` (embedding dimension in f32 elements, > 0)
//! - `[16..20]` num_hashes  : `u32` (2 = bigram + trigram)
//! - `[20..24]` elem_bytes  : `u32` (4 = f32)
//! - `[24..32]` data_offset : `u64` (byte offset where bucket embeddings begin)
//! - `[data_offset..]`      : `num_buckets * dim * elem_bytes` bytes

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Error, Result};

pub const PLE_MAGIC: [u8; 8] = *b"PLE00001";
const PLE_HEADER_BYTES: usize = 32;

#[derive(Debug, Clone, Default)]
pub struct PleStats {
    pub lookups: u64,
    pub bytes_read: u64,
    pub index_ram_bytes: usize,
}

#[derive(Debug)]
pub struct PleSidecar {
    file: File,
    num_buckets: u32,
    dim: u32,
    num_hashes: u32,
    elem_bytes: u32,
    data_offset: u64,
    lookups: AtomicU64,
    bytes_read: AtomicU64,
}

impl PleSidecar {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if file_len < PLE_HEADER_BYTES as u64 {
            return Err(Error::Truncated {
                tensor: "ple_header".into(),
                end: PLE_HEADER_BYTES as u64,
                file_size: file_len,
            });
        }

        let mut hdr = [0u8; PLE_HEADER_BYTES];
        pread_exact(&file, &mut hdr, 0)?;
        if hdr[0..8] != PLE_MAGIC {
            return Err(Error::Config("invalid PLE sidecar magic".into()));
        }

        let num_buckets = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
        let dim = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let num_hashes = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
        let elem_bytes = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
        let data_offset = u64::from_le_bytes([
            hdr[24], hdr[25], hdr[26], hdr[27], hdr[28], hdr[29], hdr[30], hdr[31],
        ]);

        if num_buckets == 0 || dim == 0 || num_hashes == 0 {
            return Err(Error::Config(format!(
                "invalid PLE header dimensions: buckets={num_buckets} dim={dim} hashes={num_hashes}"
            )));
        }
        if elem_bytes != 4 {
            return Err(Error::Config(format!(
                "unsupported PLE elem_bytes={elem_bytes} (expected 4 for f32)"
            )));
        }

        let table_bytes = u64::from(num_buckets)
            .checked_mul(u64::from(dim))
            .and_then(|v| v.checked_mul(u64::from(elem_bytes)))
            .ok_or_else(|| Error::Config("PLE table size overflow".into()))?;
        let end = data_offset
            .checked_add(table_bytes)
            .ok_or_else(|| Error::Config("PLE data end overflow".into()))?;
        if end > file_len {
            return Err(Error::Truncated {
                tensor: "ple_table".into(),
                end,
                file_size: file_len,
            });
        }

        Ok(Self {
            file,
            num_buckets,
            dim,
            num_hashes,
            elem_bytes,
            data_offset,
            lookups: AtomicU64::new(0),
            bytes_read: AtomicU64::new(0),
        })
    }

    pub fn write_sidecar(
        path: &Path,
        num_buckets: u32,
        dim: u32,
        embeddings: &[f32],
    ) -> Result<()> {
        let expected_elems = (num_buckets as usize)
            .checked_mul(dim as usize)
            .ok_or_else(|| Error::Config("PLE embedding count overflow".into()))?;
        if num_buckets == 0 || dim == 0 || embeddings.len() != expected_elems {
            return Err(Error::Config(format!(
                "PLE embeddings len {} != expected {expected_elems}",
                embeddings.len()
            )));
        }

        let file = File::create(path)?;
        let mut writer = BufWriter::new(file);

        let mut hdr = [0u8; PLE_HEADER_BYTES];
        hdr[0..8].copy_from_slice(&PLE_MAGIC);
        hdr[8..12].copy_from_slice(&num_buckets.to_le_bytes());
        hdr[12..16].copy_from_slice(&dim.to_le_bytes());
        hdr[16..20].copy_from_slice(&2u32.to_le_bytes());
        hdr[20..24].copy_from_slice(&4u32.to_le_bytes());
        hdr[24..32].copy_from_slice(&(PLE_HEADER_BYTES as u64).to_le_bytes());
        writer.write_all(&hdr)?;

        let mut raw = Vec::with_capacity(embeddings.len() * 4);
        for &v in embeddings {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        writer.write_all(&raw)?;
        writer.flush()?;
        Ok(())
    }

    pub fn dim(&self) -> usize {
        self.dim as usize
    }

    pub fn lookup_ngram(&self, prev2: u32, prev1: u32, curr: u32, out: &mut [f32]) -> Result<()> {
        let dim = self.dim as usize;
        if out.len() != dim {
            return Err(Error::Config(format!(
                "PLE output slice len {} != dim {dim}",
                out.len()
            )));
        }

        let row_bytes = dim * (self.elem_bytes as usize);
        let mut buf = vec![0u8; row_bytes];
        out.fill(0.0);

        let buckets = self.num_buckets as u64;
        let bigram_bucket = (fnv1a_bigram(prev1, curr) % buckets) as usize;
        let trigram_bucket = (fnv1a_trigram(prev2, prev1, curr) % buckets) as usize;

        let active_hashes = if self.num_hashes >= 2 { 2usize } else { 1usize };
        let scale = 1.0 / (active_hashes as f32);

        let bucket_ids = [bigram_bucket, trigram_bucket];
        for &bucket in bucket_ids.iter().take(active_hashes) {
            let offset = self
                .data_offset
                .saturating_add((bucket as u64).saturating_mul(row_bytes as u64));
            pread_exact(&self.file, &mut buf, offset)?;
            for (slot, chunk) in out.iter_mut().zip(buf.chunks_exact(4)) {
                let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *slot += val * scale;
            }
        }

        self.lookups.fetch_add(1, Ordering::Relaxed);
        self.bytes_read
            .fetch_add((active_hashes * row_bytes) as u64, Ordering::Relaxed);
        Ok(())
    }

    pub fn stats(&self) -> PleStats {
        PleStats {
            lookups: self.lookups.load(Ordering::Relaxed),
            bytes_read: self.bytes_read.load(Ordering::Relaxed),
            index_ram_bytes: PLE_HEADER_BYTES,
        }
    }
}

#[inline]
fn fnv1a_mix(mut hash: u64, value: u32) -> u64 {
    for b in value.to_le_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    // SplitMix64 avalanche finalizer for uniform bucket distribution
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94D0_49BB_1331_11EB);
    hash ^ (hash >> 31)
}

#[inline]
fn fnv1a_bigram(prev1: u32, curr: u32) -> u64 {
    let h = fnv1a_mix(0xCBF2_9CE4_8422_2325, prev1);
    fnv1a_mix(h ^ 0x9E37_79B9_7F4A_7C15, curr)
}

#[inline]
fn fnv1a_trigram(prev2: u32, prev1: u32, curr: u32) -> u64 {
    let h = fnv1a_mix(0xCBF2_9CE4_8422_2325, prev2);
    let h = fnv1a_mix(h ^ 0x517C_C1B7_2722_0A95, prev1);
    fnv1a_mix(h ^ 0x9E37_79B9_7F4A_7C15, curr)
}

#[cfg(unix)]
fn pread_exact(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, offset)
}

#[cfg(windows)]
fn pread_exact(file: &File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_read(buf, offset)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF during positioned read",
            ));
        }
        buf = &mut buf[n..];
        offset = offset.saturating_add(n as u64);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn ple_sidecar_roundtrip_and_deterministic_lookup() {
        let dir = std::env::temp_dir().join(format!("metanoia_ple_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("engram.ple");

        let num_buckets = 64u32;
        let dim = 8u32;
        let mut table = Vec::with_capacity((num_buckets * dim) as usize);
        for b in 0..num_buckets {
            for d in 0..dim {
                table.push((b as f32) * 0.1 + (d as f32) * 0.01);
            }
        }

        PleSidecar::write_sidecar(&path, num_buckets, dim, &table).unwrap();
        let ple = PleSidecar::open(&path).unwrap();
        assert_eq!(ple.dim(), dim as usize);

        let mut out1 = vec![0.0f32; dim as usize];
        let mut out2 = vec![0.0f32; dim as usize];
        ple.lookup_ngram(11, 22, 33, &mut out1).unwrap();
        ple.lookup_ngram(11, 22, 33, &mut out2).unwrap();
        assert_eq!(out1, out2);
        assert!(out1.iter().all(|v| v.is_finite()));

        let stats = ple.stats();
        assert_eq!(stats.lookups, 2);
        assert_eq!(stats.bytes_read, 2 * 2 * (dim as u64) * 4);
        assert_eq!(stats.index_ram_bytes, PLE_HEADER_BYTES);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
