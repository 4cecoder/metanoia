#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::dev;
use metanoia_sync::{Hlc, HybridClock};
use proptest::prelude::*;

#[test]
fn tick_is_strictly_monotonic_even_when_wall_clock_stalls_or_rewinds() {
    let mut clock = HybridClock::new(dev("a"));
    let walls = [100, 100, 100, 50, 0, 101, 101, 99];
    let mut prev: Option<Hlc> = None;
    for w in walls {
        let h = clock.tick(w);
        if let Some(p) = &prev {
            assert!(h > *p, "{h:?} must exceed {p:?}");
        }
        prev = Some(h);
    }
}

#[test]
fn same_millisecond_uses_logical_counter() {
    let mut clock = HybridClock::new(dev("a"));
    let a = clock.tick(1_000);
    let b = clock.tick(1_000);
    assert_eq!(a.ms, 1_000);
    assert_eq!(b.ms, 1_000);
    assert_eq!(a.counter + 1, b.counter);
}

#[test]
fn device_id_breaks_ties_in_total_order() {
    let mut a = HybridClock::new(dev("alpha"));
    let mut b = HybridClock::new(dev("beta"));
    let ha = a.tick(500);
    let hb = b.tick(500);
    assert_eq!((ha.ms, ha.counter), (hb.ms, hb.counter));
    assert!(ha < hb, "alpha < beta on identical (ms, counter)");
    assert_ne!(ha, hb);
}

#[test]
fn ordering_is_ms_then_counter_then_device() {
    let h = |ms, counter, d: &str| Hlc {
        ms,
        counter,
        device: dev(d),
    };
    assert!(h(1, 9, "z") < h(2, 0, "a"));
    assert!(h(2, 0, "z") > h(2, 0, "a"));
    assert!(h(2, 1, "a") > h(2, 0, "z"));
}

#[test]
fn recv_orders_after_remote_even_when_remote_clock_is_ahead() {
    let mut phone = HybridClock::new(dev("phone"));
    let mut mac = HybridClock::new(dev("mac"));
    // Mac clock is one hour ahead of the phone's wall clock.
    let far_ahead = mac.tick(3_600_000);
    let received = phone.recv(&far_ahead, 1_000);
    assert!(received > far_ahead);
    // A later local event on the phone, with its own wall clock still behind,
    // must still order after what it has seen.
    let later = phone.tick(1_500);
    assert!(later > far_ahead, "causally later op must order later");
}

#[test]
fn clock_does_not_go_backwards_when_wall_clock_rewinds() {
    let mut clock = HybridClock::new(dev("a"));
    let fast = clock.tick(10_000);
    // Wall clock steps back by six seconds (NTP correction). Stamps keep rising
    // and stay at the last physical time seen.
    let after = clock.tick(4_000);
    assert!(after > fast);
    assert_eq!(after.ms, 10_000);
    assert_eq!(after.counter, fast.counter + 1);
}

#[test]
fn recv_from_peer_with_equal_ms_takes_larger_counter() {
    let mut local = HybridClock::new(dev("a"));
    local.tick(42);
    let remote = Hlc {
        ms: 42,
        counter: 7,
        device: dev("b"),
    };
    let merged = local.recv(&remote, 42);
    assert_eq!(merged.ms, 42);
    assert_eq!(merged.counter, 8);
    assert!(merged > remote);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Random interleavings of local ticks and remote receives, with arbitrary
    /// wall clocks (including skew and rewinds), keep the clock strictly
    /// monotonic and ordered after every remote stamp it has merged.
    #[test]
    fn clock_is_monotonic_and_causal_under_random_skew(
        steps in prop::collection::vec((any::<bool>(), 0u64..5_000, 0u64..10_000_000, 0u32..100), 1..200)
    ) {
        let mut clock = HybridClock::new(dev("self"));
        let mut last = clock.current();
        for (is_recv, wall, remote_ms, remote_counter) in steps {
            let out = if is_recv {
                let remote = Hlc { ms: remote_ms, counter: remote_counter, device: dev("peer") };
                let out = clock.recv(&remote, wall);
                prop_assert!(out > remote);
                out
            } else {
                clock.tick(wall)
            };
            prop_assert!(out > last, "{:?} not after {:?}", out, last);
            last = out;
        }
    }
}
