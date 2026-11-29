#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_insights::streak::Streak;

fn observe_all(days: &[i64]) -> Streak {
    let mut streak = Streak::default();
    for &day in days {
        streak.observe(day);
    }
    streak
}

#[test]
fn a_consecutive_run_is_the_longest_streak() {
    let streak = observe_all(&[0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(streak.longest, 7);
    assert_eq!(streak.current(6), 7);
    assert_eq!(streak.current(7), 7, "yesterday's run is still alive today");
    assert_eq!(streak.current(8), 0, "two days without reading breaks it");
}

#[test]
fn one_grace_day_bridges_a_single_missed_day() {
    // Day 3 is missed; the grace day keeps the streak at 7.
    let streak = observe_all(&[0, 1, 2, 4, 5, 6]);
    assert_eq!(streak.longest, 7);
    assert_eq!(streak.last_grace, Some(3));
    assert!(!streak.grace_available(6));
}

#[test]
fn a_second_miss_within_seven_days_breaks_the_streak() {
    // Grace used for day 1. Day 3 is missed again, only two days later: no grace.
    let streak = observe_all(&[0, 2, 4]);
    assert_eq!(streak.last_grace, Some(1));
    assert_eq!(streak.run, 1);
    assert_eq!(streak.longest, 3);
}

#[test]
fn grace_is_available_again_seven_days_after_use() {
    // Grace used on day 1. Day 9 is seven days later, so day 10 can be bridged with grace again.
    let streak = observe_all(&[0, 2, 9, 11]);
    assert_eq!(streak.last_grace, Some(10));
    assert_eq!(streak.run, 3);
    assert_eq!(streak.longest, 3);
}

#[test]
fn a_gap_of_two_missed_days_breaks_without_grace() {
    let streak = observe_all(&[0, 3]);
    assert_eq!(streak.run, 1);
    assert_eq!(streak.last_grace, None);
}

#[test]
fn repeated_or_earlier_days_are_ignored() {
    let streak = observe_all(&[5, 5, 4, 6]);
    assert_eq!(streak.longest, 2);
    assert_eq!(streak.last_day, Some(6));
}

#[test]
fn grace_is_reported_available_before_first_use() {
    let streak = observe_all(&[0]);
    assert!(streak.grace_available(0));
}
