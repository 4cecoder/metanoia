//! Delta debugging (ddmin) over a failing step sequence. Each candidate costs a
//! full app run in the driver, so the search is bounded by `max_tries`.

/// Returns a smaller sequence that still makes `fails` return true.
///
/// `fails` is called on candidates only (the input is assumed to fail). It is
/// called at most `max_tries` times. The result is 1-minimal with respect to
/// single-element removal when the budget allows, otherwise the smallest failing
/// sequence found so far.
pub fn shrink<T: Clone>(
    input: Vec<T>,
    mut fails: impl FnMut(&[T]) -> bool,
    max_tries: usize,
) -> Vec<T> {
    let mut current = input;
    let mut tries = 0usize;
    let mut granularity = 2usize;
    while current.len() >= 2 && tries < max_tries {
        let chunk = current.len().div_ceil(granularity);
        let mut reduced = false;
        let mut start = 0usize;
        while start < current.len() && tries < max_tries {
            let end = (start + chunk).min(current.len());
            let candidate: Vec<T> = current[..start]
                .iter()
                .chain(current[end..].iter())
                .cloned()
                .collect();
            tries += 1;
            if !candidate.is_empty() && fails(&candidate) {
                current = candidate;
                granularity = granularity.saturating_sub(1).max(2);
                reduced = true;
                break;
            }
            start = end;
        }
        if !reduced {
            if granularity >= current.len() {
                break;
            }
            granularity = (granularity * 2).min(current.len());
        }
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
