//! Dynamic Time Warping (DTW) alignment over Whisper cross-attention weights
//! for word-level timestamps, plus a word-boundary snap helper for clip editors.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Default Whisper encoder frame duration in seconds (2x strided 10 ms mel = 20 ms).
pub const WHISPER_FRAME_DURATION_S: f64 = 0.02;

/// A single word with aligned start/end timestamps and mean token probability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordTimestamp {
    pub word: String,
    pub start_s: f64,
    pub end_s: f64,
    pub prob: f32,
}

/// Applies a 1-D median filter of odd `width` to `data` (reflecting edge samples).
///
/// Whisper uses a median filter (typically width 7) across the time axis of
/// cross-attention weights before DTW to suppress attention spikes.
pub fn median_filter_1d(data: &[f32], width: usize) -> Vec<f32> {
    if data.is_empty() || width <= 1 {
        return data.to_vec();
    }
    let half = width / 2;
    let n = data.len();
    let mut window = Vec::with_capacity(width);
    let mut out = Vec::with_capacity(n);

    for i in 0..n {
        window.clear();
        for offset in 0..width {
            let idx = (i as isize + offset as isize - half as isize)
                .clamp(0, (n - 1) as isize) as usize;
            window.push(data[idx]);
        }
        window.sort_by(|a, b| a.total_cmp(b));
        out.push(window[window.len() / 2]);
    }
    out
}

/// Z-normalizes each row of a `[rows, cols]` row-major matrix (zero mean, unit std).
pub fn z_normalize_rows(matrix: &[f32], rows: usize, cols: usize) -> Result<Vec<f32>> {
    if matrix.len() != rows * cols {
        return Err(Error::Dtw(format!(
            "z_normalize_rows: expected {} elements ({rows}x{cols}), got {}",
            rows * cols,
            matrix.len()
        )));
    }
    let mut out = vec![0.0f32; matrix.len()];
    if cols == 0 {
        return Ok(out);
    }
    for r in 0..rows {
        let row = &matrix[r * cols..(r + 1) * cols];
        let mean = row.iter().copied().sum::<f32>() / cols as f32;
        let var = row
            .iter()
            .map(|&v| {
                let d = v - mean;
                d * d
            })
            .sum::<f32>()
            / cols as f32;
        let std = var.sqrt().max(1e-6);
        for c in 0..cols {
            out[r * cols + c] = (row[c] - mean) / std;
        }
    }
    Ok(out)
}

/// Computes the optimal monotonic DTW alignment path through a `[n_tokens, n_frames]`
/// cost matrix (lower cost = better alignment, e.g. negated attention weights).
///
/// Returns a path of `(token_idx, frame_idx)` pairs ordered from `(0, 0)` to
/// `(n_tokens - 1, n_frames - 1)`.
pub fn dtw_align(cost: &[f32], n_tokens: usize, n_frames: usize) -> Result<Vec<(usize, usize)>> {
    if n_tokens == 0 || n_frames == 0 {
        return Err(Error::Dtw(
            "dtw_align requires non-zero n_tokens and n_frames".into(),
        ));
    }
    if cost.len() != n_tokens * n_frames {
        return Err(Error::Dtw(format!(
            "dtw_align: expected {} elements ({n_tokens}x{n_frames}), got {}",
            n_tokens * n_frames,
            cost.len()
        )));
    }

    let stride = n_frames + 1;
    let mut dp = vec![f32::INFINITY; (n_tokens + 1) * stride];
    // Backpointer: 0 = diagonal (i-1, j-1), 1 = up (i-1, j), 2 = left (i, j-1)
    let mut trace = vec![0u8; (n_tokens + 1) * stride];
    dp[0] = 0.0;

    for i in 1..=n_tokens {
        for j in 1..=n_frames {
            let c = cost[(i - 1) * n_frames + (j - 1)];
            let diag = dp[(i - 1) * stride + (j - 1)];
            let up = dp[(i - 1) * stride + j];
            let left = dp[i * stride + (j - 1)];

            let (best, dir) = if diag <= up && diag <= left {
                (diag, 0u8)
            } else if up <= left {
                (up, 1u8)
            } else {
                (left, 2u8)
            };
            dp[i * stride + j] = c + best;
            trace[i * stride + j] = dir;
        }
    }

    // Backtrack from (n_tokens, n_frames) to (1, 1).
    let mut path = Vec::with_capacity(n_tokens + n_frames);
    let mut i = n_tokens;
    let mut j = n_frames;
    while i > 0 && j > 0 {
        path.push((i - 1, j - 1));
        if i == 1 && j == 1 {
            break;
        }
        match trace[i * stride + j] {
            0 => {
                i -= 1;
                j -= 1;
            }
            1 => {
                i -= 1;
            }
            _ => {
                j -= 1;
            }
        }
    }
    path.reverse();
    Ok(path)
}

/// Aligns word spans against a `[n_tokens, n_frames]` cross-attention weight matrix
/// using z-normalization, median filtering, and DTW.
///
/// `words` is a slice of `(word_text, token_indices, probability)` where each
/// `token_index` is in `0..n_tokens`.
pub fn align_words_from_attention(
    words: &[(String, Vec<usize>, f32)],
    attention: &[f32],
    n_tokens: usize,
    n_frames: usize,
    frame_duration_s: f64,
    chunk_offset_s: f64,
) -> Result<Vec<WordTimestamp>> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    if n_tokens == 0 || n_frames == 0 {
        return Err(Error::Dtw(
            "attention matrix must have non-zero dimensions".into(),
        ));
    }

    // Z-normalize rows across frames, apply median filter, and negate to form DTW cost.
    let norm = z_normalize_rows(attention, n_tokens, n_frames)?;
    let filter_width = if n_frames >= 7 { 7 } else { 1 };
    let mut cost = vec![0.0f32; n_tokens * n_frames];
    for r in 0..n_tokens {
        let filtered = median_filter_1d(&norm[r * n_frames..(r + 1) * n_frames], filter_width);
        for c in 0..n_frames {
            cost[r * n_frames + c] = -filtered[c];
        }
    }

    let path = dtw_align(&cost, n_tokens, n_frames)?;

    // For each token index, track the first and last aligned frame on the DTW path.
    let mut token_start_frame = vec![usize::MAX; n_tokens];
    let mut token_end_frame = vec![0usize; n_tokens];
    for &(tok, frame) in &path {
        if frame < token_start_frame[tok] {
            token_start_frame[tok] = frame;
        }
        if frame >= token_end_frame[tok] {
            token_end_frame[tok] = frame + 1;
        }
    }

    let mut out = Vec::with_capacity(words.len());
    let mut prev_end_s = chunk_offset_s;

    for (word, tok_indices, prob) in words {
        let mut min_f = usize::MAX;
        let mut max_f = 0usize;
        for &t in tok_indices {
            if t < n_tokens && token_start_frame[t] != usize::MAX {
                min_f = min_f.min(token_start_frame[t]);
                max_f = max_f.max(token_end_frame[t]);
            }
        }
        let (start_s, end_s) = if min_f == usize::MAX {
            (prev_end_s, prev_end_s)
        } else {
            let s = (chunk_offset_s + min_f as f64 * frame_duration_s).max(prev_end_s);
            let e = (chunk_offset_s + max_f as f64 * frame_duration_s).max(s);
            (s, e)
        };
        prev_end_s = end_s;
        out.push(WordTimestamp {
            word: word.clone(),
            start_s,
            end_s,
            prob: *prob,
        });
    }

    Ok(out)
}

/// Snaps a clip selection `[start_s, end_s]` to the nearest word boundaries within
/// `tolerance_s`.
///
/// - `start_s` snaps to the nearest `word.start_s` within `tolerance_s`.
/// - `end_s` snaps to the nearest `word.end_s` within `tolerance_s`.
/// - Guarantees `snapped_start <= snapped_end`.
pub fn snap_to_word_boundaries(
    words: &[WordTimestamp],
    start_s: f64,
    end_s: f64,
    tolerance_s: f64,
) -> (f64, f64) {
    let (lo, hi) = if start_s <= end_s {
        (start_s, end_s)
    } else {
        (end_s, start_s)
    };
    if words.is_empty() || tolerance_s <= 0.0 {
        return (lo, hi);
    }

    let mut snapped_start = lo;
    let mut best_start_dist = tolerance_s;
    for w in words {
        let dist = (w.start_s - lo).abs();
        if dist <= best_start_dist {
            best_start_dist = dist;
            snapped_start = w.start_s;
        }
    }

    let mut snapped_end = hi;
    let mut best_end_dist = tolerance_s;
    for w in words {
        let dist = (w.end_s - hi).abs();
        if dist <= best_end_dist {
            best_end_dist = dist;
            snapped_end = w.end_s;
        }
    }

    if snapped_start > snapped_end {
        (lo, hi)
    } else {
        (snapped_start, snapped_end)
    }
}
