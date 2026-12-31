//! Real-time Live Voice Call primitives:
//! - [`CallSession`] & [`CancelToken`] for sub-millisecond instant barge-in cancellation
//! - [`ClauseAccumulator`] for streaming LLM tokens into speakable first-clause TTS chunks
//! - [`stream_offline_reply`] and [`stream_reply_with_edge_llm`] for clause-by-clause streaming

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::{offline_greek_reply, TutorContext};

/// Lightweight lock-free cancellation handle bound to a single voice call turn.
#[derive(Debug, Clone)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

/// Coordinates active turn epochs and instant barge-in cancellation for a live voice call.
#[derive(Debug, Default)]
pub struct CallSession {
    epoch: AtomicU64,
    active_cancel: Mutex<Option<CancelToken>>,
}

impl CallSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels any previous in-flight turn and starts a new turn with a fresh epoch & cancel token.
    pub fn begin_turn(&self) -> (u64, CancelToken) {
        // Publish the epoch and its token under one lock. Concurrent starts
        // must never install an older token over the newest one.
        let mut active = self.active_cancel.lock().unwrap_or_else(|e| e.into_inner());
        let next = self.epoch.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let token = CancelToken::new();
        if let Some(prev) = active.replace(token.clone()) {
            prev.cancel();
        }
        (next, token)
    }

    /// Instant barge-in: invalidates the current turn epoch and signals cancellation immediately.
    pub fn barge_in(&self) {
        let mut active = self.active_cancel.lock().unwrap_or_else(|e| e.into_inner());
        self.epoch.fetch_add(1, Ordering::SeqCst);
        if let Some(prev) = active.take() {
            prev.cancel();
        }
    }

    /// Returns `true` only if `turn_id` is still the active, un-interrupted turn.
    pub fn is_turn_active(&self, turn_id: u64) -> bool {
        self.epoch.load(Ordering::SeqCst) == turn_id
    }
}

/// Accumulates streamed text tokens and flushes complete speakable clauses as soon as a
/// sentence boundary (`.`, `?`, `!`, `;`) or long comma boundary arrives.
#[derive(Debug, Default)]
pub struct ClauseAccumulator {
    buf: String,
    in_think: bool,
}

impl ClauseAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a streamed token piece and returns a ready speakable clause when a boundary hits.
    pub fn push_token(&mut self, token: &str) -> Option<String> {
        self.buf.push_str(token);

        // Strip any <think>...</think> blocks emitted by reasoning models on the fly.
        loop {
            if self.in_think {
                if let Some(end) = self.buf.find("</think>") {
                    self.buf.drain(..end + "</think>".len());
                    self.in_think = false;
                } else {
                    self.buf.clear();
                    return None;
                }
            } else if let Some(start) = self.buf.find("<think>") {
                if let Some(end) = self.buf[start..].find("</think>") {
                    self.buf
                        .replace_range(start..start + end + "</think>".len(), "");
                } else {
                    self.buf.truncate(start);
                    self.in_think = true;
                    break;
                }
            } else {
                break;
            }
        }

        // Emit as soon as we see a sentence boundary followed by whitespace (or at end of token).
        if let Some(cut) = find_clause_boundary(&self.buf) {
            let clause = self.buf[..cut].trim().to_owned();
            let rest = self.buf[cut..].trim_start().to_owned();
            self.buf = rest;
            if !clause.is_empty() {
                return Some(clause);
            }
        }
        None
    }

    /// Flushes any remaining partial clause when generation completes.
    pub fn finish(&mut self) -> Option<String> {
        if self.in_think {
            self.buf.clear();
            return None;
        }
        let tail = self.buf.trim().to_owned();
        self.buf.clear();
        (!tail.is_empty()).then_some(tail)
    }
}

fn find_clause_boundary(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(b, b'.' | b'?' | b'!' | b';') {
            // Avoid splitting abbreviations or chapter:verse refs if followed by a digit.
            let next_is_digit = bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit());
            let next_is_boundary = bytes.get(i + 1).is_none_or(|c| c.is_ascii_whitespace());
            if !next_is_digit && next_is_boundary && s[..=i].split_whitespace().count() >= 3 {
                return Some(i + 1);
            }
        }
    }
    None
}

/// Streams the humanized offline Greek tutor reply clause-by-clause with cancellation checks.
pub fn stream_offline_reply<F>(
    ctx: &TutorContext,
    question: &str,
    cancel: &CancelToken,
    mut on_clause: F,
) where
    F: FnMut(&str),
{
    if cancel.is_cancelled() {
        return;
    }
    let full = offline_greek_reply(ctx, question);
    let mut acc = ClauseAccumulator::new();
    for word in full.split_inclusive(' ') {
        if cancel.is_cancelled() {
            return;
        }
        if let Some(clause) = acc.push_token(word) {
            on_clause(&clause);
        }
    }
    if !cancel.is_cancelled() {
        if let Some(tail) = acc.finish() {
            on_clause(&tail);
        }
    }
}

/// Streams a reply from an installed pure-Rust `Qwen3-0.6B`/`1.7B` GGUF clause-by-clause
/// (falling back to `stream_offline_reply` when no GGUF is installed), aborting immediately on `cancel`.
pub fn stream_reply_with_edge_llm<F>(
    models_dir: &Path,
    ctx: &TutorContext,
    question: &str,
    cancel: &CancelToken,
    mut on_clause: F,
) where
    F: FnMut(&str),
{
    if cancel.is_cancelled() {
        return;
    }
    if let Some(model_path) = crate::edge_llm::find_installed_edge_llm(models_dir) {
        if crate::edge_llm::generate_reply_streaming(
            &model_path,
            ctx,
            question,
            cancel,
            &mut on_clause,
        )
        .is_ok()
        {
            return;
        }
    }
    stream_offline_reply(ctx, question, cancel, on_clause);
}
