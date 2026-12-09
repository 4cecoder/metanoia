#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Drives the real `DesktopApp` through egui_kittest, over the tiny fixture shards.

use std::path::PathBuf;
use std::time::Duration;

use egui::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, GlassQuality, Job, Passage, Tab};

fn content_dir(root: &std::path::Path) -> PathBuf {
    let dir = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    dir
}

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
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

/// Alternates runtime completion with UI frames until the chapter is ready.
fn settle(harness: &mut Harness<'_, DesktopApp>, book: &str, chapter: u16) {
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(100));
        harness.run_steps(1);
        let state = harness.state().state();
        if state.passage.book == book
            && state.passage.chapter == chapter
            && matches!(state.chapter, Job::Ready(_))
        {
            return;
        }
    }
    let st = harness.state().state();
    panic!(
        "chapter {book} {chapter} did not load: {:?} {:?} before={:?} after={:?}",
        st.passage,
        st.chapter,
        st.reader
            .before
            .iter()
            .map(|b| (b.passage.chapter, &b.verses))
            .collect::<Vec<_>>()
            .len(),
        st.reader.after.len()
    );
}

#[test]
fn next_chapter_button_opens_john_3_and_verse_16_is_labelled() {
    let data_dir = tempfile::tempdir().unwrap();
    let app = build_app(data_dir.path());
    let mut harness = Harness::new_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    );

    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 2, None),
    });
    settle(&mut harness, "John", 2);

    harness.get_by_label("Next chapter").click();
    harness.run_steps(1);
    settle(&mut harness, "John", 3);

    let verse = harness.get_by_label("Verse 16");
    let value = verse.value().unwrap_or_default();
    assert!(
        value.contains("For God so loved"),
        "verse 16 text was {value:?}"
    );
}

fn harness_for(data_dir: &std::path::Path) -> Harness<'static, DesktopApp> {
    harness_sized(data_dir, egui::vec2(1440.0, 900.0))
}

fn harness_sized(data_dir: &std::path::Path, size: egui::Vec2) -> Harness<'static, DesktopApp> {
    let app = build_app(data_dir);
    Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    )
}

#[test]
fn every_rail_tab_switches_the_active_tab() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    // Let the initial chapter load finish so no spinner keeps the UI repainting.
    harness.run_steps(2);
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run();
    let tabs = [
        (Tab::Search, "Search"),
        (Tab::Study, "Study"),
        (Tab::Notes, "Notes"),
        (Tab::Library, "Library"),
        (Tab::Voice, "Voice"),
        (Tab::Stats, "Stats"),
        (Tab::Settings, "Settings"),
        (Tab::Reader, "Reader"),
    ];
    for (tab, label) in tabs {
        harness.get_by_role_and_label(Role::Tab, label).click();
        harness.run_steps(2);
        harness.state_mut().wait_idle(Duration::from_secs(5));
        harness.run();
        assert_eq!(
            harness.state().state().active_tab,
            tab,
            "after clicking {label}"
        );
    }
}

#[test]
fn hovering_verse_16_then_highlight_annotates_it() {
    let data_dir = tempfile::tempdir().unwrap();
    // Verse 16 sits below the first screen of John 3, so use a tall window.
    let mut harness = harness_sized(data_dir.path(), egui::vec2(1440.0, 2600.0));
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    settle(&mut harness, "John", 3);

    harness.get_by_label("Verse 16").hover();
    harness.run();
    harness.get_by_label("Highlight verse 16").click();
    harness.run();
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if harness
            .state()
            .state()
            .annotations
            .highlights
            .contains_key(&16)
        {
            break;
        }
    }
    let highlights = &harness.state().state().annotations.highlights;
    assert!(
        highlights.contains_key(&16),
        "highlights were {highlights:?}"
    );
}

#[test]
fn glass_quality_in_settings_persists_to_state_and_file() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    harness.run();
    harness.get_by_role_and_label(Role::Tab, "Settings").click();
    harness.run();
    harness.get_by_label("Appearance").click();
    harness.run();
    harness.get_by_label("Glass quality");
    harness.get_by_label("Static").click();
    harness.run();
    assert_eq!(
        harness.state().state().settings.glass_quality,
        GlassQuality::Static
    );
    // The file is written by the runtime's background writer; wait for it.
    harness.state_mut().wait_idle(Duration::from_secs(10));
    let saved = std::fs::read_to_string(data_dir.path().join("settings.json")).unwrap();
    assert!(saved.contains("\"static\""), "settings.json was {saved}");
}

#[test]
fn pickers_are_witness_book_and_parallel_with_no_nkjv_or_hebrew() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    harness.run();
    harness.get_by_label("Book");
    harness.get_by_label("Witness");
    harness.get_by_label("Parallel");
    assert!(harness.query_by_label("Version").is_none());
    assert_eq!(
        harness.state().state().passage.version,
        "greek-bible",
        "the Greek Bible is the default selection"
    );
    let nodes = harness.state().ui_nodes();
    assert!(nodes
        .iter()
        .all(|n| !n.label.contains("NKJV") && !n.label.contains("Hebrew")));
}

#[test]
fn parallel_toggle_shows_the_second_witness_beside_the_first() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_sized(data_dir.path(), egui::vec2(1440.0, 2600.0));
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle(&mut harness, "John", 3);
    harness.get_by_label("Parallel").click();
    harness.run();
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if matches!(harness.state().state().parallel, Job::Ready(_)) {
            break;
        }
    }
    assert!(harness.state().state().settings.parallel);
    harness.get_by_label("Second witness");
    harness.get_by_label("Parallel verse 16");
    let Job::Ready(en) = &harness.state().state().parallel else {
        panic!("parallel pane not ready");
    };
    assert!(en.iter().any(|v| v.text.contains("For God so loved")));
}

#[test]
fn inspector_shows_greek_interlinear_and_lexicon_attribution_for_nt() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_sized(data_dir.path(), egui::vec2(1440.0, 2600.0));
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    settle(&mut harness, "John", 3);
    harness
        .state_mut()
        .dispatch(Action::SelectVerse { number: 16 });
    harness.state_mut().dispatch(Action::ToggleInspector);
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if matches!(harness.state().state().study, Job::Ready(_)) {
            break;
        }
    }
    harness.run();
    harness.get_by_label("Word 3");
    harness.get_by_label("Lexicon attribution");
}

#[test]
fn inspector_says_greek_ot_is_coming_for_ot_books() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_sized(data_dir.path(), egui::vec2(1440.0, 2600.0));
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "Genesis", 1, None),
    });
    settle(&mut harness, "Genesis", 1);
    harness
        .state_mut()
        .dispatch(Action::SelectVerse { number: 1 });
    harness.state_mut().dispatch(Action::ToggleInspector);
    for _ in 0..200 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
        if matches!(harness.state().state().study, Job::Ready(_)) {
            break;
        }
    }
    harness.run();
    harness.get_by_label_contains("Greek OT coming (Swete)");
}

#[test]
fn compact_480x320_keeps_rail_tabs_and_top_controls_in_bounds() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_sized(data_dir.path(), egui::vec2(480.0, 320.0));
    for _ in 0..6 {
        harness.state_mut().wait_idle(Duration::from_millis(50));
        harness.run_steps(1);
    }
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 320.0));
    let expected = [
        "Reader",
        "Search",
        "Study",
        "Notes",
        "Library",
        "Voice",
        "Stats",
        "Settings",
        "Previous chapter",
        "Next chapter",
        "Toggle inspector",
    ];
    let nodes = harness.state().ui_nodes();
    let mut primary = Vec::new();
    for label in expected {
        let node = nodes
            .iter()
            .find(|n| n.label == label)
            .unwrap_or_else(|| panic!("missing `{label}` at 480x320"));
        assert!(
            window.expand(1.0).contains_rect(node.rect),
            "`{label}` {:?} is outside 480x320",
            node.rect
        );
        primary.push((label, node.rect));
    }
    for (i, (la, a)) in primary.iter().enumerate() {
        for (lb, b) in &primary[i + 1..] {
            let inter = a.intersect(*b);
            assert!(
                inter.width() <= 1.0 || inter.height() <= 1.0,
                "`{la}` {a:?} overlaps `{lb}` {b:?} at 480x320"
            );
        }
    }
}

#[test]
fn primary_witness_lacking_book_shows_not_in_witness_empty_state() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    // grc-rp2018 is NT-only and lacks Genesis.
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("grc-rp2018", "Genesis", 1, None),
    });
    settle(&mut harness, "Genesis", 1);
    match &harness.state().state().chapter {
        Job::Ready(verses) => assert!(verses.is_empty()),
        other => panic!("expected empty Ready, got {other:?}"),
    }
    harness.get_by_label("Not in Byzantine");
}

#[test]
fn voice_tab_picks_narrator_and_controls_play_pause_stop() {
    use metanoia_runtime::{AudioSink, Emitter};
    use metanoia_state::{TtsStatus, Verse};
    use std::sync::Arc;

    /// Test sink that enters Playing on verse 1 and stays there until stopped.
    struct HoldSink;
    impl AudioSink for HoldSink {
        fn synthesize(&self, verses: Vec<Verse>, _voice: String, emit: Emitter) {
            if let Some(first) = verses.first() {
                emit(Action::TtsVerseStarted {
                    number: first.number,
                });
            }
        }
    }

    let data_dir = tempfile::tempdir().unwrap();
    let content = content_dir(data_dir.path());
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.path().join("user.db"),
        settings_json: data_dir.path().join("settings.json"),
    };
    let runtime = Runtime::with_audio(paths, Arc::new(HoldSink)).unwrap();
    let catalog = Catalog::load(&content, "orthodox").unwrap();
    let app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_ui_state(
            |ui, app: &mut DesktopApp| {
                app.logic();
                app.show(ui);
            },
            app,
        );
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    });
    settle(&mut harness, "John", 3);

    // Register a cloned narrator, switch to Voice -> Narrators, and pick it.
    let wav = data_dir.path().join("scourby.wav");
    std::fs::write(&wav, b"RIFF$\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\xc0]\x00\x00\x80\xbb\x00\x00\x02\x00\x10\x00data\x00\x00\x00\x00").unwrap();
    harness
        .state_mut()
        .voices_mut()
        .register_clone("scourby", wav, None)
        .unwrap();

    harness.get_by_role_and_label(Role::Tab, "Voice").click();
    harness.run();
    harness
        .get_by_role_and_label(Role::Tab, "Narrators")
        .click();
    harness.run();
    harness.get_by_label("Scourby").click();
    harness.run();
    assert_eq!(harness.state().state().settings.selected_voice, "scourby");
    assert_eq!(harness.state().state().tts.voice, "scourby");

    // Play -> enters Playing on verse 1, then Pause -> Paused, then Stop -> Idle.
    harness.state_mut().dispatch(Action::TtsPlay);
    harness.state_mut().wait_idle(Duration::from_secs(5));
    harness.run_steps(2);
    assert_eq!(harness.state().state().tts.status, TtsStatus::Playing);
    assert_eq!(harness.state().state().tts.current_verse, Some(1));

    harness.state_mut().dispatch(Action::TtsPause);
    harness.run_steps(1);
    assert_eq!(harness.state().state().tts.status, TtsStatus::Paused);

    harness.state_mut().dispatch(Action::TtsPlay);
    harness.run_steps(1);
    assert_eq!(harness.state().state().tts.status, TtsStatus::Playing);

    // Switch back to Reader while verse 1 is speaking to verify verse-follow rendering.
    harness.get_by_role_and_label(Role::Tab, "Reader").click();
    harness.run_steps(2);
    assert_eq!(harness.state().state().tts.current_verse, Some(1));

    harness.state_mut().dispatch(Action::TtsStop);
    harness.run_steps(1);
    assert_eq!(harness.state().state().tts.status, TtsStatus::Idle);
    assert_eq!(harness.state().state().tts.current_verse, None);
}

/// Clipboard text egui was asked to copy in the last frame, if any.
fn copied_text(harness: &Harness<'_, DesktopApp>) -> Option<String> {
    harness
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
}

/// Runs frames until something is copied (or gives up).
fn wait_for_copy(harness: &mut Harness<'_, DesktopApp>) -> Option<String> {
    for _ in 0..100 {
        harness.state_mut().wait_idle(Duration::from_millis(20));
        harness.run_steps(1);
        if let Some(text) = copied_text(harness) {
            return Some(text);
        }
    }
    None
}

#[test]
fn right_click_verse_menu_copies_with_reference_and_text_only() {
    let data_dir = tempfile::tempdir().unwrap();
    let mut harness = harness_for(data_dir.path());
    harness.state_mut().dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 1, None),
    });
    settle(&mut harness, "John", 1);

    // Founder report (2026-11-29): right-clicking a verse did nothing, so there was no way to copy.
    harness.get_by_label("Verse 1").click_secondary();
    harness.run();
    harness.get_by_label("Copy verse with reference").click();
    let copied = wait_for_copy(&mut harness).expect("Copy put text on the clipboard");
    assert!(copied.starts_with("John 1:1 "), "{copied}");
    assert!(copied.contains("λόγος"), "{copied}");

    harness.get_by_label("Verse 1").click_secondary();
    harness.run();
    harness.get_by_label("Copy verse text only").click();
    let copied = wait_for_copy(&mut harness).expect("Copy text only put text on the clipboard");
    assert!(copied.starts_with("Ἐν ἀρχῇ"), "{copied}");
}
