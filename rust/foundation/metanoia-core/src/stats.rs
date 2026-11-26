//! Pure reading statistics. Port of mobile/app/src/main/java/com/bytecats/metanoia/bible/ReadingStats.kt.
//! No DB and no clock: timestamps and epoch days are passed in by the caller.

use std::collections::{HashMap, HashSet};

pub const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;
pub const DEFAULT_WORDS_PER_MINUTE: u32 = 200;
pub const NOT_ENOUGH_DATA: &str = "Not enough data";

// Rolling windows, not calendar buckets.
pub fn week_cutoff(now_millis: i64) -> i64 {
    now_millis.saturating_sub(7 * DAY_MILLIS)
}

pub fn month_cutoff(now_millis: i64) -> i64 {
    now_millis.saturating_sub(30 * DAY_MILLIS)
}

pub fn year_cutoff(now_millis: i64) -> i64 {
    now_millis.saturating_sub(365 * DAY_MILLIS)
}

/// Whole days from `since_millis` to `now_millis`, floored at 0.
pub fn days_since(since_millis: i64, now_millis: i64) -> u32 {
    let days = now_millis.saturating_sub(since_millis) / DAY_MILLIS;
    u32::try_from(days.max(0)).unwrap_or(u32::MAX)
}

/// Linear interpolation between two 0xRRGGBB colors, `progress` clamped to [0, 1].
pub fn lerp_color(from: u32, to: u32, progress: f32) -> u32 {
    let p = progress.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let f = ((from >> shift) & 0xFF) as f32;
        let t = ((to >> shift) & 0xFF) as f32;
        ((f + (t - f) * p) as i32).clamp(0, 255) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Unbroken run of days ending today, or yesterday if today is not yet read.
pub fn current_streak(read_epoch_days_descending: &[i64], today_epoch_day: i64) -> u32 {
    let days: HashSet<i64> = read_epoch_days_descending.iter().copied().collect();
    let anchor = if days.contains(&today_epoch_day) {
        today_epoch_day
    } else if days.contains(&(today_epoch_day - 1)) {
        today_epoch_day - 1
    } else {
        return 0;
    };
    let mut streak = 0;
    let mut day = anchor;
    while days.contains(&day) {
        streak += 1;
        day -= 1;
    }
    streak
}

/// Longest run of consecutive days anywhere in the input (order and duplicates ignored).
pub fn longest_streak(read_epoch_days: &[i64]) -> u32 {
    let days: HashSet<i64> = read_epoch_days.iter().copied().collect();
    let mut longest = 0;
    for &day in &days {
        // Count each run once, from its first member.
        if !days.contains(&day.wrapping_sub(1)) {
            let mut length = 1;
            let mut next = day.wrapping_add(1);
            while days.contains(&next) {
                length += 1;
                next = next.wrapping_add(1);
            }
            longest = longest.max(length);
        }
    }
    longest
}

/// Index (0=Sunday .. 6=Saturday) of the largest count; first max wins. None if all zero.
pub fn most_active_day_of_week(counts: &[u32]) -> Option<usize> {
    let mut best: Option<(usize, u32)> = None;
    for (i, &c) in counts.iter().enumerate() {
        if c > 0 && best.is_none_or(|(_, bv)| c > bv) {
            best = Some((i, c));
        }
    }
    best.map(|(i, _)| i)
}

/// Bucket a 24-entry hour histogram into Morning/Afternoon/Evening/Night.
/// Ties resolve in that order; returns [`NOT_ENOUGH_DATA`] when all hours are zero.
pub fn most_active_time_of_day(hour_counts: &[u32]) -> &'static str {
    let sum = |range: std::ops::RangeInclusive<usize>| -> u64 {
        range
            .map(|h| u64::from(hour_counts.get(h).copied().unwrap_or(0)))
            .sum()
    };
    let buckets = [
        ("Morning", sum(5..=11)),
        ("Afternoon", sum(12..=16)),
        ("Evening", sum(17..=21)),
        ("Night", sum(22..=23) + sum(0..=4)),
    ];
    let mut best = buckets[0];
    for &b in &buckets[1..] {
        if b.1 > best.1 {
            best = b;
        }
    }
    if best.1 == 0 {
        NOT_ENOUGH_DATA
    } else {
        best.0
    }
}

/// Overall completion fraction across all books.
pub fn calculate_overall_completion(
    read_completion: &HashMap<String, f32>,
    get_book_total_chapters: impl Fn(&str) -> u32,
    total_chapters: u32,
) -> f32 {
    if total_chapters == 0 {
        return 0.0;
    }
    let read_chapters: i64 = read_completion
        .iter()
        .map(|(name, frac)| i64::from((frac * get_book_total_chapters(name) as f32) as i32))
        .sum();
    read_chapters as f32 / total_chapters as f32
}

/// Whitespace-separated word count.
pub fn calculate_word_count(text: &str) -> u32 {
    text.split_whitespace().count() as u32
}

/// "< 1 min" below one whole minute, otherwise "N min".
pub fn format_reading_time(word_count: u32, words_per_minute: u32) -> String {
    let minutes = word_count.checked_div(words_per_minute).unwrap_or(0);
    if minutes < 1 {
        "< 1 min".to_string()
    } else {
        format!("{minutes} min")
    }
}

pub fn calculate_book_word_count(chapter_word_counts: &HashMap<u32, u32>) -> u32 {
    chapter_word_counts
        .values()
        .fold(0u32, |acc, &w| acc.saturating_add(w))
}

/// "Hh Mm", "Mm" or "< 1m".
pub fn format_total_reading_time(total_seconds: i64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        "< 1m".to_string()
    }
}

fn expected_seconds(word_count: u32, words_per_minute: u32) -> f32 {
    word_count as f32 / words_per_minute as f32 * 60.0
}

/// Time spent divided by expected reading time, clamped to [0, 1].
pub fn calculate_time_based_progress(
    reading_time_seconds: i64,
    word_count: u32,
    words_per_minute: u32,
) -> f32 {
    if word_count == 0 {
        return 0.0;
    }
    let progress = reading_time_seconds as f32 / expected_seconds(word_count, words_per_minute);
    progress.clamp(0.0, 1.0)
}

pub fn is_chapter_considered_read(
    reading_time_seconds: i64,
    word_count: u32,
    words_per_minute: u32,
    min_threshold: f32,
) -> bool {
    calculate_time_based_progress(reading_time_seconds, word_count, words_per_minute)
        >= min_threshold
}

/// Blend of completed-chapter fraction (weight 0.7) and mean time progress (weight 0.3).
pub fn calculate_book_completion(
    chapter_reading_times: &HashMap<u32, i64>,
    chapter_word_counts: &HashMap<u32, u32>,
    total_chapters: u32,
    words_per_minute: u32,
    min_threshold: f32,
) -> f32 {
    if total_chapters == 0 {
        return 0.0;
    }
    let mut completed = 0u32;
    let mut total_progress = 0.0f32;
    for (&chapter, &word_count) in chapter_word_counts {
        let reading_time = chapter_reading_times.get(&chapter).copied().unwrap_or(0);
        let progress = calculate_time_based_progress(reading_time, word_count, words_per_minute);
        if progress >= min_threshold {
            completed += 1;
        }
        total_progress += progress;
    }
    let total = total_chapters as f32;
    let chapter_fraction = completed as f32 / total;
    let time_fraction = total_progress / total;
    (chapter_fraction * 0.7 + time_fraction * 0.3).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChapterReadingStatus {
    pub chapter: u32,
    pub word_count: u32,
    pub reading_time_seconds: i64,
    pub expected_time_seconds: f32,
    pub progress: f32,
    pub is_considered_read: bool,
    pub remaining_time_seconds: f32,
}

/// Per-chapter detail for every chapter that has a word count.
pub fn get_chapter_reading_status(
    chapter_reading_times: &HashMap<u32, i64>,
    chapter_word_counts: &HashMap<u32, u32>,
    words_per_minute: u32,
    min_threshold: f32,
) -> HashMap<u32, ChapterReadingStatus> {
    chapter_word_counts
        .iter()
        .map(|(&chapter, &word_count)| {
            let reading_time = chapter_reading_times.get(&chapter).copied().unwrap_or(0);
            let expected = expected_seconds(word_count, words_per_minute);
            let progress =
                calculate_time_based_progress(reading_time, word_count, words_per_minute);
            let status = ChapterReadingStatus {
                chapter,
                word_count,
                reading_time_seconds: reading_time,
                expected_time_seconds: expected,
                progress,
                is_considered_read: progress >= min_threshold,
                remaining_time_seconds: (expected - reading_time as f32).max(0.0),
            };
            (chapter, status)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BookReadingProgress {
    pub book_name: String,
    pub total_chapters: u32,
    pub completion_fraction: f32,
    pub chapter_status: HashMap<u32, ChapterReadingStatus>,
    pub total_words: u32,
    pub total_reading_time_seconds: i64,
}

impl BookReadingProgress {
    pub fn completed_chapters(&self) -> u32 {
        self.chapter_status
            .values()
            .filter(|s| s.is_considered_read)
            .count() as u32
    }

    /// Words per minute, from whole minutes. 0 when under one whole minute of reading.
    /// (Kotlin divides by zero in that case; the port returns 0 instead.)
    pub fn average_reading_speed(&self) -> u32 {
        if self.total_reading_time_seconds <= 0 {
            return 0;
        }
        let minutes = self.total_reading_time_seconds / 60;
        (i64::from(self.total_words)
            .checked_div(minutes)
            .unwrap_or(0)) as u32
    }

    pub fn formatted_reading_time(&self) -> String {
        format_total_reading_time(self.total_reading_time_seconds)
    }
}

/// Kotlin passes remaining *seconds* into the word-based formatter; ported as-is.
pub fn format_remaining_time(remaining_seconds: f32) -> String {
    format_reading_time(remaining_seconds.max(0.0) as u32, DEFAULT_WORDS_PER_MINUTE)
}

pub fn reading_speed_category(words_per_minute: u32) -> &'static str {
    match words_per_minute {
        0..=149 => "Leisurely",
        150..=199 => "Average",
        200..=249 => "Focused",
        250..=299 => "Speed Reader",
        _ => "Scholar",
    }
}

/// (progress clamped to [0, 1], whole seconds remaining). Zero when no time or no words.
pub fn estimate_session_completion(
    word_count: u32,
    elapsed_seconds: i64,
    words_per_minute: u32,
) -> (f32, i64) {
    if elapsed_seconds <= 0 || word_count == 0 {
        return (0.0, 0);
    }
    let expected = expected_seconds(word_count, words_per_minute);
    let progress = (elapsed_seconds as f32 / expected).clamp(0.0, 1.0);
    let remaining = (expected as i64 - elapsed_seconds).max(0);
    (progress, remaining)
}
