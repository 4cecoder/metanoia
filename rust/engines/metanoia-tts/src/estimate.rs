//! Speed estimation engine for narration: learns how fast *this* device synthesizes and plans
//! playback so it never stalls.
//!
//! Two quantities are learned online (exponentially weighted, so they track a device that
//! warms up, throttles or changes voice):
//! - **RTF** (real-time factor): compute seconds per second of audio. < 1 is faster than real
//!   time.
//! - **Speech rate**: audio seconds per character of text, to predict a verse's length before
//!   it exists.
//!
//! The planner answers: given upcoming verses, how long must playback wait so that verse `k` is
//! always synthesized before the listener reaches it? With sequential synthesis, verse `k` is
//! ready at `R_k = Σ_{i≤k} s_i` (s = render time) and, starting playback at `D`, is reached at
//! `D + Σ_{i<k} a_i` (a = audio length). No stall iff `D ≥ max_k (R_k − Σ_{i<k} a_i)`.
//! Pure and deterministic; the desktop and Android shells feed it timings and read the plan.

use serde::{Deserialize, Serialize};

/// Prior real-time factor before any measurement (a modest CPU, measured 2026-11).
pub const PRIOR_RTF: f64 = 1.5;
/// Prior speech rate: ~15 characters per second of narration.
pub const PRIOR_SECS_PER_CHAR: f64 = 0.066;
/// Weight of each new observation (higher reacts faster).
const ALPHA: f64 = 0.3;

/// Learned synthesis speed for one device (persist it between sessions).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedEstimator {
    rtf: f64,
    secs_per_char: f64,
    /// Observations folded in so far (0 = still on priors).
    observations: u32,
}

impl Default for SpeedEstimator {
    fn default() -> Self {
        Self {
            rtf: PRIOR_RTF,
            secs_per_char: PRIOR_SECS_PER_CHAR,
            observations: 0,
        }
    }
}

impl SpeedEstimator {
    /// Folds in one finished synthesis: `chars` of text gave `audio_secs` of audio in
    /// `compute_secs`. Degenerate inputs (empty, non-finite) are ignored.
    pub fn observe(&mut self, chars: usize, audio_secs: f64, compute_secs: f64) {
        let usable_audio = audio_secs.is_finite() && audio_secs > 0.05;
        if chars == 0 || !usable_audio || !compute_secs.is_finite() || compute_secs <= 0.0 {
            return;
        }
        let rtf = compute_secs / audio_secs;
        let spc = audio_secs / chars as f64;
        if self.observations == 0 {
            // The first real measurement replaces the prior outright.
            self.rtf = rtf;
            self.secs_per_char = spc;
        } else {
            self.rtf += ALPHA * (rtf - self.rtf);
            self.secs_per_char += ALPHA * (spc - self.secs_per_char);
        }
        self.observations = self.observations.saturating_add(1);
    }

    pub fn rtf(&self) -> f64 {
        self.rtf
    }

    pub fn observations(&self) -> u32 {
        self.observations
    }

    /// Predicted audio length of `text`.
    pub fn audio_secs(&self, text: &str) -> f64 {
        text.chars().count() as f64 * self.secs_per_char
    }

    /// Predicted render time of `text`.
    pub fn render_secs(&self, text: &str) -> f64 {
        self.audio_secs(text) * self.rtf
    }

    /// Plan for reading `texts` in order with sequential synthesis.
    pub fn plan<S: AsRef<str>>(&self, texts: &[S]) -> Plan {
        let mut ready = 0.0; // R_k
        let mut heard_before = 0.0; // Σ_{i<k} a_i
        let mut start_delay: f64 = 0.0;
        let mut total_audio = 0.0;
        for t in texts {
            let a = self.audio_secs(t.as_ref());
            ready += a * self.rtf;
            start_delay = start_delay.max(ready - heard_before);
            heard_before += a;
            total_audio += a;
        }
        Plan {
            start_delay_secs: start_delay,
            total_audio_secs: total_audio,
            faster_than_real_time: self.rtf < 1.0,
        }
    }

    /// Whether playback may start now: `buffered_secs` of audio are queued, `elapsed_secs` have
    /// passed since synthesis began, and `remaining` texts are still to synthesize. Starts once
    /// the queue covers the predicted shortfall for the rest of the window (plus a cushion), so
    /// the listener never catches up with synthesis.
    pub fn ready_to_play<S: AsRef<str>>(&self, buffered_secs: f64, remaining: &[S]) -> bool {
        const CUSHION_SECS: f64 = 0.3;
        if buffered_secs <= 0.0 {
            return false;
        }
        // For the remaining verses: playback (starting now, with `buffered` queued) reaches the
        // start of verse k at buffered + Σ_{i<k} a_i; it is ready at Σ_{i≤k} s_i from now.
        let mut ready = 0.0;
        let mut heard = buffered_secs;
        for t in remaining {
            let a = self.audio_secs(t.as_ref());
            ready += a * self.rtf;
            if ready + CUSHION_SECS > heard {
                return false;
            }
            heard += a;
        }
        true
    }
}

/// What the listener should expect for a reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Wait before playback so nothing in the reading stalls.
    pub start_delay_secs: f64,
    /// Predicted total listening time.
    pub total_audio_secs: f64,
    pub faster_than_real_time: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn est(rtf: f64, spc: f64) -> SpeedEstimator {
        SpeedEstimator {
            rtf,
            secs_per_char: spc,
            observations: 5,
        }
    }

    #[test]
    fn first_observation_replaces_priors_then_smooths() {
        let mut e = SpeedEstimator::default();
        e.observe(100, 5.0, 10.0); // rtf 2.0, 0.05 s/char
        assert!((e.rtf() - 2.0).abs() < 1e-9);
        e.observe(100, 5.0, 2.5); // rtf 0.5
        assert!((e.rtf() - (2.0 + 0.3 * (0.5 - 2.0))).abs() < 1e-9);
        assert_eq!(e.observations(), 2);
    }

    #[test]
    fn degenerate_observations_are_ignored() {
        let mut e = SpeedEstimator::default();
        e.observe(0, 5.0, 1.0);
        e.observe(10, 0.0, 1.0);
        e.observe(10, 1.0, f64::NAN);
        assert_eq!(e, SpeedEstimator::default());
    }

    #[test]
    fn faster_than_real_time_waits_only_for_the_first_verse() {
        let e = est(0.5, 0.1); // 10 chars = 1 s audio, 0.5 s render
        let verses = ["aaaaaaaaaa", "bbbbbbbbbb", "cccccccccc"];
        let p = e.plan(&verses);
        assert!((p.start_delay_secs - 0.5).abs() < 1e-9, "{p:?}");
        assert!((p.total_audio_secs - 3.0).abs() < 1e-9);
        assert!(p.faster_than_real_time);
    }

    #[test]
    fn slower_than_real_time_buffers_enough_that_nothing_stalls() {
        let e = est(2.0, 0.1); // each 1 s verse takes 2 s to render
        let p = e.plan(&["aaaaaaaaaa", "bbbbbbbbbb", "cccccccccc"]);
        // R = 2, 4, 6; heard-before = 0, 1, 2 -> delay = max(2, 3, 4) = 4.
        assert!((p.start_delay_secs - 4.0).abs() < 1e-9, "{p:?}");
        assert!(!p.faster_than_real_time);
    }

    #[test]
    fn ready_to_play_once_the_queue_covers_the_rest() {
        let fast = est(0.5, 0.1);
        assert!(fast.ready_to_play(1.0, &["bbbbbbbbbb", "cccccccccc"]));
        assert!(!fast.ready_to_play(0.0, &["bbbbbbbbbb"]));
        let slow = est(2.0, 0.1);
        // Next verse needs 2 s to render; only 1 s queued -> would stall.
        assert!(!slow.ready_to_play(1.0, &["bbbbbbbbbb"]));
        assert!(slow.ready_to_play(2.5, &["bbbbbbbbbb"]));
        // Nothing left to render: play whatever is queued.
        assert!(slow.ready_to_play(1.0, &[] as &[&str]));
    }
}
