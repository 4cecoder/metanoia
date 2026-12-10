//! Pure-Rust photo-to-chibi narrator avatar generator powered by `SD-Turbo` img2img on `candle`.
//!
//! Turns a real portrait photo into a stylized 256x256 circular gold-rimmed chibi badge
//! (`#181A24` ink background, `#D4AF37` gold rim) matching Metanoia's packaged narrator icons.
//! Runs on Apple Metal (macOS) or CPU/NEON (Android/desktop) with live per-step progress callbacks.

use std::path::{Path, PathBuf};
use std::time::Instant;

use candle_core::{DType, Device, IndexOp, Module, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::stable_diffusion::{
    self,
    clip::ClipTextTransformer,
    euler_ancestral_discrete::{
        EulerAncestralDiscreteScheduler, EulerAncestralDiscreteSchedulerConfig,
    },
    schedulers::{PredictionType, Scheduler, TimestepSpacing},
    StableDiffusionConfig,
};
use image::{imageops::FilterType, ImageBuffer, Rgb, RgbImage, Rgba, RgbaImage};
use thiserror::Error;
use tokenizers::models::bpe::BPE;
use tokenizers::Tokenizer;

/// Native SD-Turbo working resolution (512x512).
pub const WORKING_PX: u32 = 512;
/// Uniform Metanoia narrator badge output size (256x256 PNG).
pub const BADGE_PX: u32 = 256;

const INK_BG: [u8; 4] = [0x18, 0x1A, 0x24, 0xFF];
const GOLD_RIM: [u8; 4] = [0xD4, 0xAF, 0x37, 0xFF];
const GOLD_INNER: [u8; 4] = [0xF0, 0xD2, 0x6A, 0xFF];

/// Default locked Metanoia chibi style prompt tuned to match our packaged narrator badges.
pub const DEFAULT_CHIBI_PROMPT: &str = "cute 2d chibi anime character illustration portrait, oversized cute head, big expressive stylized cartoon eyes, clean bold dark ink lineart, warm flat cel-shaded storybook mascot avatar, dark midnight navy background";

/// Negative prompt used with CFG to actively push img2img away from photorealism.
pub const DEFAULT_NEGATIVE_PROMPT: &str = "photorealistic, photograph, realistic photo, real skin texture, skin pores, hyperrealistic, blurry, deformed, horns, extra limbs, text, watermark";

#[derive(Debug, Error)]
pub enum ChibiError {
    #[error("missing SD-Turbo model file: {0}")]
    MissingModel(PathBuf),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("tokenizer error: {0}")]
    Tokenizer(String),
    #[error("candle error: {0}")]
    Candle(#[from] candle_core::Error),
}

pub type Result<T> = std::result::Result<T, ChibiError>;

/// Live generation telemetry emitted to Desktop & Android UIs.
#[derive(Debug, Clone)]
pub struct ChibiProgress {
    pub fraction: f32,
    pub stage: &'static str,
    pub detail: String,
}

/// Generation settings for photo-to-chibi img2img.
#[derive(Debug, Clone)]
pub struct ChibiConfig {
    pub prompt: String,
    pub negative_prompt: String,
    /// Denoising strength in `[0.25, 0.95]`. Higher = more chibi reshaping; lower = closer to photo.
    pub strength: f32,
    /// Classifier-Free Guidance scale (`1.0` = off; `2.0..=3.5` steers SD-Turbo cleanly into 2D chibi).
    pub guidance_scale: f64,
    /// Total SD-Turbo steps (typically 6).
    pub steps: usize,
    /// Deterministic RNG seed.
    pub seed: u64,
    /// Apply gentle pre-VAE big-head / narrow-shoulder chibi silhouette warp.
    pub proportion_warp: bool,
    /// Final circular badge PNG dimension (default 256).
    pub badge_px: u32,
}

impl Default for ChibiConfig {
    fn default() -> Self {
        Self {
            prompt: DEFAULT_CHIBI_PROMPT.to_owned(),
            negative_prompt: DEFAULT_NEGATIVE_PROMPT.to_owned(),
            strength: 0.85,
            guidance_scale: 2.6,
            steps: 6,
            seed: 42,
            proportion_warp: true,
            badge_px: BADGE_PX,
        }
    }
}

/// Timings from a completed generation run (milliseconds).
#[derive(Debug, Clone, Default)]
pub struct ChibiTimings {
    pub clip_ms: u64,
    pub vae_encode_ms: u64,
    pub unet_ms: u64,
    pub vae_decode_ms: u64,
    pub frame_ms: u64,
    pub total_ms: u64,
}

/// Output from [`SdTurboChibiEngine::generate_badge`].
#[derive(Debug)]
pub struct ChibiOutput {
    /// Raw 512x512 SD-Turbo chibi illustration before circular badge framing.
    pub raw_512: RgbImage,
    /// Final 256x256 circular gold-rimmed RGBA badge ready to save as `<voice>.png`.
    pub badge: RgbaImage,
    pub timings: ChibiTimings,
}

/// Center-crops any portrait image to a crisp `512x512` RGB square.
pub fn preprocess_portrait(img: &image::DynamicImage) -> RgbImage {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let side = w.min(h);
    let sx = (w - side) / 2;
    let sy = (h - side) / 2;
    let cropped = image::imageops::crop_imm(&rgb, sx, sy, side, side).to_image();
    image::imageops::resize(&cropped, WORKING_PX, WORKING_PX, FilterType::Lanczos3)
}

/// Applies a smooth pre-VAE chibi silhouette warp (slightly larger head + narrower shoulders)
/// so the img2img latent starts with chibi proportions while preserving glasses, beard, and hair.
pub fn chibi_proportion_warp(src: &RgbImage) -> RgbImage {
    let (w, h) = src.dimensions();
    let wf = w as f32;
    let hf = h as f32;
    let mut out = RgbImage::new(w, h);
    let head_cx = 0.50f32;
    let head_cy = 0.43f32;
    let head_r = 0.38f32;

    for y in 0..h {
        let ny = (y as f32 + 0.5) / hf;
        for x in 0..w {
            let nx = (x as f32 + 0.5) / wf;
            let mut sx = nx;
            let mut sy = ny;

            // 1. Gentle head bulge (inverse mapping pulls samples inward -> enlarges head)
            let dx = nx - head_cx;
            let dy = ny - head_cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < head_r && dist > 1e-5 {
                let u = dist / head_r;
                let smooth = (1.0 - u * u).powi(2);
                let scale = 1.0 - 0.18 * smooth;
                sx = head_cx + dx * scale;
                sy = head_cy + dy * scale;
            }

            // 2. Gentle shoulder taper below chin (ny > 0.66)
            if ny > 0.66 {
                let t = ((ny - 0.66) / 0.34).clamp(0.0, 1.0);
                let pinch = 1.0 + 0.24 * t * t;
                sx = 0.5 + (sx - 0.5) * pinch;
            }

            let px = (sx * wf).clamp(0.0, wf - 1.001);
            let py = (sy * hf).clamp(0.0, hf - 1.001);
            let x0 = px.floor() as u32;
            let y0 = py.floor() as u32;
            let x1 = (x0 + 1).min(w - 1);
            let y1 = (y0 + 1).min(h - 1);
            let fx = px - x0 as f32;
            let fy = py - y0 as f32;

            let p00 = src.get_pixel(x0, y0).0;
            let p10 = src.get_pixel(x1, y0).0;
            let p01 = src.get_pixel(x0, y1).0;
            let p11 = src.get_pixel(x1, y1).0;

            let mut rgb = [0u8; 3];
            for c in 0..3 {
                let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
                let bot = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
                rgb[c] = (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
            out.put_pixel(x, y, Rgb(rgb));
        }
    }
    out
}

/// Computes the starting step index for img2img given total `steps` and `strength` (`0.25..=0.95`).
pub fn img2img_start_step(steps: usize, strength: f32) -> usize {
    let steps = steps.max(1);
    let clamped = strength.clamp(0.25, 0.95);
    let active = ((steps as f32) * clamped).floor() as usize;
    let active = active.clamp(1, steps.saturating_sub(1).max(1));
    steps - active
}

/// Composites a square RGB illustration into Metanoia's uniform `badge_px x badge_px` circular
/// gold-rimmed RGBA badge (`#181A24` ink background + `#D4AF37` gold circular border).
pub fn frame_gold_badge(raw: &RgbImage, badge_px: u32) -> RgbaImage {
    let resized = if raw.width() == badge_px && raw.height() == badge_px {
        raw.clone()
    } else {
        image::imageops::resize(raw, badge_px, badge_px, FilterType::Lanczos3)
    };
    let mut out: RgbaImage = ImageBuffer::from_pixel(badge_px, badge_px, Rgba(INK_BG));
    let cx = (badge_px as f32) * 0.5;
    let cy = (badge_px as f32) * 0.5;
    let outer_r = (badge_px as f32) * 0.46;
    let inner_r = (badge_px as f32) * 0.43;
    let rim_mid = (outer_r + inner_r) * 0.5;

    for y in 0..badge_px {
        for x in 0..badge_px {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= inner_r {
                let p = resized.get_pixel(x, y);
                out.put_pixel(x, y, Rgba([p[0], p[1], p[2], 255]));
            } else if dist <= outer_r {
                // Smooth 2-tone metallic gold rim
                let t = ((dist - inner_r) / (outer_r - inner_r)).clamp(0.0, 1.0);
                let rim = if (dist - rim_mid).abs() < 1.1 {
                    GOLD_INNER
                } else {
                    [
                        ((GOLD_RIM[0] as f32) * (1.0 - 0.12 * t)) as u8,
                        ((GOLD_RIM[1] as f32) * (1.0 - 0.12 * t)) as u8,
                        ((GOLD_RIM[2] as f32) * (1.0 - 0.12 * t)) as u8,
                        255,
                    ]
                };
                out.put_pixel(x, y, Rgba(rim));
            }
        }
    }
    out
}

/// Checks whether all required SD-Turbo files exist in `model_dir`.
pub fn models_present(model_dir: &Path) -> bool {
    [
        "text_encoder.fp16.safetensors",
        "unet.fp16.safetensors",
        "vae.fp16.safetensors",
        "vocab.json",
        "merges.txt",
    ]
    .iter()
    .all(|f| model_dir.join(f).is_file())
}

/// Pure-Rust SD-Turbo img2img engine (Metal on macOS when compiled with `metal` feature, else CPU).
#[derive(Debug)]
pub struct SdTurboChibiEngine {
    model_dir: PathBuf,
    device: Device,
    dtype: DType,
}

impl SdTurboChibiEngine {
    /// Creates an engine handle pointing at `model_dir` containing the SD-Turbo safetensors + tokenizer.
    pub fn new(model_dir: impl Into<PathBuf>, prefer_metal: bool) -> Result<Self> {
        let model_dir = model_dir.into();
        for f in [
            "text_encoder.fp16.safetensors",
            "unet.fp16.safetensors",
            "vae.fp16.safetensors",
            "vocab.json",
            "merges.txt",
        ] {
            let p = model_dir.join(f);
            if !p.is_file() {
                return Err(ChibiError::MissingModel(p));
            }
        }
        #[cfg(feature = "metal")]
        let (device, dtype) = if prefer_metal {
            match Device::new_metal(0) {
                Ok(dev) => (dev, DType::F16),
                Err(_) => (Device::Cpu, DType::F32),
            }
        } else {
            (Device::Cpu, DType::F32)
        };
        #[cfg(not(feature = "metal"))]
        let (device, dtype) = {
            let _ = prefer_metal;
            (Device::Cpu, DType::F32)
        };

        Ok(Self {
            model_dir,
            device,
            dtype,
        })
    }

    /// Generates a stylized chibi avatar and `256x256` gold-rimmed badge from `portrait_path`.
    pub fn generate_badge(
        &self,
        portrait_path: &Path,
        cfg: &ChibiConfig,
        mut on_progress: impl FnMut(ChibiProgress),
    ) -> Result<ChibiOutput> {
        let total_t0 = Instant::now();
        let mut timings = ChibiTimings::default();

        on_progress(ChibiProgress {
            fraction: 0.05,
            stage: "Preparing portrait",
            detail: "Center-cropping portrait to 512x512".into(),
        });
        let img = image::open(portrait_path)?;
        let mut rgb_512 = preprocess_portrait(&img);
        if cfg.proportion_warp {
            rgb_512 = chibi_proportion_warp(&rgb_512);
        }

        let sd_config =
            StableDiffusionConfig::v2_1(None, Some(WORKING_PX as usize), Some(WORKING_PX as usize));

        // 1. CLIP text conditioning (batched [uncond, cond] when guidance_scale > 1.0)
        let t0 = Instant::now();
        on_progress(ChibiProgress {
            fraction: 0.12,
            stage: "Encoding chibi style",
            detail: "Running OpenCLIP text encoder".into(),
        });
        let use_cfg = cfg.guidance_scale > 1.05;
        let text_embeddings = if use_cfg {
            self.encode_prompts(&sd_config, &[&cfg.negative_prompt, &cfg.prompt])?
        } else {
            self.encode_prompts(&sd_config, &[&cfg.prompt])?
        };
        timings.clip_ms = t0.elapsed().as_millis() as u64;

        // 2. VAE encode source portrait -> latents
        let t0 = Instant::now();
        on_progress(ChibiProgress {
            fraction: 0.25,
            stage: "Encoding portrait",
            detail: "Projecting portrait into latent space".into(),
        });
        let vae_bytes = std::fs::read(self.model_dir.join("vae.fp16.safetensors"))?;
        let vb_vae = VarBuilder::from_buffered_safetensors(vae_bytes, self.dtype, &self.device)?;
        let vae = sd_config.build_vae_from_vb(vb_vae)?;
        let init_img = rgb_to_tensor(&rgb_512, &self.device, self.dtype)?;
        let init_dist = vae.encode(&init_img)?;
        let init_latents = (init_dist.sample()? * 0.18215)?;
        timings.vae_encode_ms = t0.elapsed().as_millis() as u64;

        // 3. SD-Turbo Euler-Ancestral img2img denoising (CFG = 1.0, no unconditional doubling)
        let t0 = Instant::now();
        on_progress(ChibiProgress {
            fraction: 0.35,
            stage: "Loading UNet",
            detail: "Loading SD-Turbo diffusion weights".into(),
        });
        let unet_bytes = std::fs::read(self.model_dir.join("unet.fp16.safetensors"))?;
        let vb_unet = VarBuilder::from_buffered_safetensors(unet_bytes, self.dtype, &self.device)?;
        let unet = sd_config.build_unet_from_vb(vb_unet, 4, false)?;

        let sched_cfg = EulerAncestralDiscreteSchedulerConfig {
            prediction_type: PredictionType::Epsilon,
            timestep_spacing: TimestepSpacing::Trailing,
            steps_offset: 0,
            ..Default::default()
        };
        let mut scheduler = EulerAncestralDiscreteScheduler::new(cfg.steps.max(1), sched_cfg)?;
        let timesteps = scheduler.timesteps().to_vec();
        let start_step = img2img_start_step(timesteps.len(), cfg.strength);
        let active_timesteps = &timesteps[start_step..];

        let _ = self.device.set_seed(cfg.seed);
        let noise =
            Tensor::randn(0f32, 1f32, init_latents.shape(), &self.device)?.to_dtype(self.dtype)?;
        let mut latents = scheduler.add_noise(&init_latents, noise, active_timesteps[0])?;

        for (i, &t) in active_timesteps.iter().enumerate() {
            let frac = 0.40 + 0.45 * ((i + 1) as f32 / active_timesteps.len().max(1) as f32);
            on_progress(ChibiProgress {
                fraction: frac,
                stage: "Generating chibi",
                detail: format!("Diffusion step {} of {}", i + 1, active_timesteps.len()),
            });
            let latent_input = if use_cfg {
                Tensor::cat(&[&latents, &latents], 0)?
            } else {
                latents.clone()
            };
            let scaled = scheduler.scale_model_input(latent_input, t)?;
            let raw_pred = unet.forward(&scaled, t as f64, &text_embeddings)?;
            let noise_pred = if use_cfg {
                let chunks = raw_pred.chunk(2, 0)?;
                let (uncond, cond) = (&chunks[0], &chunks[1]);
                (uncond + ((cond - uncond)? * cfg.guidance_scale)?)?
            } else {
                raw_pred
            };
            latents = scheduler.step(&noise_pred, t, &latents)?;
        }
        drop(unet);
        timings.unet_ms = t0.elapsed().as_millis() as u64;

        // 4. VAE decode -> 512x512 RGB
        let t0 = Instant::now();
        on_progress(ChibiProgress {
            fraction: 0.90,
            stage: "Decoding illustration",
            detail: "Decoding chibi pixels from latents".into(),
        });
        let decoded = vae.decode(&(latents / 0.18215)?)?;
        let raw_512 = tensor_to_rgb(&decoded)?;
        drop(vae);
        timings.vae_decode_ms = t0.elapsed().as_millis() as u64;

        // 5. Frame 256x256 circular gold-rimmed badge
        let t0 = Instant::now();
        on_progress(ChibiProgress {
            fraction: 0.96,
            stage: "Framing badge",
            detail: format!(
                "Compositing {}x{} gold-rimmed badge",
                cfg.badge_px, cfg.badge_px
            ),
        });
        let badge = frame_gold_badge(&raw_512, cfg.badge_px);
        timings.frame_ms = t0.elapsed().as_millis() as u64;
        timings.total_ms = total_t0.elapsed().as_millis() as u64;

        on_progress(ChibiProgress {
            fraction: 1.0,
            stage: "Done",
            detail: format!(
                "Generated chibi badge in {:.1}s",
                timings.total_ms as f32 / 1000.0
            ),
        });

        Ok(ChibiOutput {
            raw_512,
            badge,
            timings,
        })
    }

    fn encode_prompts(
        &self,
        sd_config: &StableDiffusionConfig,
        prompts: &[&str],
    ) -> Result<Tensor> {
        let vocab = self.model_dir.join("vocab.json");
        let merges = self.model_dir.join("merges.txt");
        let bpe = BPE::from_file(
            vocab.to_string_lossy().as_ref(),
            merges.to_string_lossy().as_ref(),
        )
        .end_of_word_suffix("</w>".to_owned())
        .build()
        .map_err(|e| ChibiError::Tokenizer(e.to_string()))?;
        let tokenizer = Tokenizer::new(bpe);
        let max_len = sd_config.clip.max_position_embeddings;
        let pad_id: u32 = match &sd_config.clip.pad_with {
            Some(pad) => tokenizer.token_to_id(pad).unwrap_or(0),
            None => 49407,
        };
        let bos_id = tokenizer.token_to_id("<|startoftext|>").unwrap_or(49406);
        let eos_id = tokenizer.token_to_id("<|endoftext|>").unwrap_or(49407);

        let mut rows = Vec::with_capacity(prompts.len());
        for prompt in prompts {
            let enc = tokenizer
                .encode(prompt.to_lowercase(), false)
                .map_err(|e| ChibiError::Tokenizer(e.to_string()))?;
            let mut tokens = Vec::with_capacity(max_len);
            tokens.push(bos_id);
            for &id in enc.get_ids().iter().take(max_len.saturating_sub(2)) {
                tokens.push(id);
            }
            tokens.push(eos_id);
            while tokens.len() < max_len {
                tokens.push(pad_id);
            }
            rows.push(Tensor::new(tokens.as_slice(), &self.device)?.unsqueeze(0)?);
        }

        let clip_bytes = std::fs::read(self.model_dir.join("text_encoder.fp16.safetensors"))?;
        let vb_clip = VarBuilder::from_buffered_safetensors(clip_bytes, self.dtype, &self.device)?;
        let clip = ClipTextTransformer::new(vb_clip, &sd_config.clip)?;
        let mut embs = Vec::with_capacity(rows.len());
        for row in &rows {
            embs.push(clip.forward(row)?);
        }
        Ok(Tensor::cat(&embs, 0)?)
    }
}

fn rgb_to_tensor(img: &RgbImage, device: &Device, dtype: DType) -> Result<Tensor> {
    let (w, h) = img.dimensions();
    let raw = img.as_raw();
    let t = Tensor::from_vec(raw.clone(), (h as usize, w as usize, 3), device)?
        .permute((2, 0, 1))?
        .unsqueeze(0)?
        .to_dtype(DType::F32)?;
    let norm = ((t / 127.5)? - 1.0)?.to_dtype(dtype)?;
    Ok(norm)
}

fn tensor_to_rgb(t: &Tensor) -> Result<RgbImage> {
    let img = ((t.to_dtype(DType::F32)? / 2.0)? + 0.5)?
        .clamp(0.0, 1.0)?
        .i(0)?;
    let (c, h, w) = img.dims3()?;
    if c != 3 {
        return Err(ChibiError::Candle(candle_core::Error::Msg(format!(
            "expected 3 channels from VAE decode, got {c}"
        ))));
    }
    let hw3 = (img.permute((1, 2, 0))? * 255.0)?
        .to_dtype(DType::U8)?
        .flatten_all()?
        .to_vec1::<u8>()?;
    ImageBuffer::<Rgb<u8>, Vec<u8>>::from_raw(w as u32, h as u32, hw3).ok_or_else(|| {
        ChibiError::Candle(candle_core::Error::Msg(
            "failed to build RgbImage from decoded VAE tensor".into(),
        ))
    })
}

/// Extension trait for building SD components directly from a safe in-memory `VarBuilder`.
trait SdConfigExt {
    fn build_vae_from_vb(
        &self,
        vb: VarBuilder,
    ) -> candle_core::Result<stable_diffusion::vae::AutoEncoderKL>;
    fn build_unet_from_vb(
        &self,
        vb: VarBuilder,
        in_channels: usize,
        use_flash_attn: bool,
    ) -> candle_core::Result<stable_diffusion::unet_2d::UNet2DConditionModel>;
}

impl SdConfigExt for StableDiffusionConfig {
    fn build_vae_from_vb(
        &self,
        vb: VarBuilder,
    ) -> candle_core::Result<stable_diffusion::vae::AutoEncoderKL> {
        let cfg = stable_diffusion::vae::AutoEncoderKLConfig {
            block_out_channels: vec![128, 256, 512, 512],
            layers_per_block: 2,
            latent_channels: 4,
            norm_num_groups: 32,
            use_quant_conv: true,
            use_post_quant_conv: true,
        };
        stable_diffusion::vae::AutoEncoderKL::new(vb, 3, 3, cfg)
    }

    fn build_unet_from_vb(
        &self,
        vb: VarBuilder,
        in_channels: usize,
        use_flash_attn: bool,
    ) -> candle_core::Result<stable_diffusion::unet_2d::UNet2DConditionModel> {
        let cfg = stable_diffusion::unet_2d::UNet2DConditionModelConfig {
            blocks: vec![
                stable_diffusion::unet_2d::BlockConfig {
                    out_channels: 320,
                    use_cross_attn: Some(1),
                    attention_head_dim: 5,
                },
                stable_diffusion::unet_2d::BlockConfig {
                    out_channels: 640,
                    use_cross_attn: Some(1),
                    attention_head_dim: 10,
                },
                stable_diffusion::unet_2d::BlockConfig {
                    out_channels: 1280,
                    use_cross_attn: Some(1),
                    attention_head_dim: 20,
                },
                stable_diffusion::unet_2d::BlockConfig {
                    out_channels: 1280,
                    use_cross_attn: None,
                    attention_head_dim: 20,
                },
            ],
            center_input_sample: false,
            cross_attention_dim: 1024,
            downsample_padding: 1,
            flip_sin_to_cos: true,
            freq_shift: 0.,
            layers_per_block: 2,
            mid_block_scale_factor: 1.,
            norm_eps: 1e-5,
            norm_num_groups: 32,
            sliced_attention_size: None,
            use_linear_projection: true,
        };
        stable_diffusion::unet_2d::UNet2DConditionModel::new(
            vb,
            in_channels,
            4,
            use_flash_attn,
            cfg,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preprocess_portrait_center_crops_rectangular_image_to_512() {
        let rect =
            image::DynamicImage::ImageRgb8(RgbImage::from_pixel(800, 400, Rgb([20, 40, 60])));
        let out = preprocess_portrait(&rect);
        assert_eq!(out.dimensions(), (WORKING_PX, WORKING_PX));
    }

    #[test]
    fn frame_gold_badge_produces_256x256_ink_bg_and_gold_rim() {
        let raw = RgbImage::from_pixel(512, 512, Rgb([100, 150, 200]));
        let badge = frame_gold_badge(&raw, BADGE_PX);
        assert_eq!(badge.dimensions(), (BADGE_PX, BADGE_PX));
        // Corner must be dark ink background
        assert_eq!(*badge.get_pixel(2, 2), Rgba(INK_BG));
        // Center must be the portrait pixel
        assert_eq!(*badge.get_pixel(128, 128), Rgba([100, 150, 200, 255]));
        // Rim at radius ~0.445 * 256 = 114 px from center (128 + 114 = 242, 128) must be gold
        let rim = badge.get_pixel(242, 128);
        assert!(
            rim[0] > 180 && rim[1] > 140 && rim[2] < 120,
            "expected gold rim, got {rim:?}"
        );
    }

    #[test]
    fn strength_schedule_bounds_steps_cleanly() {
        assert_eq!(img2img_start_step(4, 0.75), 1);
        assert_eq!(img2img_start_step(4, 0.50), 2);
        assert_eq!(img2img_start_step(6, 0.80), 2);
        assert_eq!(img2img_start_step(6, 0.85), 1);
        assert_eq!(img2img_start_step(4, 0.25), 3);
    }

    #[test]
    #[ignore = "requires local SD-Turbo weights in ~/Library/Application Support/Metanoia/models/sd-turbo"]
    fn e2e_scholar_portrait_to_chibi_badge() {
        let home = std::env::var("HOME").unwrap_or_default();
        let model_dir =
            PathBuf::from(&home).join("Library/Application Support/Metanoia/models/sd-turbo");
        assert!(
            models_present(&model_dir),
            "SD-Turbo weights missing in {}",
            model_dir.display()
        );

        let portrait = std::env::var("CHIBI_TEST_PORTRAIT").unwrap_or_else(|_| {
            "/Users/fource/.gemini/antigravity-cli/brain/e2edbeac-fb08-454f-99ea-9623e066dd29/scholar_headshot_1796861930775.jpg".into()
        });
        let out_dir = PathBuf::from(
            "/Users/fource/.gemini/antigravity-cli/brain/e2edbeac-fb08-454f-99ea-9623e066dd29/scratch",
        );
        let _ = std::fs::create_dir_all(&out_dir);

        let engine = SdTurboChibiEngine::new(&model_dir, true).expect("init engine");
        let cfg = ChibiConfig {
            strength: std::env::var("CHIBI_STRENGTH")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.85),
            steps: 6,
            seed: 42,
            ..ChibiConfig::default()
        };
        let mut stages = Vec::new();
        let res = engine
            .generate_badge(Path::new(&portrait), &cfg, |p| {
                eprintln!("[{:3.0}%] {}: {}", p.fraction * 100.0, p.stage, p.detail);
                stages.push(p.stage);
            })
            .expect("generate chibi");

        assert!(stages.contains(&"Generating chibi"));
        assert_eq!(res.badge.dimensions(), (BADGE_PX, BADGE_PX));

        let raw_path = out_dir.join("scholar_chibi_512_raw.png");
        let badge_path = out_dir.join("scholar_chibi_256_badge.png");
        res.raw_512.save(&raw_path).expect("save raw");
        res.badge.save(&badge_path).expect("save badge");
        eprintln!(
            "Saved {} & {} | timings={:?}",
            raw_path.display(),
            badge_path.display(),
            res.timings
        );
    }
}
