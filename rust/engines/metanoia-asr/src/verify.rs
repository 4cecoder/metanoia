//! Reference-clip transcript verifier: compares a stored transcript with what Whisper hears.
//!
//! Voice clones (Qwen3-TTS in-context learning) stammer when the reference transcript does not
//! match the reference audio. This module is pure: it takes the transcript text and the ASR word
//! timeline and returns a [`Verification`] (WER, per-word diffs, a [`Verdict`] and specific
//! [`Hint`]s such as "the clip keeps talking after your transcript ends").

use serde::{Deserialize, Serialize};

use crate::dtw::WordTimestamp;

/// Outcome of a verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    /// Transcript matches the audio (WER within [`VerifyConfig::match_wer`]).
    Match,
    /// Small differences (WER within [`VerifyConfig::close_wer`]); safe to save.
    Close,
    /// Audio and transcript disagree; cloning from this clip will likely garble.
    Mismatch,
}

/// Kind of a mismatched span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    /// Both sides have a (different) word here.
    Substitute,
    /// The transcript has words the audio does not.
    ExtraInTranscript,
    /// The audio has words the transcript lacks.
    MissingFromTranscript,
}

/// A contiguous mismatched span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffSpan {
    pub kind: DiffKind,
    /// Transcript words (normalized) in the span; empty for `MissingFromTranscript`.
    pub transcript: String,
    /// What Whisper heard in the span; empty for `ExtraInTranscript`.
    pub heard: String,
    /// Start/end of the heard words in clip time (when any).
    pub heard_start_s: Option<f64>,
    pub heard_end_s: Option<f64>,
}

/// A whitespace-delimited word of the original transcript and whether it differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayWord {
    pub text: String,
    pub differs: bool,
}

/// Specific, actionable findings (the failure modes seen with real clones).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Hint {
    /// The clip keeps talking after the transcript ends. `trim_at_s` is clip-relative.
    AudioContinuesPastTranscript { trim_at_s: f64, extra_text: String },
    /// The clip has speech before the transcript begins. `trim_from_s` is clip-relative.
    AudioStartsBeforeTranscript {
        trim_from_s: f64,
        extra_text: String,
    },
    /// The transcript continues after the audio stops.
    TranscriptContinuesPastAudio { missing_text: String },
    /// The transcript begins with words that are not in the audio.
    TranscriptStartsBeforeAudio { missing_text: String },
    /// Speech is active at the very first samples: the clip likely starts mid-word.
    StartsMidWord,
    /// Speech is active at the very last samples: the clip likely ends mid-word.
    EndsMidWord,
    /// Whisper heard no speech at all.
    NoSpeech,
}

/// Formats seconds as `m:ss.s` (e.g. `1:54.2`).
pub fn fmt_time(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let m = (s / 60.0).floor();
    format!("{}:{:04.1}", m as u64, s - m * 60.0)
}

impl Hint {
    /// Human-readable message. `offset_s` is the selection start in the source (so trim
    /// times can be shown on the source timeline the user sees); pass `0.0` for a bare clip.
    pub fn message(&self, offset_s: f64) -> String {
        match self {
            Self::AudioContinuesPastTranscript {
                trim_at_s,
                extra_text,
            } => format!(
                "The clip keeps talking after your transcript ends - trim it at {} or add: '{}'",
                fmt_time(offset_s + trim_at_s),
                extra_text
            ),
            Self::AudioStartsBeforeTranscript {
                trim_from_s,
                extra_text,
            } => format!(
                "The clip starts with speech your transcript lacks - start it at {} or add: '{}'",
                fmt_time(offset_s + trim_from_s),
                extra_text
            ),
            Self::TranscriptContinuesPastAudio { missing_text } => format!(
                "Your transcript goes on after the audio stops - remove: '{missing_text}' or extend the clip"
            ),
            Self::TranscriptStartsBeforeAudio { missing_text } => format!(
                "Your transcript starts with words the audio does not have - remove: '{missing_text}' or start the clip earlier"
            ),
            Self::StartsMidWord => {
                "The clip starts mid-word - move the start a little earlier, into silence".into()
            }
            Self::EndsMidWord => {
                "The clip ends mid-word - move the end a little later, into silence".into()
            }
            Self::NoSpeech => "No speech was heard in this clip".into(),
        }
    }
}

/// Thresholds and edge information for [`verify`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VerifyConfig {
    /// WER at or below which the verdict is [`Verdict::Match`].
    pub match_wer: f64,
    /// WER at or below which the verdict is [`Verdict::Close`].
    pub close_wer: f64,
    /// Total clip length in seconds (drops hallucinated words at/after the very end).
    pub clip_duration_s: f64,
    /// Speech energy is present in the first ~50 ms of the clip.
    pub start_active: bool,
    /// Speech energy is present in the last ~50 ms of the clip.
    pub end_active: bool,
}

impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            match_wer: 0.10,
            close_wer: 0.25,
            clip_duration_s: f64::INFINITY,
            start_active: false,
            end_active: false,
        }
    }
}

/// Result of [`verify`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    pub verdict: Verdict,
    /// Word error rate of the transcript against what was heard (`edits / transcript words`).
    pub wer: f64,
    /// Mismatched spans in order.
    pub diffs: Vec<DiffSpan>,
    /// Specific hints, most important first.
    pub hints: Vec<Hint>,
    /// The transcript split into display words with a `differs` flag (for highlighting).
    pub transcript_words: Vec<DisplayWord>,
    /// Everything Whisper heard, joined.
    pub heard: String,
}

/// Lowercases, folds smart quotes and strips punctuation; keeps apostrophes inside words.
pub fn normalize_words(text: &str) -> Vec<String> {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' | '\u{02BC}' => '\'',
            c if c.is_alphanumeric() || c == '\'' => c,
            _ => ' ',
        })
        .flat_map(char::to_lowercase)
        .collect();
    cleaned
        .split_whitespace()
        .map(|w| w.trim_matches('\'').to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Match(usize, usize),
    Sub(usize, usize),
    /// Transcript word `i` has no counterpart in the audio.
    Del(usize),
    /// ASR word `j` has no counterpart in the transcript.
    Ins(usize),
}

/// Minimal-edit alignment of `a` (transcript) to `b` (heard), preferring matches.
fn align(a: &[String], b: &[String]) -> Vec<Op> {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    let mut d = vec![0usize; (n + 1) * w];
    for i in 0..=n {
        d[i * w] = i;
    }
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let del = d[(i - 1) * w + j] + 1;
            let ins = d[i * w + j - 1] + 1;
            d[i * w + j] = sub.min(del).min(ins);
        }
    }
    let (mut i, mut j) = (n, m);
    let mut ops = Vec::with_capacity(n + m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 {
            let same = a[i - 1] == b[j - 1];
            if d[i * w + j] == d[(i - 1) * w + j - 1] + usize::from(!same) {
                ops.push(if same {
                    Op::Match(i - 1, j - 1)
                } else {
                    Op::Sub(i - 1, j - 1)
                });
                i -= 1;
                j -= 1;
                continue;
            }
        }
        if i > 0 && d[i * w + j] == d[(i - 1) * w + j] + 1 {
            ops.push(Op::Del(i - 1));
            i -= 1;
        } else {
            ops.push(Op::Ins(j - 1));
            j -= 1;
        }
    }
    ops.reverse();
    ops
}

/// A heard word after normalization (one per normalized token), keeping timing.
#[derive(Debug, Clone)]
struct Heard {
    word: String,
    start_s: f64,
    end_s: f64,
}

fn heard_words(words: &[WordTimestamp], cfg: &VerifyConfig) -> Vec<Heard> {
    // Whisper tends to hallucinate a filler ("Okay?", "Thank you.") in the padding right after
    // the speech ends; such words sit at/after the clip end with ~zero duration.
    let limit = cfg.clip_duration_s - 0.1;
    let mut out = Vec::new();
    for w in words {
        if w.start_s >= limit && w.end_s - w.start_s < 0.05 {
            continue;
        }
        for token in normalize_words(&w.word) {
            out.push(Heard {
                word: token,
                start_s: w.start_s,
                end_s: w.end_s,
            });
        }
    }
    out
}

/// Verifies `transcript` against the ASR word timeline of the same clip.
pub fn verify(transcript: &str, asr_words: &[WordTimestamp], cfg: &VerifyConfig) -> Verification {
    // Display tokens (whitespace split) each map to >= 0 normalized words.
    let display: Vec<&str> = transcript.split_whitespace().collect();
    let mut t_words: Vec<String> = Vec::new();
    let mut t_owner: Vec<usize> = Vec::new();
    for (di, tok) in display.iter().enumerate() {
        for w in normalize_words(tok) {
            t_words.push(w);
            t_owner.push(di);
        }
    }
    let heard = heard_words(asr_words, cfg);
    let h_words: Vec<String> = heard.iter().map(|h| h.word.clone()).collect();
    let heard_text = h_words.join(" ");

    let ops = align(&t_words, &h_words);
    let edits = ops.iter().filter(|o| !matches!(o, Op::Match(..))).count();
    let wer = if t_words.is_empty() {
        if h_words.is_empty() {
            0.0
        } else {
            1.0
        }
    } else {
        edits as f64 / t_words.len() as f64
    };

    // Spans and per-display-word flags.
    let mut differs = vec![false; display.len()];
    let mut diffs: Vec<DiffSpan> = Vec::new();
    let mut run: Vec<Op> = Vec::new();
    let flush = |run: &mut Vec<Op>, diffs: &mut Vec<DiffSpan>| {
        if run.is_empty() {
            return;
        }
        let mut t = Vec::new();
        let mut h = Vec::new();
        for op in run.iter() {
            match *op {
                Op::Sub(i, j) => {
                    t.push(i);
                    h.push(j);
                }
                Op::Del(i) => t.push(i),
                Op::Ins(j) => h.push(j),
                Op::Match(..) => {}
            }
        }
        let kind = match (t.is_empty(), h.is_empty()) {
            (false, false) => DiffKind::Substitute,
            (false, true) => DiffKind::ExtraInTranscript,
            _ => DiffKind::MissingFromTranscript,
        };
        diffs.push(DiffSpan {
            kind,
            transcript: t
                .iter()
                .map(|&i| t_words[i].as_str())
                .collect::<Vec<_>>()
                .join(" "),
            heard: h
                .iter()
                .map(|&j| h_words[j].as_str())
                .collect::<Vec<_>>()
                .join(" "),
            heard_start_s: h.first().map(|&j| heard[j].start_s),
            heard_end_s: h.last().map(|&j| heard[j].end_s),
        });
        run.clear();
    };
    for op in &ops {
        match *op {
            Op::Match(..) => flush(&mut run, &mut diffs),
            Op::Sub(i, _) | Op::Del(i) => {
                differs[t_owner[i]] = true;
                run.push(*op);
            }
            Op::Ins(_) => run.push(*op),
        }
    }
    flush(&mut run, &mut diffs);

    let mut hints = Vec::new();
    let mut force_mismatch = false;

    if h_words.is_empty() {
        hints.push(Hint::NoSpeech);
        force_mismatch = true;
    } else {
        // Trailing / leading unmatched audio.
        let trailing = ops
            .iter()
            .rev()
            .take_while(|o| matches!(o, Op::Ins(_)))
            .count();
        let leading = ops.iter().take_while(|o| matches!(o, Op::Ins(_))).count();
        if trailing > 0 && trailing < h_words.len() {
            let first = h_words.len() - trailing;
            let span = heard[h_words.len() - 1].end_s - heard[first].start_s;
            if trailing >= 2 || span >= 0.8 {
                hints.push(Hint::AudioContinuesPastTranscript {
                    trim_at_s: heard[first - 1].end_s,
                    extra_text: h_words[first..].join(" "),
                });
                force_mismatch |= trailing >= 3 || span >= 1.5;
            }
        }
        if leading > 0 && leading < h_words.len() {
            let span = heard[leading - 1].end_s - heard[0].start_s;
            if leading >= 2 || span >= 0.8 {
                hints.push(Hint::AudioStartsBeforeTranscript {
                    trim_from_s: heard[leading].start_s,
                    extra_text: h_words[..leading].join(" "),
                });
                force_mismatch |= leading >= 3 || span >= 1.5;
            }
        }
        let trailing_del = ops
            .iter()
            .rev()
            .take_while(|o| matches!(o, Op::Del(_)))
            .count();
        if trailing_del >= 2 && trailing_del < t_words.len() {
            let first = t_words.len() - trailing_del;
            hints.push(Hint::TranscriptContinuesPastAudio {
                missing_text: t_words[first..].join(" "),
            });
        }
        let leading_del = ops.iter().take_while(|o| matches!(o, Op::Del(_))).count();
        if leading_del >= 2 && leading_del < t_words.len() {
            hints.push(Hint::TranscriptStartsBeforeAudio {
                missing_text: t_words[..leading_del].join(" "),
            });
        }
    }
    // Speech energy right at a clip edge is normal for a tight trim; it only matters when the
    // word there was not recognised (a cut-off word gets mangled by the recogniser).
    if cfg.start_active && !h_words.is_empty() && !matches!(ops.first(), Some(Op::Match(..))) {
        hints.push(Hint::StartsMidWord);
    }
    if cfg.end_active && !h_words.is_empty() && !matches!(ops.last(), Some(Op::Match(..))) {
        hints.push(Hint::EndsMidWord);
    }

    let verdict = if force_mismatch || wer > cfg.close_wer {
        Verdict::Mismatch
    } else if wer > cfg.match_wer {
        Verdict::Close
    } else {
        Verdict::Match
    };

    Verification {
        verdict,
        wer,
        diffs,
        hints,
        transcript_words: display
            .iter()
            .zip(differs)
            .map(|(t, d)| DisplayWord {
                text: (*t).to_string(),
                differs: d,
            })
            .collect(),
        heard: heard_text,
    }
}

/// RMS energy at or above which a clip edge counts as "speech is active".
pub const EDGE_ACTIVE_RMS: f32 = 0.02;

/// Reports whether speech energy is present in the first/last `ms` of 16 kHz mono `audio`.
pub fn edge_activity(audio: &[f32], sample_rate: u32, ms: u32) -> (bool, bool) {
    let n = (sample_rate as usize * ms as usize / 1000).max(1);
    if audio.len() < n * 2 {
        return (false, false);
    }
    let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
    (
        rms(&audio[..n]) >= EDGE_ACTIVE_RMS,
        rms(&audio[audio.len() - n..]) >= EDGE_ACTIVE_RMS,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    /// Builds an ASR timeline at 0.3 s per word.
    fn heard(text: &str) -> Vec<WordTimestamp> {
        text.split_whitespace()
            .enumerate()
            .map(|(i, w)| WordTimestamp {
                word: w.to_string(),
                start_s: 0.5 + i as f64 * 0.3,
                end_s: 0.5 + i as f64 * 0.3 + 0.28,
                prob: 0.9,
            })
            .collect()
    }

    fn run(transcript: &str, asr: &str) -> Verification {
        let words = heard(asr);
        let dur = words.last().map_or(1.0, |w| w.end_s) + 0.5;
        verify(
            transcript,
            &words,
            &VerifyConfig {
                clip_duration_s: dur,
                ..VerifyConfig::default()
            },
        )
    }

    const JORDAN: &str = "Look around and see what bugs you in your room. Do I like this room? No, it bugs me. Why? It's dusty there and the carpet's dirty and that corner's kind of ugly and the light there isn't very good.";

    #[test]
    fn table_of_transcript_asr_pairs() {
        // (transcript, asr, expected verdict)
        let table = [
            ("Hello world.", "hello world", Verdict::Match),
            ("Hello, World!", "Hello World", Verdict::Match),
            ("It\u{2019}s fine", "it's fine", Verdict::Match),
            // one substitution in 12 words: ~8% -> Match
            (
                "the quick brown fox jumps over the lazy dog and then runs home",
                "the quick brown fox jumps over the lazy dog and then runs hum",
                Verdict::Match,
            ),
            // 2 of 10: 20% -> Close
            (
                "one two three four five six seven eight nine ten",
                "one two three for five six seven eight nine tin",
                Verdict::Close,
            ),
            // "kinda" vs "kind of" is an ordinary word diff
            (
                "that corner's kinda ugly and the light is bad ok",
                "that corner's kind of ugly and the light is bad ok",
                Verdict::Close,
            ),
            // unrelated text
            (
                "hello there friend",
                "goodbye my enemy now",
                Verdict::Mismatch,
            ),
        ];
        for (t, a, want) in table {
            let v = run(t, a);
            assert_eq!(v.verdict, want, "{t:?} vs {a:?} wer={}", v.wer);
        }
    }

    #[test]
    fn identical_text_is_zero_wer_and_no_diffs() {
        let v = run(JORDAN, JORDAN);
        assert_eq!(v.wer, 0.0);
        assert!(v.diffs.is_empty());
        assert!(v.hints.is_empty());
        assert!(v.transcript_words.iter().all(|w| !w.differs));
    }

    #[test]
    fn real_failure_transcript_ends_early_is_flagged() {
        // The stored transcript covered only the first ~10 s; the clip kept talking.
        let asr = format!("{JORDAN} So when you look around you notice what bothers you about it");
        let v = run(JORDAN, &asr);
        assert_eq!(v.verdict, Verdict::Mismatch);
        let hint = v
            .hints
            .iter()
            .find_map(|h| match h {
                Hint::AudioContinuesPastTranscript {
                    trim_at_s,
                    extra_text,
                } => Some((*trim_at_s, extra_text.clone())),
                _ => None,
            })
            .expect("continues-past-transcript hint");
        assert!(hint.1.starts_with("so when you look around"), "{}", hint.1);
        // trim point = end of the last transcript word ("good") in the ASR timeline
        let last_t = JORDAN.split_whitespace().count();
        assert!((hint.0 - (0.5 + (last_t - 1) as f64 * 0.3 + 0.28)).abs() < 1e-6);
        let msg = v.hints[0].message(100.0);
        assert!(msg.contains("trim it at 1:"), "{msg}");
        assert!(msg.contains("or add: 'so when you look"), "{msg}");
    }

    #[test]
    fn small_trailing_extra_only_hints_without_forcing_mismatch() {
        let asr = format!("{JORDAN} thanks bye");
        let v = run(JORDAN, &asr);
        assert!(matches!(
            v.hints.first(),
            Some(Hint::AudioContinuesPastTranscript { .. })
        ));
        assert_ne!(v.verdict, Verdict::Mismatch);
    }

    #[test]
    fn audio_starts_before_transcript() {
        let asr = format!("welcome back everyone {JORDAN}");
        let v = run(JORDAN, &asr);
        assert_eq!(v.verdict, Verdict::Mismatch);
        assert!(matches!(
            v.hints.first(),
            Some(Hint::AudioStartsBeforeTranscript { .. })
        ));
    }

    #[test]
    fn transcript_longer_than_audio() {
        let v = run(
            &format!("{JORDAN} and more words that were never said"),
            JORDAN,
        );
        assert!(v
            .hints
            .iter()
            .any(|h| matches!(h, Hint::TranscriptContinuesPastAudio { .. })));
    }

    #[test]
    fn diffs_and_display_highlighting() {
        let v = run(
            "the cat sat on the mat today",
            "the cat sit on the mat today",
        );
        assert_eq!(v.diffs.len(), 1);
        assert_eq!(v.diffs[0].kind, DiffKind::Substitute);
        assert_eq!(v.diffs[0].transcript, "sat");
        assert_eq!(v.diffs[0].heard, "sit");
        let flagged: Vec<_> = v
            .transcript_words
            .iter()
            .filter(|w| w.differs)
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(flagged, ["sat"]);
    }

    #[test]
    fn edge_activity_hints_and_helper() {
        let cfg = VerifyConfig {
            clip_duration_s: 3.0,
            start_active: true,
            end_active: true,
            ..VerifyConfig::default()
        };
        let said = "one two three four five six seven eight nine ten";
        // Tight trim, but every edge word was recognised: no hint.
        let v = verify(said, &heard(said), &cfg);
        assert_eq!(v.verdict, Verdict::Match);
        assert!(v.hints.is_empty(), "{:?}", v.hints);
        // First and last words mangled by the cut: both edges are flagged.
        let v = verify(
            said,
            &heard("ne two three four five six seven eight nine te"),
            &cfg,
        );
        assert_eq!(v.hints, vec![Hint::StartsMidWord, Hint::EndsMidWord]);
        // A mangled edge word with a quiet edge is just a recognition slip.
        let quiet = VerifyConfig {
            start_active: false,
            end_active: false,
            ..cfg
        };
        assert!(verify(
            said,
            &heard("ne two three four five six seven eight nine te"),
            &quiet
        )
        .hints
        .is_empty());

        let mut audio = vec![0.0f32; 16_000];
        for s in &mut audio[..800] {
            *s = 0.3;
        }
        assert_eq!(edge_activity(&audio, 16_000, 50), (true, false));
    }

    #[test]
    fn hallucinated_tail_after_clip_end_is_ignored() {
        let mut words = heard("hello there");
        words.push(WordTimestamp {
            word: "Okay?".into(),
            start_s: 2.0,
            end_s: 2.0,
            prob: 0.4,
        });
        let v = verify(
            "hello there",
            &words,
            &VerifyConfig {
                clip_duration_s: 2.0,
                ..VerifyConfig::default()
            },
        );
        assert_eq!(v.verdict, Verdict::Match);
        assert!(v.hints.is_empty());
    }

    #[test]
    fn no_speech_is_mismatch() {
        let v = verify("hello", &[], &VerifyConfig::default());
        assert_eq!(v.verdict, Verdict::Mismatch);
        assert_eq!(v.hints, vec![Hint::NoSpeech]);
    }

    #[test]
    fn fmt_time_formats_minutes() {
        assert_eq!(fmt_time(114.2), "1:54.2");
        assert_eq!(fmt_time(5.0), "0:05.0");
    }
}
