#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end kittest verification of the core desktop use cases (docs/USE_CASES.md:
//! U1, U2, U3, U4, U7, U8, U9, U11) against the fixture shards.

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::app::next_tick_delay;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, GlassQuality, Job, Passage, SettingsPatch, Tab};

fn content_dir(root: &Path) -> PathBuf {
    let dir = root.join("content");
    if !dir.join("core.db").is_file() {
        metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    }
    dir
}

fn build_app(data_dir: &Path) -> DesktopApp {
    let content = content_dir(data_dir);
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

fn harness_sized(data_dir: &Path, size: egui::Vec2) -> Harness<'static, DesktopApp> {
    let app = build_app(data_dir);
    Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    )
}

fn settle_chapter(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        let state = harness.state().state();
        if state.passage.book == book
            && state.passage.chapter == chapter
            && matches!(state.chapter, Job::Ready(_))
        {
            return;
        }
    }
    panic!(
        "chapter {book} {chapter} did not load: {:?}",
        harness.state().state().passage
    );
}

fn wait_until(harness: &mut Harness<'_, DesktopApp>, pred: impl Fn(&DesktopApp) -> bool) {
    // Generous for shared CI runners (U3 timed out at 200 x 50 ms on ubuntu-latest).
    for _ in 0..600 {
        harness.state_mut().wait_idle(Duration::from_millis(100));
        harness.run_steps(1);
        if pred(harness.state()) {
            return;
        }
    }
    panic!("condition did not settle within 600 steps");
}

#[test]
fn u1_morning_reading_navigates_and_advances_chapter() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle_chapter(&mut h, "John", 3);
    assert_eq!(h.state().state().passage.version, "greek-bible");

    h.get_by_label("Next chapter").click();
    h.run_steps(1);
    settle_chapter(&mut h, "John", 4);
    assert_eq!(h.state().state().passage.chapter, 4);
}

#[test]
fn u2_search_finds_verse_and_opens_it() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "Genesis", 1, None),
    });
    settle_chapter(&mut h, "Genesis", 1);

    h.get_by_role_and_label(Role::Tab, "Search").click();
    h.run_steps(2);
    assert_eq!(h.state().state().active_tab, Tab::Search);

    h.state_mut().dispatch(Action::SetSearchQuery {
        query: "love".into(),
    });
    h.state_mut().dispatch(Action::SubmitSearch);
    wait_until(&mut h, |app| matches!(app.state().search, Job::Ready(_)));

    let Job::Ready(hits) = &h.state().state().search else {
        panic!("search not ready");
    };
    assert!(!hits.is_empty(), "expected search hits for 'love'");

    h.state_mut().dispatch(Action::OpenSearchHit { index: 0 });
    wait_until(&mut h, |app| {
        app.state().active_tab == Tab::Reader && matches!(app.state().chapter, Job::Ready(_))
    });
}

#[test]
fn u3_markup_highlight_note_bookmark_persist_and_show_in_tabs() {
    let data_dir = tempfile::tempdir().unwrap();
    {
        let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
        h.state_mut().dispatch(Action::Navigate {
            passage: Passage::new("eng-web", "John", 3, None),
        });
        settle_chapter(&mut h, "John", 3);

        h.state_mut().dispatch(Action::SelectVerse { number: 16 });
        h.state_mut().dispatch(Action::HighlightVerse {
            color: Some("gold".into()),
        });
        h.state_mut().dispatch(Action::SaveNote {
            text: "for Sunday".into(),
        });
        h.state_mut().dispatch(Action::ToggleBookmark);

        wait_until(&mut h, |app| {
            let a = &app.state().annotations;
            a.highlights.contains_key(&16)
                && a.notes.contains_key(&16)
                && a.bookmarks.contains_key(&16)
        });

        h.get_by_role_and_label(Role::Tab, "Notes").click();
        wait_until(
            &mut h,
            |app| matches!(&app.state().notes_list, Job::Ready(list) if list.iter().any(|n| n.content == "for Sunday")),
        );

        h.get_by_role_and_label(Role::Tab, "Library").click();
        wait_until(
            &mut h,
            |app| matches!(&app.state().library, Job::Ready(lib) if !lib.highlights.is_empty() && !lib.bookmarks.is_empty()),
        );
    }

    // Reopen app against the same user.db and verify persistence.
    let mut h2 = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h2.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    settle_chapter(&mut h2, "John", 3);
    wait_until(&mut h2, |app| {
        let a = &app.state().annotations;
        a.highlights.get(&16).map(String::as_str) == Some("gold")
            && a.notes
                .get(&16)
                .is_some_and(|v| v.iter().any(|n| n.content == "for Sunday"))
            && a.bookmarks.contains_key(&16)
    });
}

#[test]
fn u4_word_study_shows_interlinear_and_lexicon() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle_chapter(&mut h, "John", 3);

    h.state_mut().dispatch(Action::SelectVerse { number: 16 });
    h.get_by_role_and_label(Role::Tab, "Study").click();
    wait_until(
        &mut h,
        |app| matches!(&app.state().study, Job::Ready(d) if !d.words.is_empty()),
    );

    h.state_mut().dispatch(Action::SelectWord { index: 2 });
    wait_until(
        &mut h,
        |app| matches!(&app.state().study, Job::Ready(d) if d.lexicon.is_some()),
    );
}

#[test]
fn u7_septuagint_comparison_switches_witnesses_and_parallel() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));

    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-lxxe", "Genesis", 1, None),
    });
    settle_chapter(&mut h, "Genesis", 1);
    assert_eq!(h.state().state().passage.version, "eng-lxxe");

    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "Genesis", 1, None),
    });
    settle_chapter(&mut h, "Genesis", 1);
    assert_eq!(h.state().state().passage.version, "eng-web");

    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-lxxe", "Psalms", 22, None),
    });
    settle_chapter(&mut h, "Psalms", 22);
    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            parallel: Some(true),
            parallel_witness: Some("eng-web".into()),
            ..Default::default()
        },
    });
    wait_until(&mut h, |app| matches!(app.state().parallel, Job::Ready(_)));
    assert!(h.state().state().settings.parallel);
}

#[test]
fn u8_reading_stats_30s_rule_and_zero_idle_repaint() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    settle_chapter(&mut h, "John", 3);

    // Before 30s elapsed, a tick repaint is scheduled.
    let start = h.state().state().reading.started_ms.unwrap_or_else(|| {
        h.state_mut().dispatch(Action::Tick { now_ms: 1_000_000 });
        1_000_000
    });
    assert!(!h.state().state().reading.recorded);
    assert!(next_tick_delay(h.state().state(), start + 5_000).is_some());

    // After 30s elapsed, chapter read is recorded and idle repaint delay becomes None.
    h.state_mut().dispatch(Action::Tick {
        now_ms: start + 35_000,
    });
    assert!(h.state().state().reading.recorded);
    assert_eq!(next_tick_delay(h.state().state(), start + 35_000), None);

    h.get_by_role_and_label(Role::Tab, "Stats").click();
    wait_until(&mut h, |app| matches!(app.state().stats, Job::Ready(_)));
}

#[test]
fn u9_settings_day_theme_font_reduce_motion_static_glass_persist() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(1280.0, 900.0));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Tab, "Settings").click();
    h.run_steps(2);

    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            theme_mode: Some("day".into()),
            english_font_size: Some(24),
            reduce_motion: Some(true),
            glass_quality: Some(GlassQuality::Static),
            ..Default::default()
        },
    });
    h.run_steps(2);
    h.state_mut().wait_idle(Duration::from_secs(5));

    let s = &h.state().state().settings;
    assert_eq!(s.theme_mode, "day");
    assert_eq!(s.english_font_size, 24);
    assert!(s.reduce_motion);
    assert_eq!(s.glass_quality, GlassQuality::Static);

    let saved = std::fs::read_to_string(data_dir.path().join("settings.json")).unwrap();
    assert!(saved.contains("\"day\""));
    assert!(saved.contains("\"static\""));
    assert!(saved.contains("\"reduce_motion\": true"));
}

#[test]
fn u11_survive_abuse_rapid_nav_unicode_search_and_compact_resize() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(data_dir.path(), egui::vec2(480.0, 320.0));
    for (witness, book, ch) in [
        ("greek-bible", "John", 3),
        ("eng-lxxe", "Genesis", 1),
        ("eng-web", "Psalms", 22),
    ] {
        h.state_mut().dispatch(Action::Navigate {
            passage: Passage::new(witness, book, ch, None),
        });
        h.run_steps(1);
    }
    settle_chapter(&mut h, "Psalms", 22);

    h.state_mut().dispatch(Action::SetSearchQuery {
        query: String::new(),
    });
    h.state_mut().dispatch(Action::SubmitSearch);
    h.run_steps(1);

    h.state_mut().dispatch(Action::SetSearchQuery {
        query: "λόγος θεοῦ".into(),
    });
    h.state_mut().dispatch(Action::SubmitSearch);
    wait_until(&mut h, |app| matches!(app.state().search, Job::Ready(_)));
}
