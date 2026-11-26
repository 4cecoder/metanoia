//! GGUF access: memory-mapped file, typed metadata getters, tensor listing and
//! quantized tensor loading. Mirrors qwentts.cpp `src/gguf-weights.h`, with
//! candle's pure-Rust GGUF reader doing the parsing.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use candle_core::quantized::gguf_file::{Content, Value};
use candle_core::quantized::{GgmlDType, QTensor};
use candle_core::Device;
use memmap2::Mmap;

use crate::{Error, Result};

/// Name, shape (candle order) and storage dtype of one tensor in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorDesc {
    pub name: String,
    pub shape: Vec<usize>,
    pub dtype: GgmlDType,
}

/// An opened GGUF file. The bytes stay mapped for the life of the value;
/// tensors are copied out on `load_qtensor`.
pub struct GgufFile {
    path: PathBuf,
    content: Content,
    mmap: Mmap,
}

impl std::fmt::Debug for GgufFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GgufFile")
            .field("path", &self.path)
            .field("tensors", &self.content.tensor_infos.len())
            .field("metadata_keys", &self.content.metadata.len())
            .field("bytes", &self.mmap.len())
            .finish()
    }
}

/// Integer metadata as u32. GGUF writers store these as I32 (mrope sections,
/// upsampling ratios, ...), and the C++ loader reads the raw bits as u32. Accept any
/// integer that fits in u32; negative or wider values are an error.
fn value_as_u32(v: &Value) -> candle_core::Result<u32> {
    let wide: i128 = match v {
        Value::U8(x) => i128::from(*x),
        Value::U16(x) => i128::from(*x),
        Value::U32(x) => i128::from(*x),
        Value::U64(x) => i128::from(*x),
        Value::I8(x) => i128::from(*x),
        Value::I16(x) => i128::from(*x),
        Value::I32(x) => i128::from(*x),
        Value::I64(x) => i128::from(*x),
        other => {
            return Err(candle_core::Error::msg(format!(
                "not an integer: {other:?}"
            )))
        }
    };
    u32::try_from(wide).map_err(|_| candle_core::Error::msg(format!("{wide} does not fit in u32")))
}

impl GgufFile {
    /// Maps `path` read-only and parses its header. Fails if any tensor's data
    /// extends past the end of the file (truncated download), like the C++ loader.
    #[allow(unsafe_code)] // memmap2 requires `unsafe` to map a file; see SAFETY below.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = std::fs::File::open(&path)?;
        // SAFETY: the map is read-only and this process never writes through it.
        // Concurrent external truncation of a model file is outside what we guard against,
        // same as the C++ mmap loader.
        let mmap = unsafe { Mmap::map(&file)? };
        let content = Content::read(&mut Cursor::new(&mmap[..]))?;
        let gguf = Self {
            path,
            content,
            mmap,
        };
        gguf.check_bounds()?;
        Ok(gguf)
    }

    fn check_bounds(&self) -> Result<()> {
        let file_size = self.mmap.len() as u64;
        for (name, info) in &self.content.tensor_infos {
            let elems = info.shape.elem_count();
            let block = info.ggml_dtype.block_size();
            let nbytes = (elems / block * info.ggml_dtype.type_size()) as u64;
            let end = self
                .content
                .tensor_data_offset
                .saturating_add(info.offset)
                .saturating_add(nbytes);
            if end > file_size {
                return Err(Error::Truncated {
                    tensor: name.clone(),
                    end,
                    file_size,
                });
            }
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn metadata(&self, key: &str) -> Option<&Value> {
        self.content.metadata.get(key)
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.content.metadata.contains_key(key)
    }

    fn typed<T>(&self, key: &str, read: impl Fn(&Value) -> candle_core::Result<T>) -> Result<T> {
        let value = self
            .metadata(key)
            .ok_or_else(|| Error::MissingKey(key.to_string()))?;
        read(value).map_err(|e| Error::WrongType {
            key: key.to_string(),
            reason: e.to_string(),
        })
    }

    pub fn get_u32(&self, key: &str) -> Result<u32> {
        self.typed(key, value_as_u32)
    }

    pub fn get_f32(&self, key: &str) -> Result<f32> {
        self.typed(key, |v| v.to_f32())
    }

    pub fn get_bool(&self, key: &str) -> Result<bool> {
        self.typed(key, |v| v.to_bool())
    }

    pub fn get_str(&self, key: &str) -> Result<&str> {
        let value = self
            .metadata(key)
            .ok_or_else(|| Error::MissingKey(key.to_string()))?;
        value
            .to_string()
            .map(|s| s.as_str())
            .map_err(|e| Error::WrongType {
                key: key.to_string(),
                reason: e.to_string(),
            })
    }

    pub fn get_u32_array(&self, key: &str) -> Result<Vec<u32>> {
        self.typed(key, |v| v.to_vec()?.iter().map(value_as_u32).collect())
    }

    pub fn get_string_array(&self, key: &str) -> Result<Vec<String>> {
        self.typed(key, |v| {
            v.to_vec()?.iter().map(|x| x.to_string().cloned()).collect()
        })
    }

    /// All tensors, ordered by their position in the data section.
    pub fn tensors(&self) -> Vec<TensorDesc> {
        let mut infos: Vec<(&String, &candle_core::quantized::gguf_file::TensorInfo)> =
            self.content.tensor_infos.iter().collect();
        infos.sort_by(|a, b| a.1.offset.cmp(&b.1.offset).then_with(|| a.0.cmp(b.0)));
        infos
            .into_iter()
            .map(|(name, info)| TensorDesc {
                name: name.clone(),
                shape: info.shape.dims().to_vec(),
                dtype: info.ggml_dtype,
            })
            .collect()
    }

    pub fn has_tensor(&self, name: &str) -> bool {
        self.content.tensor_infos.contains_key(name)
    }

    /// Reads one tensor, keeping its quantized storage, onto `device`.
    pub fn load_qtensor(&self, name: &str, device: &Device) -> Result<QTensor> {
        if !self.has_tensor(name) {
            return Err(Error::MissingTensor(name.to_string()));
        }
        let mut reader = Cursor::new(&self.mmap[..]);
        Ok(self.content.tensor(&mut reader, name, device)?)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use candle_core::quantized::gguf_file;
    use candle_core::Tensor;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("metanoia-qwen-{}-{tag}.gguf", std::process::id()))
    }

    /// Writes a small GGUF with typed metadata and one F32 tensor of shape [2, 32].
    fn write_fixture(tag: &str) -> std::result::Result<PathBuf, Box<dyn std::error::Error>> {
        let path = temp_path(tag);
        let mut file = std::fs::File::create(&path)?;
        // Real GGUFs store these integer arrays as I32 (the C++ reads the raw bits as u32).
        let arr = Value::Array(vec![Value::I32(24), Value::I32(20), Value::I32(20)]);
        let small = Value::I32(7);
        let arch = Value::String("qwen3-tts".into());
        let layers = Value::U32(28);
        let freq = Value::F32(1_000_000.0);
        let flag = Value::Bool(true);
        let meta: Vec<(&str, &Value)> = vec![
            ("general.architecture", &arch),
            ("qwen3-tts.talker.block_count", &layers),
            ("qwen3-tts.talker.rope.freq_base", &freq),
            ("qwen3-tts.talker.rope.mrope_interleaved", &flag),
            ("qwen3-tts.talker.rope.mrope_section", &arr),
            ("qwen3-tts.test.signed_u32", &small),
        ];
        let data = Tensor::arange(0f32, 64f32, &Device::Cpu)?.reshape((2, 32))?;
        let qt = QTensor::quantize(&data, GgmlDType::F32)?;
        gguf_file::write(&mut file, &meta, &[("w.test", &qt)])?;
        Ok(path)
    }

    #[test]
    fn typed_getters_read_values() -> TestResult {
        let path = write_fixture("getters")?;
        let g = GgufFile::open(&path)?;
        assert_eq!(g.get_str("general.architecture")?, "qwen3-tts");
        assert_eq!(g.get_u32("qwen3-tts.talker.block_count")?, 28);
        assert_eq!(g.get_f32("qwen3-tts.talker.rope.freq_base")?, 1_000_000.0);
        assert!(g.get_bool("qwen3-tts.talker.rope.mrope_interleaved")?);
        assert_eq!(
            g.get_u32_array("qwen3-tts.talker.rope.mrope_section")?,
            [24, 20, 20]
        );
        assert_eq!(g.get_u32("qwen3-tts.test.signed_u32")?, 7);
        assert!(g.has_key("general.architecture"));
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn missing_and_mistyped_keys_are_errors() -> TestResult {
        let path = write_fixture("errors")?;
        let g = GgufFile::open(&path)?;
        assert!(
            matches!(g.get_u32("no.such.key"), Err(Error::MissingKey(k)) if k == "no.such.key")
        );
        assert!(matches!(
            g.get_u32("general.architecture"),
            Err(Error::WrongType { .. })
        ));
        assert!(matches!(
            g.get_bool("qwen3-tts.test.signed_u32"),
            Err(Error::WrongType { .. })
        ));
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn lists_tensors_and_loads_quantized_data() -> TestResult {
        let path = write_fixture("tensors")?;
        let g = GgufFile::open(&path)?;
        let listed = g.tensors();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "w.test");
        assert_eq!(listed[0].shape, [2, 32]);
        assert_eq!(listed[0].dtype, GgmlDType::F32);
        let t = g
            .load_qtensor("w.test", &Device::Cpu)?
            .dequantize(&Device::Cpu)?;
        assert_eq!(t.dims(), [2, 32]);
        let flat = t.flatten_all()?.to_vec1::<f32>()?;
        assert_eq!(flat[0], 0.0);
        assert_eq!(flat[63], 63.0);
        assert!(matches!(
            g.load_qtensor("nope", &Device::Cpu),
            Err(Error::MissingTensor(_))
        ));
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn truncated_file_is_rejected_at_open() -> TestResult {
        let path = write_fixture("truncated")?;
        let len = std::fs::metadata(&path)?.len();
        let file = std::fs::OpenOptions::new().write(true).open(&path)?;
        file.set_len(len - 16)?;
        drop(file);
        let res = GgufFile::open(&path);
        assert!(matches!(res, Err(Error::Truncated { .. })), "got {res:?}");
        std::fs::remove_file(&path)?;
        Ok(())
    }
}
