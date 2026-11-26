//! Neural-net primitives on candle tensors: RMSNorm, SwiGLU, softmax and a
//! linear layer over quantized (`QMatMul`) weights. Compute is F32 on the
//! tensor's device; Q8_0 weights stay quantized and go through candle's
//! quantized matmul.

use candle_core::quantized::{QMatMul, QTensor};
use candle_core::{Device, Module, Tensor};

use crate::gguf::GgufFile;
use crate::Result;

/// `y = x W^T + b` with `W` kept in its storage type (Q8_0 or dense).
#[derive(Debug, Clone)]
pub struct Linear {
    weight: QMatMul,
    bias: Option<Tensor>,
}

impl Linear {
    pub fn new(weight: QTensor, bias: Option<Tensor>) -> Result<Self> {
        Ok(Self {
            weight: QMatMul::from_qtensor(weight)?,
            bias,
        })
    }

    /// `x` is `[rows, in]`; the result is `[rows, out]`.
    pub fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = self.weight.forward(x)?;
        match &self.bias {
            Some(b) => Ok(y.broadcast_add(b)?),
            None => Ok(y),
        }
    }
}

/// Loads a linear layer: weight `name` (quantized storage kept) and optional bias.
pub fn load_linear(
    gguf: &GgufFile,
    name: &str,
    bias: Option<&str>,
    device: &Device,
) -> Result<Linear> {
    let weight = gguf.load_qtensor(name, device)?;
    let bias = match bias {
        Some(b) => Some(load_dense(gguf, b, device)?),
        None => None,
    };
    Linear::new(weight, bias)
}

/// Loads a tensor as dense F32 on `device` (norm gains, biases, small tables).
pub fn load_dense(gguf: &GgufFile, name: &str, device: &Device) -> Result<Tensor> {
    Ok(gguf.load_qtensor(name, device)?.dequantize(device)?)
}

/// RMSNorm over the last axis: `x / sqrt(mean(x^2) + eps) * weight`.
pub fn rms_norm(x: &Tensor, weight: &Tensor, eps: f32) -> Result<Tensor> {
    let last = x.rank() - 1;
    let mean_sq = x.sqr()?.mean_keepdim(last)?;
    let inv = (mean_sq + f64::from(eps))?.powf(-0.5)?;
    Ok(x.broadcast_mul(&inv)?.broadcast_mul(weight)?)
}

/// `x * sigmoid(x)`.
pub fn silu(x: &Tensor) -> Result<Tensor> {
    let denom = (x.neg()?.exp()? + 1.0)?;
    Ok(x.broadcast_div(&denom)?)
}

/// SwiGLU gate: `silu(gate) * up`, same as ggml `swiglu_split`.
pub fn swiglu(gate: &Tensor, up: &Tensor) -> Result<Tensor> {
    Ok(silu(gate)?.broadcast_mul(up)?)
}

/// Softmax over the last axis (max-subtracted for stability).
pub fn softmax_last(x: &Tensor) -> Result<Tensor> {
    let last = x.rank() - 1;
    let max = x.max_keepdim(last)?;
    let e = x.broadcast_sub(&max)?.exp()?;
    let sum = e.sum_keepdim(last)?;
    Ok(e.broadcast_div(&sum)?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use candle_core::quantized::GgmlDType;
    use candle_core::DType;

    fn values(t: &Tensor) -> Vec<f32> {
        t.flatten_all().unwrap().to_vec1::<f32>().unwrap()
    }

    fn assert_close(got: &[f32], want: &[f32], tol: f32) {
        assert_eq!(got.len(), want.len(), "len");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= tol, "got {got:?}, want {want:?}");
        }
    }

    #[test]
    fn rms_norm_matches_formula() {
        // x = [1, 2, 3, 4]: mean(x^2) = 7.5, inv = 1/sqrt(7.5 + eps).
        let x = Tensor::from_vec(vec![1f32, 2., 3., 4.], (1, 4), &Device::Cpu).unwrap();
        let w = Tensor::from_vec(vec![1f32, 0.5, 2., -1.], 4, &Device::Cpu).unwrap();
        let y = rms_norm(&x, &w, 1e-6).unwrap();
        let inv = 1.0f32 / (7.5f32 + 1e-6).sqrt();
        let want = [inv, inv * 2.0 * 0.5, inv * 3.0 * 2.0, -(inv * 4.0)];
        assert_close(&values(&y), &want, 1e-6);
        // Without gain the output has unit mean square.
        let ones = Tensor::ones(4, DType::F32, &Device::Cpu).unwrap();
        let plain = values(&rms_norm(&x, &ones, 0.0).unwrap());
        let ms: f32 = plain.iter().map(|v| v * v).sum::<f32>() / 4.0;
        assert!((ms - 1.0).abs() < 1e-5);
    }

    #[test]
    fn swiglu_matches_silu_times_up() {
        let g = Tensor::from_vec(vec![0f32, 1.0, -2.0], (1, 3), &Device::Cpu).unwrap();
        let u = Tensor::from_vec(vec![3f32, 2.0, -1.0], (1, 3), &Device::Cpu).unwrap();
        let y = swiglu(&g, &u).unwrap();
        // silu(0) = 0, silu(1) = 0.731058579, silu(-2) = -0.238405831.
        let want = [0.0, 0.731_058_6 * 2.0, -0.238_405_83 * -1.0];
        assert_close(&values(&y), &want, 1e-6);
    }

    #[test]
    fn softmax_rows_sum_to_one_and_mask_to_zero() {
        let x = Tensor::from_vec(
            vec![0f32, 0.0, f32::NEG_INFINITY, 1.0, 2.0, 3.0],
            (2, 3),
            &Device::Cpu,
        )
        .unwrap();
        let v = values(&softmax_last(&x).unwrap());
        assert_close(&v[..3], &[0.5, 0.5, 0.0], 1e-6);
        let e: Vec<f32> = [1f32, 2.0, 3.0].iter().map(|z| z.exp()).collect();
        let s: f32 = e.iter().sum();
        assert_close(&v[3..], &[e[0] / s, e[1] / s, e[2] / s], 1e-6);
    }

    #[test]
    fn linear_applies_weight_transpose_and_bias() {
        // Weight [out=2, in=3] as candle stores it; y = x W^T + b.
        let w = Tensor::from_vec(vec![1f32, 0., 0., 0., 1., 2.], (2, 3), &Device::Cpu).unwrap();
        let q = QTensor::quantize(&w, GgmlDType::F32).unwrap();
        let b = Tensor::from_vec(vec![10f32, -1.0], 2, &Device::Cpu).unwrap();
        let lin = Linear::new(q, Some(b)).unwrap();
        let x = Tensor::from_vec(vec![1f32, 2., 3.], (1, 3), &Device::Cpu).unwrap();
        // row 0: [1, 0, 0] . x + 10 = 11; row 1: [0, 1, 2] . x - 1 = 2 + 6 - 1 = 7.
        assert_close(&values(&lin.forward(&x).unwrap()), &[11.0, 7.0], 1e-5);
    }
}
