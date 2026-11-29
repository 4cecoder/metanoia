//! Delta debugging (ddmin) over a failing step sequence. Each candidate costs a
//! full app run in the driver, so the search is bounded by `max_tries`.

/// Try budget for a failing sequence of `len` steps: steps are cheap (an episode replay
/// is a few seconds), so longer sequences get more tries, between `base` and `MAX_TRIES`.
pub fn tries_for(len: usize, base: usize) -> usize {
    base.max(len.saturating_mul(3)).min(MAX_TRIES)
}

/// Upper bound of [`tries_for`].
pub const MAX_TRIES: usize = 400;

/// Returns a smaller sequence that still makes `fails` return true.
///
/// Delta debugging over chunk sizes: remove chunks of `len/2`, `len/4`, ... down to single
/// steps, restarting from the top after any success so earlier removals can enable new
/// ones, until a full pass at chunk size 1 removes nothing (1-minimal). `fails` is called
/// on candidates only (the input is assumed to fail), at most `max_tries` times; when the
/// budget runs out the smallest failing sequence found so far is returned.
pub fn shrink<T: Clone>(
    input: Vec<T>,
    mut fails: impl FnMut(&[T]) -> bool,
    max_tries: usize,
) -> Vec<T> {
    let mut current = input;
    let mut tries = 0usize;
    let mut chunk = (current.len() / 2).max(1);
    loop {
        let mut removed = false;
        let mut start = 0usize;
        while start < current.len() && tries < max_tries {
            let end = (start + chunk).min(current.len());
            if end - start == current.len() {
                // Removing everything is never a candidate.
                break;
            }
            let candidate: Vec<T> = current[..start]
                .iter()
                .chain(current[end..].iter())
                .cloned()
                .collect();
            tries += 1;
            if fails(&candidate) {
                // Keep `start`: the next chunk slid into this position.
                current = candidate;
                removed = true;
            } else {
                start = end;
            }
        }
        if tries >= max_tries || current.len() <= 1 {
            break;
        }
        if removed {
            // Something shrank: retry from the largest useful chunk.
            chunk = chunk.min((current.len() / 2).max(1));
            continue;
        }
        if chunk == 1 {
            break;
        }
        chunk = (chunk / 2).max(1);
    }
    current
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_two_culprits_in_a_long_sequence() {
        let input: Vec<u32> = (0..200).collect();
        // Fails only when both 17 and 143 are present.
        let fails = |s: &[u32]| s.contains(&17) && s.contains(&143);
        let out = shrink(input, fails, 2000);
        assert_eq!(out, vec![17, 143]);
    }

    #[test]
    fn scattered_culprits_shrink_to_exactly_the_culprits() {
        let input: Vec<u32> = (0..300).collect();
        let culprits = [3u32, 120, 121, 299];
        let fails = |s: &[u32]| culprits.iter().all(|c| s.contains(c));
        let out = shrink(input, fails, 400);
        assert_eq!(out, culprits.to_vec());
    }

    #[test]
    fn result_is_one_minimal() {
        // Fails when the sum of the kept steps is at least 100: any further removal of a
        // non-trivial element would break it.
        let fails = |s: &[u32]| s.iter().sum::<u32>() >= 100;
        let out = shrink((1..=30).collect(), fails, 1000);
        assert!(out.iter().sum::<u32>() >= 100);
        for i in 0..out.len() {
            let mut smaller = out.clone();
            smaller.remove(i);
            assert!(smaller.iter().sum::<u32>() < 100, "{out:?} not 1-minimal");
        }
    }

    #[test]
    fn cheap_steps_get_more_tries() {
        assert_eq!(tries_for(10, 24), 30);
        assert_eq!(tries_for(2, 24), 24);
        assert_eq!(tries_for(5000, 24), MAX_TRIES);
    }

    #[test]
    fn respects_the_try_budget() {
        let mut calls = 0usize;
        let input: Vec<u32> = (0..100).collect();
        let out = shrink(
            input,
            |s| {
                calls += 1;
                s.contains(&50)
            },
            5,
        );
        assert!(calls <= 5, "calls {calls}");
        assert!(out.contains(&50));
    }

    #[test]
    fn single_failing_element_is_already_minimal() {
        let out = shrink(vec![1u32, 2, 3], |s| s.contains(&2), 100);
        assert_eq!(out, vec![2]);
    }

    #[test]
    fn never_returns_an_empty_sequence() {
        let out = shrink(vec![1u32, 2, 3, 4], |_| true, 100);
        assert!(!out.is_empty());
    }
}
