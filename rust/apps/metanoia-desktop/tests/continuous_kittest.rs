#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Continuous reading through the real `DesktopApp` over the fixture shards: appending and
//! prepending chapters, crossing a book boundary by scrolling, keeping the top verse anchored
//! when the layout changes, idling without repaints, and the hop-from-cache budget.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use metanoia_control::ControlTarget;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::control::DesktopControl;
use metanoia_desktop::views::reader::top_verse;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, GlassQuality, Job, Passage, SettingsPatch};

const WITNESS: &str = "eng-web";

fn build_app(data_dir: &Path) -> DesktopApp {
    let content: PathBuf = data_dir.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    DesktopApp::new(runtime, catalog, &egui::Context::default())
}

fn harness(data_dir: &Path) -> Harness<'static, DesktopApp> {
    harness_sized(data_dir, egui::vec2(1200.0, 700.0))
}

/// A short window, so the fixture's two-verse chapters overflow it and the reader can scroll.
fn short_harness(data_dir: &Path) -> Harness<'static, DesktopApp> {
    harness_sized(data_dir, egui::vec2(1200.0, 380.0))
}

fn harness_sized(data_dir: &Path, size: egui::Vec2) -> Harness<'static, DesktopApp> {
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        build_app(data_dir),
    );
    // Static glass: the fluid would repaint on its own and hide a reader that never idles.
    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            glass_quality: Some(GlassQuality::Static),
            ..SettingsPatch::default()
        },
    });
    h
}

/// Applies the next queued control input batch, as `raw_input_hook` does in the real window.
fn pump_input(h: &mut Harness<'_, DesktopApp>) {
    let mut raw = std::mem::take(h.input_mut());
    h.state_mut().apply_control_input(&mut raw);
    *h.input_mut() = raw;
}

/// One UI frame with runtime results and queued control input applied.
fn step(h: &mut Harness<'_, DesktopApp>) {
    h.state_mut().wait_idle(Duration::from_millis(20));
    pump_input(h);
    h.run_steps(1);
}

fn steps(h: &mut Harness<'_, DesktopApp>, n: usize) {
    for _ in 0..n {
        step(h);
    }
}

/// Frames until `done` holds, or panics.
fn until(h: &mut Harness<'_, DesktopApp>, what: &str, done: impl Fn(&DesktopApp) -> bool) {
    for _ in 0..300 {
        step(h);
        if done(h.state()) {
            return;
        }
    }
    panic!("timed out waiting for {what}");
}

fn navigate(h: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new(WITNESS, book, chapter, None),
    });
    until(h, "the chapter to load", |a| {
        let s = a.state();
        s.passage.book == book && s.passage.chapter == chapter && matches!(s.chapter, Job::Ready(_))
    });
    steps(h, 6);
}

/// A wheel scroll through the control protocol, then frames until it has been applied.
fn scroll(h: &mut Harness<'_, DesktopApp>, dy: f32) {
    let ctx = h.ctx.clone();
    DesktopControl::new(h.state_mut(), &ctx)
        .scroll(None, dy)
        .unwrap();
    steps(h, 16);
}

/// Screen y of the verse row `chapter:verse` (labelled `Verse N` in the focused chapter).
fn row_y(h: &Harness<'_, DesktopApp>, book: &str, chapter: u16, verse: u16) -> Option<f32> {
    let s = h.state().state();
    let focused = s.passage.book == book && s.passage.chapter == chapter;
    let label = if focused {
        format!("Verse {verse}")
    } else {
        format!("{book} {chapter}:{verse}")
    };
    h.state()
        .ui_nodes()
        .iter()
        .find(|n| n.label == label)
        .map(|n| n.rect.min.y)
}

#[test]
fn the_next_chapter_is_appended_and_the_window_stays_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 5);
    until(&mut h, "John 6 to be appended", |a| {
        a.state()
            .reader
            .after
            .first()
            .is_some_and(|b| b.passage.chapter == 6 && matches!(b.verses, Job::Ready(_)))
    });
    // The appended chapter is drawn as read-only rows with their own labels.
    assert!(row_y(&h, "John", 6, 1).is_some());
    for _ in 0..8 {
        scroll(&mut h, -400.0);
        let r = &h.state().state().reader;
        assert!(r.before.len() + r.after.len() < metanoia_state::MAX_WINDOW);
    }
}

#[test]
fn the_previous_chapter_is_prepended_without_a_visual_jump() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 5);
    let before = row_y(&h, "John", 5, 1).expect("verse 1 is drawn");
    h.state_mut()
        .dispatch(Action::ExtendWindow { forward: false });
    until(&mut h, "John 4 to be prepended", |a| {
        a.state()
            .reader
            .before
            .first()
            .is_some_and(|b| b.passage.chapter == 4 && matches!(b.verses, Job::Ready(_)))
    });
    steps(&mut h, 4);
    let after = row_y(&h, "John", 5, 1).expect("verse 1 is still drawn");
    assert!(
        (after - before).abs() < 1.0,
        "John 5:1 moved from {before} to {after}"
    );
}

#[test]
fn scrolling_up_at_the_top_prepends_and_keeps_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 5);
    let before = row_y(&h, "John", 5, 1).unwrap();
    scroll(&mut h, 30.0);
    until(&mut h, "John 4 to be prepended by the scroll", |a| {
        !a.state().reader.before.is_empty()
    });
    steps(&mut h, 8);
    let after = row_y(&h, "John", 5, 1).unwrap();
    // The wheel moved the view up by at most its own delta; the prepended height is not a jump.
    assert!(
        (after - before).abs() <= 31.0,
        "John 5:1 moved from {before} to {after}"
    );
}

#[test]
fn scrolling_across_a_chapter_and_a_book_boundary_follows_the_passage() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = short_harness(dir.path());
    navigate(&mut h, "John", 20);
    let mut seen = vec![h.state().state().passage.clone()];
    for _ in 0..120 {
        scroll(&mut h, -60.0);
        let p = h.state().state().passage.clone();
        if seen.last() != Some(&p) {
            seen.push(p);
        }
        if h.state().state().passage.book == "Acts" {
            break;
        }
    }
    let chapters: Vec<(String, u16)> = seen.iter().map(|p| (p.book.clone(), p.chapter)).collect();
    assert!(
        chapters.contains(&("John".to_string(), 21)),
        "crossed a chapter: {chapters:?}"
    );
    assert_eq!(h.state().state().passage.book, "Acts", "{chapters:?}");
    assert_eq!(h.state().state().passage.chapter, 1);
    // The status pill and the session follow the passage.
    let session = std::fs::read_to_string(dir.path().join("session.json")).unwrap();
    assert!(session.contains("Acts"), "{session}");
}

#[test]
fn scrolling_back_up_moves_focus_to_the_previous_chapter() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = short_harness(dir.path());
    navigate(&mut h, "John", 20);
    for _ in 0..20 {
        scroll(&mut h, -60.0);
        if h.state().state().passage.chapter == 21 {
            break;
        }
    }
    assert_eq!(h.state().state().passage.chapter, 21);
    for _ in 0..20 {
        scroll(&mut h, 60.0);
        if h.state().state().passage.chapter == 20 {
            break;
        }
    }
    assert_eq!(h.state().state().passage.chapter, 20);
}

fn anchored_after(change: SettingsPatch, parallel_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    scroll(&mut h, -700.0);
    let top = top_verse(&h.ctx).expect("a top verse is tracked");
    assert!(top.verse > 3, "the view moved down: {top:?}");
    if parallel_first {
        h.state_mut().dispatch(Action::UpdateSettings {
            patch: SettingsPatch {
                parallel_witness: Some(WITNESS.to_string()),
                ..SettingsPatch::default()
            },
        });
    }
    h.state_mut()
        .dispatch(Action::UpdateSettings { patch: change });
    steps(&mut h, 12);
    let after = top_verse(&h.ctx).expect("a top verse is tracked");
    assert_eq!(
        (after.book.as_str(), after.chapter, after.verse),
        (top.book.as_str(), top.chapter, top.verse)
    );
}

#[test]
fn toggling_parallel_keeps_the_top_verse() {
    anchored_after(
        SettingsPatch {
            parallel: Some(true),
            ..SettingsPatch::default()
        },
        true,
    );
}

#[test]
fn changing_the_font_size_keeps_the_top_verse() {
    anchored_after(
        SettingsPatch {
            english_font_size: Some(30),
            ..SettingsPatch::default()
        },
        false,
    );
}

#[test]
fn changing_the_theme_keeps_the_top_verse() {
    anchored_after(
        SettingsPatch {
            theme_mode: Some("day".to_string()),
            ..SettingsPatch::default()
        },
        false,
    );
}

#[test]
fn switching_witness_keeps_the_top_verse() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    scroll(&mut h, -700.0);
    let top = top_verse(&h.ctx).unwrap();
    // The witness picker dispatches this: the same canonical verse in the new witness.
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("grc-rp2018", &top.book, top.chapter, Some(top.verse)),
    });
    until(&mut h, "the other witness to load", |a| {
        matches!(a.state().chapter, Job::Ready(_))
    });
    steps(&mut h, 12);
    let after = top_verse(&h.ctx).unwrap();
    assert_eq!(
        (after.book.as_str(), after.chapter, after.verse),
        (top.book.as_str(), top.chapter, top.verse)
    );
}

#[test]
fn an_idle_reader_requests_no_repaint() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    // Let the window fill, the prefetch finish and the focus settle.
    steps(&mut h, 30);
    for round in 0..5 {
        step(&mut h);
        // `run` stops at the first frame that asks for no immediate repaint. The one-second
        // clock tick is a timer, not a repaint request.
        let frames = h.try_run().expect("the idle reader settles");
        assert_eq!(frames, 1, "round {round}: {:?}", h.ctx.repaint_causes());
    }
}

/// A hop to a cached chapter: reduce, cache hit, and one frame. The budget is 16 ms in a
/// release build; a debug build lays text out several times slower, so it only has to stay
/// under 60 ms there. Both numbers are printed.
#[test]
fn a_hop_from_cache_renders_within_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    navigate(&mut h, "John", 3);
    navigate(&mut h, "John", 4);
    // John 3 is cached now; a frame warms glyph and layout caches for a chapter of this size.
    let mut hops = Vec::new();
    for i in 0..6 {
        let chapter = if i % 2 == 0 { 3 } else { 4 };
        let started = Instant::now();
        h.state_mut().dispatch(Action::Navigate {
            passage: Passage::new(WITNESS, "John", chapter, None),
        });
        assert!(matches!(h.state().state().chapter, Job::Ready(_)));
        h.run_steps(1);
        hops.push(started.elapsed());
    }
    hops.sort();
    let median = hops[hops.len() / 2];
    eprintln!(
        "hop from cache (reduce + 1 frame): median {median:?}, worst {:?}, debug_assertions={}",
        hops.last().unwrap(),
        cfg!(debug_assertions)
    );
    let budget = if cfg!(debug_assertions) {
        Duration::from_millis(60)
    } else {
        Duration::from_millis(16)
    };
    assert!(median <= budget, "median hop {median:?} over {budget:?}");
}

#[test]
fn the_first_load_of_a_chapter_is_ready_within_budget() {
    // Best of a few fresh apps: other test binaries share the machine.
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let mut h = harness(dir.path());
        let started = Instant::now();
        h.state_mut().dispatch(Action::Navigate {
            passage: Passage::new(WITNESS, "John", 3, None),
        });
        h.state_mut().wait_idle(Duration::from_secs(5));
        best = best.min(started.elapsed());
        assert!(matches!(h.state().state().chapter, Job::Ready(_)));
    }
    eprintln!("first load (dispatch to Ready): {best:?}");
    assert!(best <= Duration::from_millis(50), "first load {best:?}");
}
