#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Chapter cache and idle prefetch, over the fixture shards.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use metanoia_runtime::{Paths, Runtime, CHAPTER_CACHE_CAPACITY};
use metanoia_state::{Action, Job, Passage, SettingsPatch};

const IDLE: Duration = Duration::from_secs(20);

fn runtime(root: &std::path::Path) -> Runtime {
    let dir: PathBuf = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    Runtime::new(Paths {
        content_dir: dir,
        content_db: None,
        user_db: root.join("user.db"),
        settings_json: root.join("settings.json"),
    })
    .unwrap()
}

fn nav(book: &str, chapter: u16) -> Action {
    Action::Navigate {
        passage: Passage::new("eng-web", book, chapter, None),
    }
}

fn ready(rt: &Runtime) -> bool {
    matches!(rt.state().chapter, Job::Ready(_))
}

#[test]
fn prefetch_warms_the_neighbours_and_hops_are_served_synchronously() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(dir.path());
    rt.dispatch(nav("John", 3));
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::PrefetchNeighbours);
    assert!(rt.run_until_idle(IDLE));
    // John 4 and 5 ahead, 2 and 1 behind, plus John 3 itself.
    assert!(rt.cache_stats().chapters >= 5, "{:?}", rt.cache_stats());

    let before = rt.cache_stats();
    rt.dispatch(Action::NextChapter);
    // No polling and no waiting: the cache answered inside `dispatch`.
    assert!(ready(&rt), "hop from cache was not synchronous");
    assert_eq!(rt.state().passage.chapter, 4);
    assert_eq!(rt.cache_stats().hits, before.hits + 1);
}

#[test]
fn cache_holds_twelve_chapters_per_witness() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(dir.path());
    for ch in 1..=20 {
        rt.dispatch(nav("John", ch));
        assert!(rt.run_until_idle(IDLE));
    }
    assert_eq!(rt.cache_stats().chapters, CHAPTER_CACHE_CAPACITY);
    // The oldest chapter was evicted, the newest is still there.
    let before = rt.cache_stats();
    rt.dispatch(nav("John", 20));
    assert_eq!(rt.cache_stats().hits, before.hits + 1);
    rt.dispatch(nav("John", 1));
    assert!(!ready(&rt), "evicted chapter must load asynchronously");
    assert!(rt.run_until_idle(IDLE));
    assert!(ready(&rt));
}

#[test]
fn parallel_witness_has_its_own_cache_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(dir.path());
    rt.dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            parallel: Some(true),
            parallel_witness: Some("eng-web".into()),
            primary_witness: Some("grc-rp2018".into()),
            ..SettingsPatch::default()
        },
    });
    rt.dispatch(Action::Navigate {
        passage: Passage::new("grc-rp2018", "John", 3, None),
    });
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().parallel, Job::Ready(_)));
    assert!(rt.cache_stats().chapters >= 2);
    rt.dispatch(Action::PrefetchNeighbours);
    assert!(rt.run_until_idle(IDLE));
    // The neighbours that have text, in both witnesses (the RP fixture lacks some chapters).
    assert!(rt.cache_stats().chapters >= 6, "{:?}", rt.cache_stats());
}

#[test]
fn extension_served_from_cache_fills_the_window_inside_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(dir.path());
    rt.dispatch(nav("John", 3));
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::PrefetchNeighbours);
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::ExtendWindow { forward: true });
    assert!(matches!(rt.state().reader.after[0].verses, Job::Ready(_)));
    rt.dispatch(Action::ExtendWindow { forward: false });
    assert!(matches!(rt.state().reader.before[0].verses, Job::Ready(_)));
}

/// Timing budgets of the plan: first load <= 50 ms, a hop from the cache <= 16 ms for the
/// state reduce plus effect execution (the frame render is measured in the desktop kittests).
#[test]
fn first_load_and_cached_hop_meet_their_budgets() {
    // Best of a few fresh runtimes: other test binaries share the machine.
    let mut first = Duration::MAX;
    let mut hop = Duration::MAX;
    for _ in 0..5 {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = runtime(dir.path());
        let started = Instant::now();
        rt.dispatch(nav("John", 3));
        assert!(rt.run_until_idle(IDLE));
        first = first.min(started.elapsed());
        assert!(ready(&rt));
        for _ in 0..3 {
            let started = Instant::now();
            rt.dispatch(nav("John", 3));
            hop = hop.min(started.elapsed());
            assert!(ready(&rt));
        }
    }
    eprintln!("runtime timing: first load {first:?}, cached hop {hop:?}");
    assert!(first <= Duration::from_millis(50), "first load {first:?}");
    assert!(hop <= Duration::from_millis(16), "cached hop {hop:?}");
}
