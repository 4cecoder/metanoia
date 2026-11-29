//! A deterministic silence engine for desktop previews and tests.

use crate::chunk::{split_units, DEFAULT_MAX_CHARS};
use crate::engine::{AudioChunk, Engine, SynthRequest, SynthStats};
use crate::wav::OUTPUT_SAMPLE_RATE;
use crate::Result;

/// Samples of silence per character of input text: 20 ms at 24 kHz.
pub const SAMPLES_PER_CHAR: usize = (OUTPUT_SAMPLE_RATE as usize) / 50;

/// Emits silence whose length depends only on the input text, one chunk per
/// synthesis unit.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullEngine;

impl Engine for NullEngine {
    fn synthesize(
        &mut self,
        req: &SynthRequest,
        sink: &mut dyn FnMut(AudioChunk) -> bool,
    ) -> Result<SynthStats> {
        let mut stats = SynthStats::default();
        for unit in split_units(&req.text, DEFAULT_MAX_CHARS) {
            let len = unit.chars().count() * SAMPLES_PER_CHAR;
            let chunk = AudioChunk {
                samples: vec![0.0; len],
                sample_rate: OUTPUT_SAMPLE_RATE,
            };
            if !sink(chunk) {
                stats.cancelled = true;
                break;
            }
            stats.chunks += 1;
            stats.samples += len;
        }
        Ok(stats)
    }
}
