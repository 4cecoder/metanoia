#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{
    Action, GlassQuality, Job, Panel, Passage, SettingsPatch, Tab, CHAPTER_READ_AFTER_MS,
};

const IDLE: Duration = Duration::from_secs(20);

fn content_dir(root: &std::path::Path) -> PathBuf {
    let dir = root.join("content");
    metanoia_db::corpus::fixture::write_fixture(&dir).unwrap();
    dir
}

struct Fixture {
    dir: tempfile::TempDir,
    paths: Paths,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths {
        content_dir: content_dir(dir.path()),
        content_db: None,
        user_db: dir.path().join("user.db"),
        settings_json: dir.path().join("settings.json"),
    };
    Fixture { dir, paths }
}

fn john3() -> Action {
    Action::Navigate {
        passage: Passage::new("eng-web", "John", 3, None),
    }
}

/// Runtime on John 3 with its chapter loaded.
fn john3_runtime(paths: &Paths) -> Runtime {
    let mut rt = Runtime::new(paths.clone()).unwrap();
    rt.dispatch(john3());
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().chapter, Job::Ready(_)));
    rt
}

fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

#[test]
fn highlight_note_bookmark_and_copy_round_trip_through_user_db() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SelectVerse { number: 16 });

    rt.dispatch(Action::HighlightVerse {
        color: Some("#ffee00".into()),
    });
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(
        rt.state()
            .annotations
            .highlights
            .get(&16)
            .map(String::as_str),
        Some("#ffee00")
    );

    rt.dispatch(Action::SaveNote {
        text: "God so loved".into(),
    });
    assert!(rt.run_until_idle(IDLE));
    let notes = rt
        .state()
        .annotations
        .notes
        .get(&16)
        .cloned()
        .unwrap_or_default();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].content, "God so loved");
    assert_eq!(notes[0].chapter, 3);

    rt.dispatch(Action::ToggleBookmark);
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().annotations.bookmarks.contains_key(&16));
    rt.dispatch(Action::ToggleBookmark);
    assert!(rt.run_until_idle(IDLE));
    assert!(!rt.state().annotations.bookmarks.contains_key(&16));

    rt.dispatch(Action::CopyVerse);
    let text = rt.take_clipboard().expect("clipboard text");
    assert!(text.starts_with("John 3:16 For God so loved"), "{text}");
    assert!(rt.take_clipboard().is_none(), "clipboard is taken once");

    rt.dispatch(Action::DeleteNote { id: notes[0].id });
    assert!(rt.run_until_idle(IDLE));
    assert!(rt
        .state()
        .annotations
        .notes
        .get(&16)
        .is_none_or(Vec::is_empty));

    rt.dispatch(Action::HighlightVerse { color: None });
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().annotations.highlights.is_empty());
    assert_eq!(rt.state().user_error, None);
}

#[test]
fn annotations_are_visible_to_a_fresh_runtime() {
    let f = fixture();
    {
        let mut rt = john3_runtime(&f.paths);
        rt.dispatch(Action::SelectVerse { number: 16 });
        rt.dispatch(Action::HighlightVerse {
            color: Some("#00ff00".into()),
        });
        rt.dispatch(Action::SaveNote {
            text: "kept".into(),
        });
        assert!(rt.run_until_idle(IDLE));
    }
    let rt = john3_runtime(&f.paths);
    assert_eq!(
        rt.state()
            .annotations
            .highlights
            .get(&16)
            .map(String::as_str),
        Some("#00ff00")
    );
    assert_eq!(rt.state().annotations.notes[&16][0].content, "kept");
}

#[test]
fn study_loads_interlinear_and_first_word_lexicon() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SwitchTab { tab: Tab::Study });
    rt.dispatch(Action::SelectVerse { number: 16 });
    assert!(rt.run_until_idle(IDLE));

    let Job::Ready(study) = rt.state().study.clone() else {
        panic!("study not ready: {:?}", rt.state().study);
    };
    assert_eq!(study.verse, 16);
    assert!(!study.words.is_empty(), "John 3:16 has interlinear words");
    assert_eq!(
        study.words[0].strongs, "G3779",
        "bare numbers get the book's prefix"
    );
    let lex = study.lexicon.clone().expect("lexicon for first word");
    assert_eq!(lex.strongs, "G3779");
    assert_eq!(study.selected_word, Some(0));

    rt.dispatch(Action::SelectWord { index: 2 });
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(study) = &rt.state().study else {
        panic!("study lost");
    };
    assert_eq!(study.selected_word, Some(2));
    assert_eq!(
        study.lexicon.as_ref().map(|l| l.strongs.as_str()),
        Some(study.words[2].strongs.as_str())
    );
}

#[test]
fn inspector_open_loads_study_for_selected_verse() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::ToggleInspector);
    rt.dispatch(Action::SelectVerse { number: 16 });
    assert!(rt.run_until_idle(IDLE));
    assert!(matches!(rt.state().study, Job::Ready(_)));
    assert!(rt.state().inspector_open);
}

#[test]
fn notes_list_is_newest_first_and_open_note_navigates() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SelectVerse { number: 16 });
    rt.dispatch(Action::SaveNote {
        text: "first".into(),
    });
    rt.dispatch(Action::SelectVerse { number: 16 });
    rt.dispatch(Action::ClearSelection);
    rt.dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "Genesis", 1, None),
    });
    assert!(rt.run_until_idle(IDLE));
    rt.dispatch(Action::SelectVerse { number: 1 });
    rt.dispatch(Action::SaveNote {
        text: "second".into(),
    });
    assert!(rt.run_until_idle(IDLE));

    rt.dispatch(Action::SwitchTab { tab: Tab::Notes });
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(notes) = rt.state().notes_list.clone() else {
        panic!("notes not ready: {:?}", rt.state().notes_list);
    };
    let contents: Vec<&str> = notes.iter().map(|n| n.content.as_str()).collect();
    assert_eq!(contents, vec!["second", "first"]);
    assert_eq!(notes[0].book, "Genesis");

    let target = notes.iter().find(|n| n.content == "first").unwrap().id;
    rt.dispatch(Action::OpenNote { id: target });
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(
        rt.state().passage,
        Passage::new("greek-bible", "John", 3, Some(16))
    );
    assert!(rt.state().selection.contains(&16));
    assert_eq!(rt.state().active_tab, Tab::Reader);
}

#[test]
fn library_lists_bookmarks_and_highlights() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SelectVerse { number: 16 });
    rt.dispatch(Action::ToggleBookmark);
    rt.dispatch(Action::HighlightVerse {
        color: Some("#abcdef".into()),
    });
    assert!(rt.run_until_idle(IDLE));

    rt.dispatch(Action::LoadLibrary);
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(data) = &rt.state().library else {
        panic!("library not ready: {:?}", rt.state().library);
    };
    assert_eq!(data.bookmarks.len(), 1);
    assert_eq!(
        (data.bookmarks[0].book.as_str(), data.bookmarks[0].verse),
        ("John", 16)
    );
    assert_eq!(data.highlights.len(), 1);
    assert_eq!(data.highlights[0].color, "#abcdef");
}

#[test]
fn tick_records_a_chapter_read_and_stats_summarise_it() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    let base = now_ms();
    rt.dispatch(Action::Tick { now_ms: base });
    rt.dispatch(Action::Tick {
        now_ms: base + CHAPTER_READ_AFTER_MS,
    });
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().reading.recorded);

    rt.dispatch(Action::LoadStats);
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(stats) = &rt.state().stats else {
        panic!("stats not ready: {:?}", rt.state().stats);
    };
    assert_eq!(stats.total_reads, 1);
    assert_eq!(stats.chapters_read, 1);
    assert_eq!(stats.books_read, 1);
    assert_eq!(stats.reads_last_7_days, 1);
    assert_eq!(stats.current_streak_days, 1);
    assert_eq!(stats.longest_streak_days, 1);
    assert_eq!(stats.most_read_books[0].book, "John");
    assert_eq!(
        (
            stats.hot_chapters[0].book.as_str(),
            stats.hot_chapters[0].chapter
        ),
        ("John", 3)
    );
    assert!(stats.first_read_ms.is_some());
}

#[test]
fn search_hit_navigates_and_selects_its_verse() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SetSearchQuery {
        query: "For God so loved".into(),
    });
    rt.dispatch(Action::SubmitSearch);
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().search_open);
    let Job::Ready(hits) = rt.state().search.clone() else {
        panic!("search not ready: {:?}", rt.state().search);
    };
    let index = hits
        .iter()
        .position(|h| h.passage.book == "John" && h.passage.verse == Some(16))
        .expect("John 3:16 is a hit");

    rt.dispatch(Action::OpenSearchHit { index });
    assert!(rt.run_until_idle(IDLE));
    assert!(rt.state().selection.contains(&16));
    assert_eq!(rt.state().passage.chapter, 3);
    assert_eq!(rt.state().active_tab, Tab::Reader);

    rt.dispatch(Action::CloseSearch);
    rt.dispatch(Action::ClearSearch);
    assert_eq!(rt.state().search, Job::Idle);
    assert!(rt.state().search_query.is_empty());
}

#[test]
fn session_restores_passage_tab_and_inspector_on_a_new_runtime() {
    let f = fixture();
    {
        let mut rt = john3_runtime(&f.paths);
        rt.dispatch(Action::SwitchTab { tab: Tab::Study });
        rt.dispatch(Action::ToggleInspector);
        rt.dispatch(Action::TogglePanel {
            panel: Panel::CrossRefs,
        });
        assert!(rt.run_until_idle(IDLE));
        assert!(f.dir.path().join("session.json").exists());
    }

    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(rt.state().passage, Passage::new("eng-web", "John", 3, None));
    assert_eq!(rt.state().active_tab, Tab::Study);
    assert!(rt.state().inspector_open);
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(verses) = &rt.state().chapter else {
        panic!("restored chapter not loaded: {:?}", rt.state().chapter);
    };
    assert!(verses.iter().any(|v| v.number == 16));
    assert!(rt.last_error().is_none());
}

#[test]
fn missing_session_starts_at_default_passage_without_loading() {
    let f = fixture();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(rt.state().passage, Passage::default());
    assert_eq!(rt.state().chapter, Job::Idle);
    assert!(rt.run_until_idle(IDLE));
    assert_eq!(rt.state().chapter, Job::Idle, "no session means no load");
}

#[test]
fn new_settings_fields_persist_across_runtimes() {
    let f = fixture();
    {
        let mut rt = Runtime::new(f.paths.clone()).unwrap();
        rt.dispatch(Action::UpdateSettings {
            patch: SettingsPatch {
                accent_color: Some("#123456".into()),
                ui_scale: Some(1.25),
                reduce_motion: Some(true),
                glass_quality: Some(GlassQuality::Static),
                primary_witness: Some("eng-lxxe".into()),
                show_verse_numbers: Some(false),
                ..Default::default()
            },
        });
    }
    let rt = Runtime::new(f.paths.clone()).unwrap();
    let s = &rt.state().settings;
    assert_eq!(s.accent_color, "#123456");
    assert!((s.ui_scale - 1.25).abs() < f32::EPSILON);
    assert!(s.reduce_motion);
    assert_eq!(s.glass_quality, GlassQuality::Static);
    assert_eq!(s.primary_witness, "eng-lxxe");
    assert!(!s.show_verse_numbers);
}

// ---------- witness model: migration, composites, parallel, study ----------

#[test]
fn nkjv_keyed_psalm_23_note_becomes_lxx_psalm_22_on_startup() {
    let f = fixture();
    {
        let db = metanoia_db::user::UserDb::open(&f.paths.user_db).unwrap();
        db.add_note("Psalms", 23, 1, "my shepherd").unwrap();
        db.set_highlight("Psalms", 23, 4, Some("gold")).unwrap();
        db.add_note("John", 3, 16, "stays").unwrap();
    }
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    assert!(rt.last_error().is_none(), "{:?}", rt.last_error());
    rt.dispatch(Action::Navigate {
        passage: Passage::new("eng-web", "Psalms", 22, None),
    });
    assert!(rt.run_until_idle(IDLE));
    let ann = &rt.state().annotations;
    assert_eq!(ann.notes[&1][0].content, "my shepherd");
    assert_eq!(ann.highlights[&4], "gold");
    assert!(rt.user_db().notes("Psalms", 23, 1).unwrap().is_empty());
    drop(rt);

    // A second start must not move the (now canonical) rows again.
    let rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(rt.user_db().notes("Psalms", 22, 1).unwrap().len(), 1);
    assert_eq!(rt.user_db().notes("John", 3, 16).unwrap().len(), 1);
}

#[test]
fn legacy_bible_db_import_maps_keys_to_canonical() {
    let mut f = fixture();
    let legacy = f.dir.path().join("bible.db");
    let c = rusqlite::Connection::open(&legacy).unwrap();
    c.execute_batch(
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, book TEXT, chapter INTEGER, verse INTEGER, content TEXT, created_at TEXT);
         INSERT INTO notes (id, book, chapter, verse, content, created_at) VALUES (1, 'Psalms', 23, 2, 'green pastures', '2024-01-01');",
    )
    .unwrap();
    drop(c);
    f.paths.content_db = Some(legacy);
    let rt = Runtime::new(f.paths.clone()).unwrap();
    assert_eq!(
        rt.user_db().notes("Psalms", 22, 2).unwrap()[0].content,
        "green pastures"
    );
}

#[test]
fn default_greek_bible_resolves_per_book_and_old_session_is_normalised() {
    let f = fixture();
    std::fs::write(
        f.dir.path().join("session.json"),
        r#"{"passage":{"version":"NKJV","book":"John","chapter":3,"verse":null},"active_tab":"reader","inspector_open":false}"#,
    )
    .unwrap();
    let mut rt = Runtime::new(f.paths.clone()).unwrap();
    assert!(rt.run_until_idle(IDLE));
    // NKJV is gone: the session falls back to the default Greek Bible.
    assert_eq!(rt.state().passage.version, "greek-bible");
    let Job::Ready(verses) = &rt.state().chapter else {
        panic!("{:?}", rt.state().chapter)
    };
    assert!(
        verses.iter().any(|v| v.text.contains("Οὕτως")),
        "NT is Greek RP"
    );

    rt.dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "Genesis", 1, None),
    });
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(verses) = &rt.state().chapter else {
        panic!("{:?}", rt.state().chapter)
    };
    // No Swete shard yet: the OT falls back to Brenton.
    assert!(verses[0].text.contains("In the beginning God made"));
}

#[test]
fn parallel_pane_loads_the_english_witness_beside_the_greek() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            primary_witness: Some("greek-bible".into()),
            parallel: Some(true),
            ..SettingsPatch::default()
        },
    });
    rt.dispatch(Action::Navigate {
        passage: Passage::new("greek-bible", "John", 3, None),
    });
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(en) = &rt.state().parallel else {
        panic!("{:?}", rt.state().parallel)
    };
    assert!(en.iter().any(|v| v.text.contains("For God so loved")));
}

#[test]
fn study_uses_rp_tokens_and_lexicon_with_cc_by_sa_attribution() {
    let f = fixture();
    let mut rt = john3_runtime(&f.paths);
    rt.dispatch(Action::SelectVerse { number: 16 });
    rt.dispatch(Action::ToggleInspector);
    assert!(rt.run_until_idle(IDLE));
    let Job::Ready(study) = &rt.state().study else {
        panic!("{:?}", rt.state().study)
    };
    assert_eq!(study.words[2].lemma, "ἀγαπάω");
    assert_eq!(study.words[2].morph, "V-AAI-3S");
    let lex = study.lexicon.as_ref().expect("lexicon of first word");
    assert_eq!(lex.license, "CC-BY-SA");
    assert!(lex.attribution.contains("Open Scriptures"));
}
