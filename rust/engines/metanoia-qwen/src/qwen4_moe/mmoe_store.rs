//! Expert-major 4 KB-aligned `.mmoe` streaming store (`pread`, no `mmap`)
//! and bounded fixed-slot LRU expert cache with Android `onTrimMemory` shrink.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;
use serde::Deserialize;

use crate::qwen4_moe::ExpertQuant;
use crate::{Error, Result};

pub const MMOE_MAGIC: [u8; 8] = *b"MMOE0001";
pub const MMOE_ALIGNMENT: usize = 4096;

const MMOE_HEADER_BYTES: usize = 32;
const MMOE_INDEX_ENTRY_BYTES: usize = 16;
const MAX_PREFETCH_BATCH: usize = 16;
const MIB: usize = 1024 * 1024;
const TTS_CORESIDENT_CAP_BYTES: usize = 950 * MIB;
const BACKGROUND_CAP_BYTES: usize = 256 * MIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExpertKey {
    pub layer: u16,
    pub expert: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimLevel {
    /// Full standalone LLM budget (~1.55 GB expert slab).
    Full,
    /// Co-resident with `metanoia-tts` (~0.95 GB expert slab, combined RSS <= 3.5 GB).
    TtsCoResident,
    /// Moderate background trim (~0.25 GB expert slab).
    Background,
    /// Aggressive trim (`TRIM_MEMORY_UI_HIDDEN` / critical): drop all cached experts.
    Critical,
}

#[derive(Debug, Clone)]
pub struct MmoeHeader {
    pub num_layers: u16,
    pub num_experts: u16,
    pub hidden_size: u32,
    pub moe_intermediate_size: u32,
    pub quant: ExpertQuant,
    pub expert_raw_bytes: u32,
    pub expert_aligned_bytes: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct MmoeIndexEntry {
    pub shard_id: u16,
    pub offset: u64,
    pub byte_len: u32,
}

#[derive(Debug, Clone)]
pub struct ExpertBlob {
    pub key: ExpertKey,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct MmoeStats {
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub bytes_read_from_disk: u64,
    pub resident_bytes: usize,
    pub cap_bytes: usize,
    pub cached_slots: usize,
    pub uses_mmap_for_experts: bool,
}

#[derive(Debug)]
struct LruNode {
    key: ExpertKey,
    blob: Option<Arc<ExpertBlob>>,
    prev: Option<usize>,
    next: Option<usize>,
}

/// O(1) bounded fixed-slot LRU cache for decompressed/quantized MoE expert blobs.
#[derive(Debug)]
pub struct ExpertLruCache {
    cap_bytes: usize,
    slot_bytes: usize,
    nodes: Vec<LruNode>,
    free_list: Vec<usize>,
    map: HashMap<ExpertKey, usize>,
    head: Option<usize>,
    tail: Option<usize>,
    cache_hits: u64,
    cache_misses: u64,
}

impl ExpertLruCache {
    pub fn new(cap_bytes: usize, slot_bytes: usize) -> Self {
        let initial_slots = cap_bytes / slot_bytes.max(1);
        let prealloc = initial_slots.min(4096);
        Self {
            cap_bytes,
            slot_bytes,
            nodes: Vec::with_capacity(prealloc),
            free_list: Vec::new(),
            map: HashMap::with_capacity(prealloc),
            head: None,
            tail: None,
            cache_hits: 0,
            cache_misses: 0,
        }
    }

    #[inline]
    fn max_slots(&self) -> usize {
        self.cap_bytes.checked_div(self.slot_bytes).unwrap_or(0)
    }

    #[inline]
    fn contains_key(&self, key: ExpertKey) -> bool {
        self.map.contains_key(&key)
    }

    pub fn get(&mut self, key: ExpertKey) -> Option<Arc<ExpertBlob>> {
        if let Some(&idx) = self.map.get(&key) {
            self.move_to_head(idx);
            self.cache_hits = self.cache_hits.saturating_add(1);
            self.nodes[idx].blob.clone()
        } else {
            self.cache_misses = self.cache_misses.saturating_add(1);
            None
        }
    }

    pub fn insert(&mut self, blob: Arc<ExpertBlob>) {
        let max_slots = self.max_slots();
        if max_slots == 0 {
            return;
        }

        let key = blob.key;
        if let Some(&idx) = self.map.get(&key) {
            self.nodes[idx].blob = Some(blob);
            self.move_to_head(idx);
            return;
        }

        while self.map.len() >= max_slots {
            if !self.pop_tail() {
                break;
            }
        }

        let idx = if let Some(free_idx) = self.free_list.pop() {
            let node = &mut self.nodes[free_idx];
            node.key = key;
            node.blob = Some(blob);
            node.prev = None;
            node.next = None;
            free_idx
        } else {
            let new_idx = self.nodes.len();
            self.nodes.push(LruNode {
                key,
                blob: Some(blob),
                prev: None,
                next: None,
            });
            new_idx
        };

        self.map.insert(key, idx);
        self.attach_head(idx);
    }

    pub fn trim(&mut self, target_cap_bytes: usize) {
        self.cap_bytes = target_cap_bytes;
        let max_slots = self.max_slots();
        while self.map.len() > max_slots {
            if !self.pop_tail() {
                break;
            }
        }
        if max_slots == 0 {
            self.nodes.clear();
            self.free_list.clear();
            self.map.clear();
            self.head = None;
            self.tail = None;
        }
    }

    pub fn resident_bytes(&self) -> usize {
        self.map.len().saturating_mul(self.slot_bytes)
    }

    pub fn cap_bytes(&self) -> usize {
        self.cap_bytes
    }

    pub fn slot_bytes(&self) -> usize {
        self.slot_bytes
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn hit_rate(&self) -> f64 {
        let total = self.cache_hits.saturating_add(self.cache_misses);
        if total == 0 {
            0.0
        } else {
            self.cache_hits as f64 / total as f64
        }
    }

    pub fn stats(&self) -> MmoeStats {
        MmoeStats {
            cache_hits: self.cache_hits,
            cache_misses: self.cache_misses,
            bytes_read_from_disk: 0,
            resident_bytes: self.resident_bytes(),
            cap_bytes: self.cap_bytes,
            cached_slots: self.map.len(),
            uses_mmap_for_experts: false,
        }
    }

    fn detach(&mut self, idx: usize) {
        let prev = self.nodes[idx].prev;
        let next = self.nodes[idx].next;
        if let Some(p) = prev {
            self.nodes[p].next = next;
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            self.nodes[n].prev = prev;
        } else {
            self.tail = prev;
        }
        self.nodes[idx].prev = None;
        self.nodes[idx].next = None;
    }

    fn attach_head(&mut self, idx: usize) {
        self.nodes[idx].prev = None;
        self.nodes[idx].next = self.head;
        if let Some(old_head) = self.head {
            self.nodes[old_head].prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn move_to_head(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.attach_head(idx);
    }

    fn pop_tail(&mut self) -> bool {
        let Some(idx) = self.tail else {
            return false;
        };
        self.detach(idx);
        let key = self.nodes[idx].key;
        self.nodes[idx].blob = None;
        self.map.remove(&key);
        self.free_list.push(idx);
        true
    }
}

#[derive(Debug, Deserialize)]
struct MmoeManifest {
    format: String,
    shards: Vec<MmoeManifestShard>,
}

#[derive(Debug, Deserialize)]
struct MmoeManifestShard {
    shard_id: u16,
    filename: String,
}

#[derive(Debug)]
struct MmoeStoreInner {
    header: MmoeHeader,
    index: Vec<MmoeIndexEntry>,
    shards: Vec<File>,
    cache: Mutex<ExpertLruCache>,
    initial_cap_bytes: usize,
    bytes_read_from_disk: AtomicU64,
}

impl MmoeStoreInner {
    fn index_entry(&self, key: ExpertKey) -> Result<MmoeIndexEntry> {
        let layer = key.layer as usize;
        let expert = key.expert as usize;
        let num_layers = self.header.num_layers as usize;
        let num_experts = self.header.num_experts as usize;
        if layer >= num_layers || expert >= num_experts {
            return Err(Error::Config(format!(
                "expert key (layer={layer}, expert={expert}) out of bounds ({num_layers}x{num_experts})"
            )));
        }
        let slot = layer * num_experts + expert;
        self.index.get(slot).copied().ok_or_else(|| {
            Error::Config(format!(
                "missing index entry for slot {slot} (layer={layer}, expert={expert})"
            ))
        })
    }

    fn read_blob_from_disk(
        &self,
        key: ExpertKey,
        entry: MmoeIndexEntry,
    ) -> Result<Arc<ExpertBlob>> {
        let shard = self.shards.get(entry.shard_id as usize).ok_or_else(|| {
            Error::Config(format!(
                "index entry references invalid shard_id {}",
                entry.shard_id
            ))
        })?;
        let byte_len = entry.byte_len as usize;
        let mut data = vec![0u8; byte_len];
        pread_exact(shard, &mut data, entry.offset)?;
        self.bytes_read_from_disk
            .fetch_add(byte_len as u64, Ordering::Relaxed);
        Ok(Arc::new(ExpertBlob { key, data }))
    }
}

/// Expert-major `.mmoe` streaming store backed exclusively by positioned `pread` calls
/// (never `mmap`s expert shards) and a bounded fixed-slot LRU cache.
#[derive(Debug)]
pub struct MmoeStore {
    inner: Arc<MmoeStoreInner>,
}

impl MmoeStore {
    pub fn open(manifest_or_dir: &Path, cache_cap_bytes: usize) -> Result<Self> {
        let shard_paths = resolve_shard_paths(manifest_or_dir)?;
        if shard_paths.is_empty() {
            return Err(Error::Config("no .mmoe shard files found".into()));
        }

        let mut shards = Vec::with_capacity(shard_paths.len());
        let mut shard_lens = Vec::with_capacity(shard_paths.len());
        for path in &shard_paths {
            let file = File::open(path)?;
            let len = file.metadata()?.len();
            shards.push(file);
            shard_lens.push(len);
        }

        let primary = &shards[0];
        let mut header_buf = [0u8; MMOE_HEADER_BYTES];
        pread_exact(primary, &mut header_buf, 0)?;
        let header = parse_header(&header_buf)?;

        let total_experts = (header.num_layers as usize)
            .checked_mul(header.num_experts as usize)
            .ok_or_else(|| Error::Config("expert count overflow in MMOE header".into()))?;
        let index_bytes = total_experts
            .checked_mul(MMOE_INDEX_ENTRY_BYTES)
            .ok_or_else(|| Error::Config("index size overflow in MMOE header".into()))?;

        let mut index_buf = vec![0u8; index_bytes];
        pread_exact(primary, &mut index_buf, MMOE_HEADER_BYTES as u64)?;

        let mut index = Vec::with_capacity(total_experts);
        for chunk in index_buf.chunks_exact(MMOE_INDEX_ENTRY_BYTES) {
            let entry = parse_index_entry(chunk);
            let shard_len = shard_lens
                .get(entry.shard_id as usize)
                .copied()
                .ok_or_else(|| {
                    Error::Config(format!(
                        "MMOE index entry references missing shard_id {}",
                        entry.shard_id
                    ))
                })?;
            let end = entry
                .offset
                .checked_add(u64::from(entry.byte_len))
                .ok_or_else(|| Error::Config("MMOE index entry offset overflow".into()))?;
            if end > shard_len {
                return Err(Error::Truncated {
                    tensor: format!("mmoe_shard_{}", entry.shard_id),
                    end,
                    file_size: shard_len,
                });
            }
            index.push(entry);
        }

        let slot_bytes = header.expert_aligned_bytes as usize;
        let cache = ExpertLruCache::new(cache_cap_bytes, slot_bytes);

        Ok(Self {
            inner: Arc::new(MmoeStoreInner {
                header,
                index,
                shards,
                cache: Mutex::new(cache),
                initial_cap_bytes: cache_cap_bytes,
                bytes_read_from_disk: AtomicU64::new(0),
            }),
        })
    }

    pub fn write_single_shard(
        path: &Path,
        header: &MmoeHeader,
        experts: &[(ExpertKey, Vec<u8>)],
    ) -> Result<()> {
        let num_layers = header.num_layers as usize;
        let num_experts = header.num_experts as usize;
        let total_experts = num_layers
            .checked_mul(num_experts)
            .ok_or_else(|| Error::Config("expert count overflow".into()))?;
        let raw_bytes = header.expert_raw_bytes as usize;
        let aligned_bytes = header.expert_aligned_bytes as usize;

        if aligned_bytes == 0 || aligned_bytes < raw_bytes || aligned_bytes % MMOE_ALIGNMENT != 0 {
            return Err(Error::Config(format!(
                "invalid expert alignment: raw={raw_bytes}, aligned={aligned_bytes}"
            )));
        }

        let mut ordered: Vec<Option<&[u8]>> = vec![None; total_experts];
        for (key, data) in experts {
            let l = key.layer as usize;
            let e = key.expert as usize;
            if l >= num_layers || e >= num_experts {
                return Err(Error::Config(format!(
                    "expert key (layer={l}, expert={e}) out of bounds ({num_layers}x{num_experts})"
                )));
            }
            if data.len() != raw_bytes {
                return Err(Error::Config(format!(
                    "expert (layer={l}, expert={e}) byte length {} != expected {raw_bytes}",
                    data.len()
                )));
            }
            ordered[l * num_experts + e] = Some(data.as_slice());
        }

        for (slot, blob) in ordered.iter().enumerate() {
            if blob.is_none() {
                let l = slot / num_experts.max(1);
                let e = slot % num_experts.max(1);
                return Err(Error::Config(format!(
                    "missing expert blob for (layer={l}, expert={e})"
                )));
            }
        }

        let index_bytes = total_experts
            .checked_mul(MMOE_INDEX_ENTRY_BYTES)
            .ok_or_else(|| Error::Config("index size overflow".into()))?;
        let header_and_index = MMOE_HEADER_BYTES + index_bytes;
        let data_start = align_up(header_and_index, MMOE_ALIGNMENT);
        let pad_after_index = data_start - header_and_index;
        let blob_pad_len = aligned_bytes - raw_bytes;

        let file = File::create(path)?;
        let mut writer = BufWriter::new(file);

        let mut hdr_buf = [0u8; MMOE_HEADER_BYTES];
        hdr_buf[0..8].copy_from_slice(&MMOE_MAGIC);
        hdr_buf[8..10].copy_from_slice(&header.num_layers.to_le_bytes());
        hdr_buf[10..12].copy_from_slice(&header.num_experts.to_le_bytes());
        hdr_buf[12..16].copy_from_slice(&header.hidden_size.to_le_bytes());
        hdr_buf[16..20].copy_from_slice(&header.moe_intermediate_size.to_le_bytes());
        hdr_buf[20] = header.quant as u8;
        hdr_buf[21..24].copy_from_slice(&[0u8; 3]);
        hdr_buf[24..28].copy_from_slice(&header.expert_raw_bytes.to_le_bytes());
        hdr_buf[28..32].copy_from_slice(&header.expert_aligned_bytes.to_le_bytes());
        writer.write_all(&hdr_buf)?;

        // Match pack_qwen4_mobile.py: struct.pack("<HHIQ", shard_id, reserved, byte_len, offset)
        let mut entry_buf = [0u8; MMOE_INDEX_ENTRY_BYTES];
        for slot in 0..total_experts {
            let offset = (data_start + slot * aligned_bytes) as u64;
            entry_buf[0..2].copy_from_slice(&0u16.to_le_bytes());
            entry_buf[2..4].copy_from_slice(&0u16.to_le_bytes());
            entry_buf[4..8].copy_from_slice(&header.expert_raw_bytes.to_le_bytes());
            entry_buf[8..16].copy_from_slice(&offset.to_le_bytes());
            writer.write_all(&entry_buf)?;
        }

        if pad_after_index > 0 {
            let zeros = vec![0u8; pad_after_index];
            writer.write_all(&zeros)?;
        }

        let blob_pad = vec![0u8; blob_pad_len];
        for blob in ordered.into_iter().flatten() {
            writer.write_all(blob)?;
            if !blob_pad.is_empty() {
                writer.write_all(&blob_pad)?;
            }
        }
        writer.flush()?;
        Ok(())
    }

    pub fn header(&self) -> &MmoeHeader {
        &self.inner.header
    }

    pub fn fetch_experts(&self, keys: &[ExpertKey]) -> Result<Vec<Arc<ExpertBlob>>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }

        let mut results: Vec<Option<Arc<ExpertBlob>>> = vec![None; keys.len()];
        let mut missed_positions: Vec<(usize, usize)> = Vec::new();
        let mut unique_misses: Vec<(ExpertKey, MmoeIndexEntry)> = Vec::new();
        let mut unique_map: HashMap<ExpertKey, usize> = HashMap::new();

        {
            let mut cache = self
                .inner
                .cache
                .lock()
                .map_err(|_| Error::Config("MmoeStore LRU cache lock poisoned".into()))?;
            for (pos, &key) in keys.iter().enumerate() {
                if let Some(blob) = cache.get(key) {
                    results[pos] = Some(blob);
                } else {
                    let miss_idx = if let Some(&existing) = unique_map.get(&key) {
                        existing
                    } else {
                        let entry = self.inner.index_entry(key)?;
                        let idx = unique_misses.len();
                        unique_misses.push((key, entry));
                        unique_map.insert(key, idx);
                        idx
                    };
                    missed_positions.push((pos, miss_idx));
                }
            }
        }

        if !unique_misses.is_empty() {
            let fetched: Vec<Arc<ExpertBlob>> = if unique_misses.len() == 1 {
                let (key, entry) = unique_misses[0];
                vec![self.inner.read_blob_from_disk(key, entry)?]
            } else {
                unique_misses
                    .par_iter()
                    .map(|&(key, entry)| self.inner.read_blob_from_disk(key, entry))
                    .collect::<Result<Vec<_>>>()?
            };

            {
                let mut cache = self
                    .inner
                    .cache
                    .lock()
                    .map_err(|_| Error::Config("MmoeStore LRU cache lock poisoned".into()))?;
                for blob in &fetched {
                    cache.insert(Arc::clone(blob));
                }
            }

            for (pos, miss_idx) in missed_positions {
                results[pos] = Some(Arc::clone(&fetched[miss_idx]));
            }
        }

        let mut out = Vec::with_capacity(results.len());
        for item in results {
            let blob =
                item.ok_or_else(|| Error::Config("internal error: missing expert result".into()))?;
            out.push(blob);
        }
        Ok(out)
    }

    pub fn prefetch_experts(&self, keys: &[ExpertKey]) {
        if keys.is_empty() {
            return;
        }

        let mut to_prefetch: Vec<(ExpertKey, MmoeIndexEntry)> = Vec::new();
        {
            let Ok(cache) = self.inner.cache.lock() else {
                return;
            };
            if cache.max_slots() == 0 {
                return;
            }
            for &key in keys {
                if to_prefetch.len() >= MAX_PREFETCH_BATCH {
                    break;
                }
                if !cache.contains_key(key) && !to_prefetch.iter().any(|(k, _)| *k == key) {
                    if let Ok(entry) = self.inner.index_entry(key) {
                        to_prefetch.push((key, entry));
                    }
                }
            }
        }

        if to_prefetch.is_empty() {
            return;
        }

        let inner = Arc::clone(&self.inner);
        rayon::spawn(move || {
            for (key, entry) in to_prefetch {
                let should_read = inner
                    .cache
                    .lock()
                    .map(|c| c.max_slots() > 0 && !c.contains_key(key))
                    .unwrap_or(false);
                if !should_read {
                    continue;
                }
                if let Ok(blob) = inner.read_blob_from_disk(key, entry) {
                    if let Ok(mut cache) = inner.cache.lock() {
                        if cache.max_slots() > 0 && !cache.contains_key(key) {
                            cache.insert(blob);
                        }
                    }
                }
            }
        });
    }

    pub fn trim(&self, level: TrimLevel) {
        let initial = self.inner.initial_cap_bytes;
        let target_cap = match level {
            TrimLevel::Full => initial,
            TrimLevel::TtsCoResident => {
                let proportional = initial.saturating_mul(61) / 100;
                proportional.min(TTS_CORESIDENT_CAP_BYTES)
            }
            TrimLevel::Background => {
                let proportional = initial.saturating_mul(16) / 100;
                proportional.min(BACKGROUND_CAP_BYTES)
            }
            TrimLevel::Critical => 0,
        };

        if let Ok(mut cache) = self.inner.cache.lock() {
            cache.trim(target_cap);
        }
    }

    pub fn stats(&self) -> MmoeStats {
        let mut st = self
            .inner
            .cache
            .lock()
            .map(|c| c.stats())
            .unwrap_or_default();
        st.bytes_read_from_disk = self.inner.bytes_read_from_disk.load(Ordering::Relaxed);
        st.uses_mmap_for_experts = false;
        st
    }
}

fn resolve_shard_paths(manifest_or_dir: &Path) -> Result<Vec<PathBuf>> {
    if manifest_or_dir.is_dir() {
        let manifest_path = manifest_or_dir.join("manifest.json");
        if manifest_path.is_file() {
            return read_manifest_shards(&manifest_path, manifest_or_dir);
        }
        let mut mmoe_files: Vec<PathBuf> = std::fs::read_dir(manifest_or_dir)?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("mmoe"))
            .collect();
        mmoe_files.sort();
        if mmoe_files.is_empty() {
            return Err(Error::Config(format!(
                "directory {} has neither manifest.json nor .mmoe shards",
                manifest_or_dir.display()
            )));
        }
        return Ok(mmoe_files);
    }

    if manifest_or_dir.file_name().and_then(|s| s.to_str()) == Some("manifest.json") {
        let base_dir = manifest_or_dir.parent().unwrap_or_else(|| Path::new("."));
        return read_manifest_shards(manifest_or_dir, base_dir);
    }

    Ok(vec![manifest_or_dir.to_path_buf()])
}

fn read_manifest_shards(manifest_path: &Path, base_dir: &Path) -> Result<Vec<PathBuf>> {
    let raw = std::fs::read_to_string(manifest_path)?;
    let mut manifest: MmoeManifest = serde_json::from_str(&raw)
        .map_err(|e| Error::Config(format!("invalid MMOE manifest.json: {e}")))?;
    if manifest.format != "MMOE0001" {
        return Err(Error::Config(format!(
            "unsupported MMOE manifest format '{}'",
            manifest.format
        )));
    }
    manifest.shards.sort_by_key(|s| s.shard_id);
    for (expected_id, shard) in manifest.shards.iter().enumerate() {
        if shard.shard_id as usize != expected_id {
            return Err(Error::Config(format!(
                "non-contiguous shard_id {} (expected {expected_id})",
                shard.shard_id
            )));
        }
    }
    Ok(manifest
        .shards
        .into_iter()
        .map(|s| base_dir.join(s.filename))
        .collect())
}

fn parse_header(buf: &[u8; MMOE_HEADER_BYTES]) -> Result<MmoeHeader> {
    if buf[0..8] != MMOE_MAGIC {
        return Err(Error::Config("invalid MMOE magic header".into()));
    }
    let num_layers = u16::from_le_bytes([buf[8], buf[9]]);
    let num_experts = u16::from_le_bytes([buf[10], buf[11]]);
    let hidden_size = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    let moe_intermediate_size = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let quant = ExpertQuant::from_u8(buf[20])
        .ok_or_else(|| Error::Config(format!("unknown MMOE ExpertQuant id {}", buf[20])))?;
    let expert_raw_bytes = u32::from_le_bytes([buf[24], buf[25], buf[26], buf[27]]);
    let expert_aligned_bytes = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);

    if expert_aligned_bytes == 0 || expert_aligned_bytes < expert_raw_bytes {
        return Err(Error::Config(format!(
            "invalid MMOE header sizes: raw={expert_raw_bytes}, aligned={expert_aligned_bytes}"
        )));
    }

    Ok(MmoeHeader {
        num_layers,
        num_experts,
        hidden_size,
        moe_intermediate_size,
        quant,
        expert_raw_bytes,
        expert_aligned_bytes,
    })
}

fn parse_index_entry(chunk: &[u8]) -> MmoeIndexEntry {
    // Matches pack_qwen4_mobile.py: struct.pack("<HHIQ", shard_id, reserved, byte_len, offset)
    let shard_id = u16::from_le_bytes([chunk[0], chunk[1]]);
    let byte_len = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
    let offset = u64::from_le_bytes([
        chunk[8], chunk[9], chunk[10], chunk[11], chunk[12], chunk[13], chunk[14], chunk[15],
    ]);
    MmoeIndexEntry {
        shard_id,
        offset,
        byte_len,
    }
}

#[inline]
const fn align_up(value: usize, alignment: usize) -> usize {
    value.div_ceil(alignment) * alignment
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
    fn lru_evicts_least_recently_used_and_respects_cap() {
        let mut cache = ExpertLruCache::new(3 * 4096, 4096);
        let k = |e: u16| ExpertKey {
            layer: 0,
            expert: e,
        };
        let b = |e: u16| {
            Arc::new(ExpertBlob {
                key: k(e),
                data: vec![e as u8; 64],
            })
        };

        cache.insert(b(0));
        cache.insert(b(1));
        cache.insert(b(2));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.resident_bytes(), 3 * 4096);

        // Touch 0 so 1 becomes LRU
        assert!(cache.get(k(0)).is_some());
        cache.insert(b(3));
        assert_eq!(cache.len(), 3);
        assert!(cache.get(k(1)).is_none());
        assert!(cache.get(k(0)).is_some());
        assert!(cache.get(k(2)).is_some());
        assert!(cache.get(k(3)).is_some());

        cache.trim(4096);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.resident_bytes(), 4096);
        assert!(cache.get(k(3)).is_some());

        cache.trim(0);
        assert!(cache.is_empty());
        assert_eq!(cache.resident_bytes(), 0);
    }

    #[test]
    fn open_manifest_dir_and_prefetch_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "metanoia_mmoe_manifest_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let shard_name = "experts_shard_00.mmoe";
        let shard_path = dir.join(shard_name);
        let raw_bytes = 256u32;
        let aligned_bytes = MMOE_ALIGNMENT as u32;
        let header = MmoeHeader {
            num_layers: 2,
            num_experts: 4,
            hidden_size: 256,
            moe_intermediate_size: 256,
            quant: ExpertQuant::Iq2S,
            expert_raw_bytes: raw_bytes,
            expert_aligned_bytes: aligned_bytes,
        };
        let mut experts = Vec::new();
        for l in 0..2u16 {
            for e in 0..4u16 {
                let fill = ((l + 1) * 17 + e) as u8;
                experts.push((
                    ExpertKey {
                        layer: l,
                        expert: e,
                    },
                    vec![fill; raw_bytes as usize],
                ));
            }
        }
        MmoeStore::write_single_shard(&shard_path, &header, &experts).unwrap();

        let manifest = format!(
            r#"{{
  "format": "MMOE0001",
  "shards": [
    {{ "shard_id": 0, "filename": "{shard_name}" }}
  ]
}}"#
        );
        std::fs::write(dir.join("manifest.json"), manifest).unwrap();

        let store = MmoeStore::open(&dir, 8 * MMOE_ALIGNMENT).unwrap();
        assert_eq!(store.header().num_layers, 2);
        assert_eq!(store.header().num_experts, 4);
        assert!(!store.stats().uses_mmap_for_experts);

        // Prefetch and then fetch
        let keys = vec![
            ExpertKey {
                layer: 0,
                expert: 1,
            },
            ExpertKey {
                layer: 1,
                expert: 3,
            },
            ExpertKey {
                layer: 0,
                expert: 1,
            }, // duplicate key in batch
        ];
        store.prefetch_experts(&keys);
        let blobs = store.fetch_experts(&keys).unwrap();
        assert_eq!(blobs.len(), 3);
        assert_eq!(blobs[0].data[0], 18);
        assert_eq!(blobs[1].data[0], 37);
        assert_eq!(blobs[2].data[0], 18);
        assert!(!store.stats().uses_mmap_for_experts);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
