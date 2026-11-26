#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Port of ReadingStatsTest.kt and WordCountMetricsTest.kt
//! (mobile/app/src/test/.../bible/). Every Kotlin assertion is mirrored.
//! Tests marked "source-derived" have no Kotlin assertion; they pin behaviour
//! read from ReadingStats.kt. All functions are pure: timestamps are inputs.

use std::collections::HashMap;

use metanoia_core::stats::*;

fn approx(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-4,
        "expected {expected}, got {actual}"
    );
}

fn map<V: Copy>(pairs: &[(u32, V)]) -> HashMap<u32, V> {
    pairs.iter().copied().collect()
}

// ---------------------------------------------------------------------------
// Rolling-window cutoffs
// ---------------------------------------------------------------------------

#[test]
fn week_cutoff_is_seven_days_before_now() {
    let now = 1_000_000_000_000i64;
    assert_eq!(now - 7 * DAY_MILLIS, week_cutoff(now));
}

#[test]
fn month_cutoff_is_thirty_days_before_now() {
    let now = 1_000_000_000_000i64;
    assert_eq!(now - 30 * DAY_MILLIS, month_cutoff(now));
}

#[test]
fn year_cutoff_is_three_sixty_five_days_before_now() {
    let now = 1_000_000_000_000i64;
    assert_eq!(now - 365 * DAY_MILLIS, year_cutoff(now));
}

// ---------------------------------------------------------------------------
// days_since
// ---------------------------------------------------------------------------

#[test]
fn days_since_computes_whole_days() {
    assert_eq!(3, days_since(0, 3 * DAY_MILLIS));
}

#[test]
fn days_since_partial_day_floors_down() {
    assert_eq!(3, days_since(0, 3 * DAY_MILLIS + DAY_MILLIS / 2));
}

#[test]
fn days_since_same_instant_is_zero() {
    assert_eq!(0, days_since(5000, 5000));
}

#[test]
fn days_since_never_negative_even_if_since_is_after_now() {
    assert_eq!(0, days_since(DAY_MILLIS, 0));
}

// ---------------------------------------------------------------------------
// lerp_color
// ---------------------------------------------------------------------------

#[test]
fn lerp_color_at_zero_returns_from_color() {
    assert_eq!(0x112233, lerp_color(0x112233, 0xAABBCC, 0.0));
}

#[test]
fn lerp_color_at_one_returns_to_color() {
    assert_eq!(0xAABBCC, lerp_color(0x112233, 0xAABBCC, 1.0));
}

#[test]
fn lerp_color_at_half_is_midpoint() {
    // 0x00 -> 0xFF at p=0.5 lands on 0x7F (127, truncated).
    assert_eq!(0x7F7F7F, lerp_color(0x000000, 0xFFFFFF, 0.5));
}

#[test]
fn lerp_color_clamps_below_zero() {
    assert_eq!(0x112233, lerp_color(0x112233, 0xAABBCC, -1.0));
}

#[test]
fn lerp_color_clamps_above_one() {
    assert_eq!(0xAABBCC, lerp_color(0x112233, 0xAABBCC, 2.0));
}

#[test]
fn lerp_color_same_color_is_stable_at_any_progress() {
    assert_eq!(0x9ece6a, lerp_color(0x9ece6a, 0x9ece6a, 0.37));
}

// ---------------------------------------------------------------------------
// current_streak
// ---------------------------------------------------------------------------

#[test]
fn current_streak_empty_input_is_zero() {
    assert_eq!(0, current_streak(&[], 100));
}

#[test]
fn current_streak_single_day_read_today_is_one() {
    assert_eq!(1, current_streak(&[100], 100));
}

#[test]
fn current_streak_anchored_on_today_counts_consecutive_days_back() {
    assert_eq!(3, current_streak(&[100, 99, 98], 100));
}

#[test]
fn current_streak_anchored_on_yesterday_still_alive_if_today_not_read() {
    assert_eq!(2, current_streak(&[99, 98], 100));
}

#[test]
fn current_streak_broken_by_gap_of_two_or_more_days_is_zero() {
    assert_eq!(0, current_streak(&[97, 96, 95], 100));
}

#[test]
fn current_streak_dedupes_and_sorts_defensively() {
    assert_eq!(3, current_streak(&[99, 100, 98, 99, 100], 100));
}

// ---------------------------------------------------------------------------
// longest_streak
// ---------------------------------------------------------------------------

#[test]
fn longest_streak_empty_input_is_zero() {
    assert_eq!(0, longest_streak(&[]));
}

#[test]
fn longest_streak_single_day_is_one() {
    assert_eq!(1, longest_streak(&[42]));
}

#[test]
fn longest_streak_differs_from_current_streak() {
    let days = [1, 2, 3, 4, 5, 8, 9];
    assert_eq!(5, longest_streak(&days));
    // Anchored on yesterday (9) since today (10) is unread: only 2.
    assert_eq!(2, current_streak(&days, 10));
}

#[test]
fn longest_streak_dedupes_and_handles_unsorted_input() {
    assert_eq!(5, longest_streak(&[10, 8, 9, 8, 11, 7]));
}

// ---------------------------------------------------------------------------
// most_active_day_of_week
// ---------------------------------------------------------------------------

#[test]
fn most_active_day_of_week_all_zero_is_none() {
    assert_eq!(None, most_active_day_of_week(&[0; 7]));
}

#[test]
fn most_active_day_of_week_picks_max_index() {
    // 0=Sunday .. 6=Saturday; Wednesday (3) is the max.
    assert_eq!(Some(3), most_active_day_of_week(&[1, 2, 3, 10, 4, 5, 6]));
}

#[test]
fn most_active_day_of_week_tie_breaks_to_lowest_index() {
    assert_eq!(Some(1), most_active_day_of_week(&[0, 5, 0, 5, 0, 0, 0]));
}

// ---------------------------------------------------------------------------
// most_active_time_of_day
// ---------------------------------------------------------------------------

#[test]
fn most_active_time_of_day_all_zero_is_not_enough_data() {
    assert_eq!(NOT_ENOUGH_DATA, most_active_time_of_day(&[0; 24]));
}

#[test]
fn most_active_time_of_day_morning_boundaries_5_through_11() {
    let mut counts = [0u32; 24];
    counts[5] = 1;
    counts[11] = 1;
    assert_eq!("Morning", most_active_time_of_day(&counts));
}

#[test]
fn most_active_time_of_day_afternoon_boundaries_12_through_16() {
    let mut counts = [0u32; 24];
    counts[12] = 1;
    counts[16] = 1;
    assert_eq!("Afternoon", most_active_time_of_day(&counts));
}

#[test]
fn most_active_time_of_day_evening_boundaries_17_through_21() {
    let mut counts = [0u32; 24];
    counts[17] = 1;
    counts[21] = 1;
    assert_eq!("Evening", most_active_time_of_day(&counts));
}

#[test]
fn most_active_time_of_day_night_wraps_past_midnight_22_through_4() {
    let mut counts = [0u32; 24];
    counts[22] = 1;
    counts[23] = 1;
    counts[0] = 1;
    counts[4] = 1;
    assert_eq!("Night", most_active_time_of_day(&counts));
}

#[test]
fn most_active_time_of_day_tie_breaks_in_morning_afternoon_evening_night_order() {
    let mut counts = [0u32; 24];
    counts[6] = 3; // Morning
    counts[14] = 3; // Afternoon
    assert_eq!("Morning", most_active_time_of_day(&counts));
}

// ---------------------------------------------------------------------------
// Word count metrics (WordCountMetricsTest.kt)
// ---------------------------------------------------------------------------

#[test]
fn calculate_word_count_matches_kotlin_cases() {
    assert_eq!(0, calculate_word_count(""));
    assert_eq!(0, calculate_word_count("   "));
    assert_eq!(1, calculate_word_count("Hello"));
    assert_eq!(5, calculate_word_count("Hello world, this is  Kotlin."));
    assert_eq!(
        5,
        calculate_word_count("   Hello   world, this is Kotlin.  ")
    );
}

#[test]
fn format_reading_time_at_200_wpm() {
    assert_eq!("< 1 min", format_reading_time(0, DEFAULT_WORDS_PER_MINUTE));
    assert_eq!(
        "< 1 min",
        format_reading_time(100, DEFAULT_WORDS_PER_MINUTE)
    );
    assert_eq!("1 min", format_reading_time(200, DEFAULT_WORDS_PER_MINUTE));
    assert_eq!("1 min", format_reading_time(201, DEFAULT_WORDS_PER_MINUTE));
    assert_eq!("2 min", format_reading_time(400, DEFAULT_WORDS_PER_MINUTE));
    assert_eq!("2 min", format_reading_time(401, DEFAULT_WORDS_PER_MINUTE));
}

#[test]
fn calculate_book_word_count_sums_chapters() {
    assert_eq!(
        450,
        calculate_book_word_count(&map(&[(1, 100), (2, 200), (3, 150)]))
    );
    assert_eq!(0, calculate_book_word_count(&HashMap::new()));
}

// ---------------------------------------------------------------------------
// Source-derived (no Kotlin assertion): behaviour read from ReadingStats.kt
// ---------------------------------------------------------------------------

#[test]
fn source_derived_format_total_reading_time() {
    assert_eq!("< 1m", format_total_reading_time(0));
    assert_eq!("< 1m", format_total_reading_time(59));
    assert_eq!("1m", format_total_reading_time(60));
    assert_eq!("1h 0m", format_total_reading_time(3600));
    assert_eq!("1h 2m", format_total_reading_time(3725));
}

#[test]
fn source_derived_time_based_progress() {
    approx(
        calculate_time_based_progress(30, 200, DEFAULT_WORDS_PER_MINUTE),
        0.5,
    );
    approx(
        calculate_time_based_progress(10_000, 200, DEFAULT_WORDS_PER_MINUTE),
        1.0,
    );
    approx(
        calculate_time_based_progress(0, 200, DEFAULT_WORDS_PER_MINUTE),
        0.0,
    );
    approx(
        calculate_time_based_progress(30, 0, DEFAULT_WORDS_PER_MINUTE),
        0.0,
    );
}

#[test]
fn source_derived_is_chapter_considered_read_threshold() {
    assert!(is_chapter_considered_read(
        30,
        200,
        DEFAULT_WORDS_PER_MINUTE,
        0.5
    ));
    assert!(!is_chapter_considered_read(
        29,
        200,
        DEFAULT_WORDS_PER_MINUTE,
        0.5
    ));
}

#[test]
fn source_derived_book_completion_weights_chapters_and_time() {
    // Chapter 1 fully read (60s of 60s expected), chapter 2 unread, 2 total.
    // chapterFraction = 0.5, timeFraction = 0.5 -> 0.5*0.7 + 0.5*0.3 = 0.5.
    let times = map(&[(1, 60i64), (2, 0)]);
    let words = map(&[(1, 200u32), (2, 200)]);
    approx(
        calculate_book_completion(&times, &words, 2, DEFAULT_WORDS_PER_MINUTE, 0.5),
        0.5,
    );
    assert_eq!(
        0.0,
        calculate_book_completion(&times, &words, 0, DEFAULT_WORDS_PER_MINUTE, 0.5)
    );
}

#[test]
fn source_derived_chapter_reading_status() {
    let statuses = get_chapter_reading_status(
        &map(&[(1, 30i64)]),
        &map(&[(1, 200u32)]),
        DEFAULT_WORDS_PER_MINUTE,
        0.5,
    );
    let s = &statuses[&1];
    assert_eq!(1, s.chapter);
    assert_eq!(200, s.word_count);
    assert_eq!(30, s.reading_time_seconds);
    approx(s.expected_time_seconds, 60.0);
    approx(s.progress, 0.5);
    assert!(s.is_considered_read);
    approx(s.remaining_time_seconds, 30.0);
}

#[test]
fn source_derived_overall_completion() {
    let completion = map_str(&[("John", 0.5f32)]);
    let total = |name: &str| if name == "John" { 21 } else { 0 };
    // (0.5 * 21).toInt() = 10 chapters of 66.
    approx(
        calculate_overall_completion(&completion, total, 66),
        10.0 / 66.0,
    );
    approx(calculate_overall_completion(&completion, total, 0), 0.0);
}

fn map_str(pairs: &[(&str, f32)]) -> HashMap<String, f32> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

#[test]
fn source_derived_book_progress_summary() {
    let statuses = get_chapter_reading_status(
        &map(&[(1, 60i64), (2, 0)]),
        &map(&[(1, 200u32), (2, 200)]),
        DEFAULT_WORDS_PER_MINUTE,
        0.5,
    );
    let progress = BookReadingProgress {
        book_name: "Genesis".to_string(),
        total_chapters: 50,
        completion_fraction: 0.5,
        chapter_status: statuses,
        total_words: 1000,
        total_reading_time_seconds: 300,
    };
    assert_eq!(1, progress.completed_chapters());
    assert_eq!(200, progress.average_reading_speed());
    assert_eq!("5m", progress.formatted_reading_time());
}

#[test]
fn source_derived_average_speed_zero_minutes_does_not_panic() {
    // Kotlin divides by whole minutes (0 here) and would throw; Rust returns 0.
    let progress = BookReadingProgress {
        book_name: "John".to_string(),
        total_chapters: 21,
        completion_fraction: 0.0,
        chapter_status: HashMap::new(),
        total_words: 1000,
        total_reading_time_seconds: 30,
    };
    assert_eq!(0, progress.average_reading_speed());
}

#[test]
fn source_derived_reading_speed_category() {
    assert_eq!("Leisurely", reading_speed_category(149));
    assert_eq!("Average", reading_speed_category(150));
    assert_eq!("Average", reading_speed_category(199));
    assert_eq!("Focused", reading_speed_category(200));
    assert_eq!("Speed Reader", reading_speed_category(250));
    assert_eq!("Scholar", reading_speed_category(300));
}

#[test]
fn source_derived_estimate_session_completion() {
    let (progress, remaining) = estimate_session_completion(200, 30, DEFAULT_WORDS_PER_MINUTE);
    approx(progress, 0.5);
    assert_eq!(30, remaining);
    assert_eq!(
        (0.0, 0),
        estimate_session_completion(0, 30, DEFAULT_WORDS_PER_MINUTE)
    );
    assert_eq!(
        (0.0, 0),
        estimate_session_completion(200, 0, DEFAULT_WORDS_PER_MINUTE)
    );
}

#[test]
fn source_derived_format_remaining_time_reuses_word_formatter() {
    // Kotlin passes remaining *seconds* into formatReadingTime (a word count).
    // Ported as-is; 400 "words" at 200 wpm -> "2 min".
    assert_eq!("2 min", format_remaining_time(400.0));
    assert_eq!("< 1 min", format_remaining_time(30.0));
}
