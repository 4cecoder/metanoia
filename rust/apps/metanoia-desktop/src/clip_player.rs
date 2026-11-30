//! Previews a trimmed selection through the default output device (the wizard's
//! "Play selection"). Independent of the narration sink so it never disturbs TTS playback.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use metanoia_media::{resample_mono, TARGET_SAMPLE_RATE};

/// Seconds played so far given `frames` consumed at `rate` Hz.
pub fn played_secs(frames: usize, rate: u32) -> f32 {
    if rate == 0 {
        return 0.0;
    }
    frames as f32 / rate as f32
}

/// A running preview. Dropping it stops playback.
pub struct ClipPlayer {
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicUsize>,
    total_frames: usize,
    rate: u32,
    handle: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ClipPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipPlayer")
            .field("rate", &self.rate)
            .field("total_frames", &self.total_frames)
            .finish_non_exhaustive()
    }
}

impl ClipPlayer {
    /// Starts playing `samples_24k` (mono). Fails cleanly when there is no output device.
    pub fn start(samples_24k: Vec<f32>) -> Result<Self, String> {
        if samples_24k.is_empty() {
            return Err("Nothing selected to play.".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicUsize::new(0));
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(u32, usize), String>>(1);
        let (stop_bg, frames_bg) = (stop.clone(), frames.clone());
        let handle = thread::Builder::new()
            .name("metanoia-clip-preview".into())
            .spawn(move || run(samples_24k, stop_bg, frames_bg, init_tx))
            .map_err(|e| format!("Could not start playback: {e}"))?;
        match init_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok((rate, total_frames))) => Ok(Self {
                stop,
                frames,
                total_frames,
                rate,
                handle: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err("Timed out opening the audio output.".into())
            }
        }
    }

    /// Seconds into the selection that have been played.
    pub fn position_secs(&self) -> f32 {
        played_secs(self.frames.load(Ordering::Relaxed), self.rate)
    }

    pub fn is_finished(&self) -> bool {
        self.frames.load(Ordering::Relaxed) >= self.total_frames
    }
}

impl Drop for ClipPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(
    samples_24k: Vec<f32>,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicUsize>,
    init_tx: mpsc::SyncSender<Result<(u32, usize), String>>,
) {
    let Some(device) = cpal::default_host().default_output_device() else {
        let _ = init_tx.send(Err("No audio output device.".into()));
        return;
    };
    let config = match device.default_output_config() {
        Ok(c) => c,
        Err(e) => {
            let _ = init_tx.send(Err(format!("Audio output unavailable: {e}")));
            return;
        }
    };
    let rate = config.sample_rate().0;
    let channels = usize::from(config.channels()).max(1);
    let format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();
    let data: Arc<Vec<f32>> = Arc::new(resample_mono(&samples_24k, TARGET_SAMPLE_RATE, rate));
    let total = data.len();

    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, &stream_config, channels, &data, &frames),
        cpal::SampleFormat::I16 => build::<i16>(&device, &stream_config, channels, &data, &frames),
        cpal::SampleFormat::U16 => build::<u16>(&device, &stream_config, channels, &data, &frames),
        other => {
            let _ = init_tx.send(Err(format!("Unsupported audio format: {other:?}")));
            return;
        }
    };
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            let _ = init_tx.send(Err(format!("Could not open audio output: {e}")));
            return;
        }
    };
    if let Err(e) = stream.play() {
        let _ = init_tx.send(Err(format!("Could not start audio output: {e}")));
        return;
    }
    let _ = init_tx.send(Ok((rate, total)));
    while !stop.load(Ordering::Relaxed) && frames.load(Ordering::Relaxed) < total {
        thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    data: &Arc<Vec<f32>>,
    frames: &Arc<AtomicUsize>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let (data, frames) = (data.clone(), frames.clone());
    device.build_output_stream(
        config,
        move |out: &mut [T], _| {
            let mut pos = frames.load(Ordering::Relaxed);
            for frame in out.chunks_mut(channels) {
                let s = data.get(pos).copied().unwrap_or(0.0);
                if pos < data.len() {
                    pos += 1;
                }
                for slot in frame {
                    *slot = T::from_sample(s);
                }
            }
            frames.store(pos, Ordering::Relaxed);
        },
        |_| {},
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn played_secs_scales_by_rate() {
        assert_eq!(played_secs(48_000, 48_000), 1.0);
        assert_eq!(played_secs(24_000, 48_000), 0.5);
        assert_eq!(played_secs(10, 0), 0.0);
    }

    #[test]
    fn empty_selection_is_a_clean_error() {
        assert!(ClipPlayer::start(Vec::new()).is_err());
    }
}
