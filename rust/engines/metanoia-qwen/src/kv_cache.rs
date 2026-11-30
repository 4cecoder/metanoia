//! Per-layer key/value cache for the Talker LM, after qwentts.cpp `src/kv-cache.h`.
//!
//! Buffers are allocated once for `max_seq` positions and never reallocate.
//! Layout per layer and per K/V: `[n_kv_heads, max_seq, head_dim]` F32. A write
//! lands at the current length; `advance` moves the head once all layers have
//! written. `reset` and `truncate` rewind the head so the next forward starts
//! again from that position.

use candle_core::{DType, Device, Tensor};

use crate::{Error, Result};

#[derive(Debug)]
pub struct KvCache {
    n_kv_heads: usize,
    head_dim: usize,
    max_seq: usize,
    len: usize,
    keys: Vec<Tensor>,
    values: Vec<Tensor>,
}

impl KvCache {
    pub fn new(
        n_layers: usize,
        n_kv_heads: usize,
        head_dim: usize,
        max_seq: usize,
        device: &Device,
    ) -> Result<Self> {
        if n_layers == 0 || n_kv_heads == 0 || head_dim == 0 || max_seq == 0 {
            return Err(Error::Config("kv cache dimensions must be non-zero".into()));
        }
        let shape = (n_kv_heads, max_seq, head_dim);
        let mut keys = Vec::with_capacity(n_layers);
        let mut values = Vec::with_capacity(n_layers);
        for _ in 0..n_layers {
            keys.push(Tensor::zeros(shape, DType::F32, device)?);
            values.push(Tensor::zeros(shape, DType::F32, device)?);
        }
        Ok(Self {
            n_kv_heads,
            head_dim,
            max_seq,
            len: 0,
            keys,
            values,
        })
    }

    /// Number of positions currently valid in the cache.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn capacity(&self) -> usize {
        self.max_seq
    }

    pub fn n_layers(&self) -> usize {
        self.keys.len()
    }

    /// Rewinds to zero positions (start of a fresh sequence).
    pub fn reset(&mut self) {
        self.len = 0;
    }

    /// Rewinds to `len` positions. Fails if `len` is past the current length.
    pub fn truncate(&mut self, len: usize) -> Result<()> {
        if len > self.len {
            return Err(Error::Config(format!(
                "kv truncate to {len} past current length {}",
                self.len
            )));
        }
        self.len = len;
        Ok(())
    }

    /// Writes `k` and `v`, each `[n_kv_heads, T, head_dim]`, for `layer` at the
    /// current length. The length does not move until [`KvCache::advance`].
    pub fn write(&self, layer: usize, k: &Tensor, v: &Tensor) -> Result<()> {
        self.check_new(layer, k, v)?;
        self.keys[layer].slice_set(k, 1, self.len)?;
        self.values[layer].slice_set(v, 1, self.len)?;
        Ok(())
    }

    /// Moves the head forward by `n` positions after every layer has written.
    pub fn advance(&mut self, n: usize) -> Result<()> {
        if self.len + n > self.max_seq {
            return Err(Error::Config(format!(
                "kv cache overflow: {} + {n} > {}",
                self.len, self.max_seq
            )));
        }
        self.len += n;
        Ok(())
    }

    /// Keys and values for `layer` covering the first `total` positions,
    /// each `[n_kv_heads, total, head_dim]`, contiguous.
    pub fn view(&self, layer: usize, total: usize) -> Result<(Tensor, Tensor)> {
        if layer >= self.keys.len() || total > self.max_seq {
            return Err(Error::Config(format!(
                "kv view layer {layer} total {total} out of range"
            )));
        }
        let k = self.keys[layer].narrow(1, 0, total)?.contiguous()?;
        let v = self.values[layer].narrow(1, 0, total)?.contiguous()?;
        Ok((k, v))
    }

    /// Runs `f` on layer `layer`'s cached keys and values in place: `[heads][max_seq][hd]`
    /// f32 slices plus the per-head row stride (`max_seq`). No copy, unlike [`KvCache::view`],
    /// which re-copies the whole history every decode step. `None` off the CPU (use `view`).
    pub fn with_host_layer<R>(
        &self,
        layer: usize,
        f: impl FnOnce(&[f32], &[f32], usize) -> R,
    ) -> Result<Option<R>> {
        if layer >= self.keys.len() {
            return Err(Error::Config(format!("kv layer {layer} out of range")));
        }
        let (ks, kl) = self.keys[layer].storage_and_layout();
        let (vs, vl) = self.values[layer].storage_and_layout();
        match (&*ks, &*vs) {
            (candle_core::Storage::Cpu(k), candle_core::Storage::Cpu(v))
                if kl.is_contiguous() && vl.is_contiguous() =>
            {
                let k = &k.as_slice::<f32>()?[kl.start_offset()..];
                let v = &v.as_slice::<f32>()?[vl.start_offset()..];
                Ok(Some(f(k, v, self.max_seq)))
            }
            _ => Ok(None),
        }
    }

    fn check_new(&self, layer: usize, k: &Tensor, v: &Tensor) -> Result<()> {
        if layer >= self.keys.len() {
            return Err(Error::Config(format!("kv layer {layer} out of range")));
        }
        let (heads, t, d) = k.dims3()?;
        if v.dims() != k.dims() || heads != self.n_kv_heads || d != self.head_dim {
            return Err(Error::Config(format!(
                "kv write shape {:?} does not match [{}, T, {}]",
                k.dims(),
                self.n_kv_heads,
                self.head_dim
            )));
        }
        if self.len + t > self.max_seq {
            return Err(Error::Config(format!(
                "kv cache overflow: {} + {t} > {}",
                self.len, self.max_seq
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn block(heads: usize, t: usize, d: usize, base: f32) -> Tensor {
        let data: Vec<f32> = (0..heads * t * d).map(|i| base + i as f32).collect();
        Tensor::from_vec(data, (heads, t, d), &Device::Cpu).unwrap()
    }

    fn vals(t: &Tensor) -> Vec<f32> {
        t.flatten_all().unwrap().to_vec1::<f32>().unwrap()
    }

    #[test]
    fn append_then_view_returns_written_rows_in_order() {
        let mut c = KvCache::new(2, 2, 3, 8, &Device::Cpu).unwrap();
        assert!(c.is_empty());
        assert_eq!(c.capacity(), 8);
        // Two heads, three dims; first write 2 positions, then 1 more.
        let k1 = block(2, 2, 3, 0.0);
        let v1 = block(2, 2, 3, 100.0);
        c.write(1, &k1, &v1).unwrap();
        c.advance(2).unwrap();
        assert_eq!(c.len(), 2);
        let k2 = block(2, 1, 3, 1000.0);
        c.write(1, &k2, &k2).unwrap();
        c.advance(1).unwrap();
        let (k, v) = c.view(1, 3).unwrap();
        assert_eq!(k.dims(), [2, 3, 3]);
        // head 0: rows 0,1 from k1 (values 0..6), row 2 from k2 (1000..1003).
        let kv = vals(&k);
        assert_eq!(&kv[0..6], &[0., 1., 2., 3., 4., 5.]);
        assert_eq!(&kv[6..9], &[1000., 1001., 1002.]);
        // head 1 starts at element 9 of the cache layout: its rows 0,1 are k1 head 1.
        assert_eq!(&kv[9..12], &[6., 7., 8.]);
        assert_eq!(vals(&v)[0], 100.0);
        // Other layer untouched.
        let (k0, _) = c.view(0, 3).unwrap();
        // The in-place host view sees the same rows as the copying view, at stride max_seq.
        let (kc, _) = c.view(1, 3).unwrap();
        let kc: Vec<f32> = kc.flatten_all().unwrap().to_vec1().unwrap();
        let same = c
            .with_host_layer(1, |k, _v, stride| {
                let (heads, hd, total) = (2usize, 3usize, 3usize);
                (0..heads).all(|h| {
                    (0..total).all(|r| {
                        k[(h * stride + r) * hd..(h * stride + r + 1) * hd]
                            == kc[(h * total + r) * hd..(h * total + r + 1) * hd]
                    })
                })
            })
            .unwrap();
        assert_eq!(same, Some(true));
        assert!(vals(&k0).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn truncate_and_reset_rewind_the_head() {
        let mut c = KvCache::new(1, 1, 2, 4, &Device::Cpu).unwrap();
        c.write(0, &block(1, 3, 2, 0.0), &block(1, 3, 2, 0.0))
            .unwrap();
        c.advance(3).unwrap();
        assert!(c.truncate(4).is_err());
        c.truncate(1).unwrap();
        assert_eq!(c.len(), 1);
        c.write(0, &block(1, 1, 2, 50.0), &block(1, 1, 2, 50.0))
            .unwrap();
        c.advance(1).unwrap();
        let (k, _) = c.view(0, 2).unwrap();
        assert_eq!(vals(&k), [0.0, 1.0, 50.0, 51.0]);
        c.reset();
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn overflow_and_shape_mismatch_are_errors() {
        let mut c = KvCache::new(1, 1, 2, 2, &Device::Cpu).unwrap();
        assert!(c
            .write(0, &block(1, 3, 2, 0.0), &block(1, 3, 2, 0.0))
            .is_err());
        assert!(c
            .write(0, &block(1, 1, 4, 0.0), &block(1, 1, 4, 0.0))
            .is_err());
        assert!(c
            .write(1, &block(1, 1, 2, 0.0), &block(1, 1, 2, 0.0))
            .is_err());
        assert!(c.advance(3).is_err());
        assert!(c.view(0, 3).is_err());
    }
}
