#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use std::collections::BTreeMap;

use metanoia_state::*;
use support::*;

fn reduce_with(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

fn ready_john3() -> State {
    State {
        passage: p("John", 3, None),
        chapter: Job::Ready(verses(5)),
        ..Default::default()
    }
}

fn with_selection(mut s: State, verses: &[u16]) -> State {
    s.selection.extend(verses.iter().copied());
    s
}

fn persist_has_tab(effects: &[Effect], tab: Tab) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::PersistSession(s) if s.active_tab == tab))
}

fn study_word(strongs: &str) -> StudyWord {
    StudyWord {
        original_text: "x".into(),
        strongs: strongs.into(),
        translation: "t".into(),
        ..StudyWord::default()
    }
}

fn lexicon(strongs: &str) -> LexiconView {
    LexiconView {
        strongs: strongs.into(),
        language: "grc".into(),
        lemma: "lemma".into(),
        transliteration: "tr".into(),
        definition: "def".into(),
        usage: "use".into(),
        ..LexiconView::default()
    }
}

fn note(id: i64, book: &str, chapter: u16, verse: u16) -> NoteSummary {
    NoteSummary {
        id,
        book: book.into(),
        chapter,
        verse,
        content: "n".into(),
        created_at: "2026-01-01".into(),
    }
}

// ---------- tabs and panels ----------

#[test]
fn default_state_starts_on_reader_with_inspector_closed() {
    let s = State::default();
    assert_eq!(s.active_tab, Tab::Reader);
    assert!(!s.inspector_open);
    assert!(!s.search_open);
    assert_eq!(s.study, Job::Idle);
}

#[test]
fn switch_tab_sets_tab_and_persists_session() {
    let mut s = ready_john3();
    let effects = reduce_with(&mut s, Action::SwitchTab { tab: Tab::Settings });
    assert_eq!(s.active_tab, Tab::Settings);
    assert!(persist_has_tab(&effects, Tab::Settings));
    assert_eq!(effects.len(), 1, "settings tab loads nothing: {effects:?}");
}

#[test]
fn switch_tab_to_data_tabs_requests_their_loads() {
    let cases = [
        (Tab::Notes, Effect::LoadNotes),
        (Tab::Library, Effect::LoadLibrary),
        (Tab::Stats, Effect::LoadStats),
    ];
    for (tab, load) in cases {
        let mut s = ready_john3();
        let effects = reduce_with(&mut s, Action::SwitchTab { tab });
        assert!(effects.contains(&load), "{tab:?}: {effects:?}");
    }
    let mut s = ready_john3();
    reduce_with(&mut s, Action::SwitchTab { tab: Tab::Notes });
    assert_eq!(s.notes_list, Job::Loading);
}

#[test]
fn switch_tab_to_study_loads_study_for_first_selected_verse() {
    let mut s = with_selection(ready_john3(), &[4, 2]);
    let effects = reduce_with(&mut s, Action::SwitchTab { tab: Tab::Study });
    assert!(effects.contains(&Effect::LoadStudy {
        passage: p("John", 3, None),
        verse: 2,
    }));
    assert_eq!(s.study, Job::Loading);
}

#[test]
fn toggle_inspector_opens_and_loads_study_for_first_selected() {
    let mut s = with_selection(ready_john3(), &[3]);
    let effects = reduce_with(&mut s, Action::ToggleInspector);
    assert!(s.inspector_open);
    assert!(effects.contains(&Effect::LoadStudy {
        passage: p("John", 3, None),
        verse: 3,
    }));
    let closed = reduce_with(&mut s, Action::ToggleInspector);
    assert!(!s.inspector_open);
    assert!(closed
        .iter()
        .all(|e| !matches!(e, Effect::LoadStudy { .. })));
}

#[test]
fn toggle_inspector_without_selection_loads_nothing() {
    let mut s = ready_john3();
    let effects = reduce_with(&mut s, Action::ToggleInspector);
    assert!(s.inspector_open);
    assert!(effects
        .iter()
        .all(|e| !matches!(e, Effect::LoadStudy { .. })));
    assert_eq!(s.study, Job::Idle);
}

#[test]
fn select_verse_loads_study_only_when_study_tab_or_inspector_open() {
    let mut idle = ready_john3();
    let effects = reduce_with(&mut idle, Action::SelectVerse { number: 2 });
    assert!(effects.is_empty());

    let mut study_tab = ready_john3();
    study_tab.active_tab = Tab::Study;
    let effects = reduce_with(&mut study_tab, Action::SelectVerse { number: 2 });
    assert_eq!(
        effects,
        vec![Effect::LoadStudy {
            passage: p("John", 3, None),
            verse: 2,
        }]
    );

    let mut inspector = ready_john3();
    inspector.inspector_open = true;
    let effects = reduce_with(&mut inspector, Action::SelectVerse { number: 2 });
    assert_eq!(effects.len(), 1);
}

#[test]
fn deselecting_last_verse_resets_study() {
    let mut s = ready_john3();
    s.inspector_open = true;
    reduce_with(&mut s, Action::SelectVerse { number: 2 });
    assert!(matches!(s.study, Job::Loading));
    let effects = reduce_with(&mut s, Action::SelectVerse { number: 2 });
    assert!(effects.is_empty());
    assert_eq!(s.study, Job::Idle);
}

#[test]
fn toggle_panel_cross_refs_flips_its_slot() {
    let mut s = State::default();
    reduce_with(
        &mut s,
        Action::TogglePanel {
            panel: Panel::CrossRefs,
        },
    );
    assert!(s.panels.cross_refs);
    assert!(!s.panels.notes);
}

// ---------- verse actions ----------

#[test]
fn highlight_verse_applies_to_every_selected_verse() {
    let mut s = with_selection(ready_john3(), &[1, 2]);
    let effects = reduce_with(
        &mut s,
        Action::HighlightVerse {
            color: Some("#ffee00".into()),
        },
    );
    assert_eq!(
        effects[0],
        Effect::SetHighlight {
            passage: p("John", 3, None),
            verses: vec![1, 2],
            color: Some("#ffee00".into()),
        }
    );
    assert_eq!(effects[1], Effect::LoadAnnotations(p("John", 3, None)));
}

#[test]
fn highlight_with_no_selection_is_noop_and_none_removes() {
    let mut s = ready_john3();
    assert!(reduce_with(&mut s, Action::HighlightVerse { color: None }).is_empty());

    let mut s = with_selection(ready_john3(), &[5]);
    let effects = reduce_with(&mut s, Action::HighlightVerse { color: None });
    assert!(matches!(
        &effects[0],
        Effect::SetHighlight { color: None, .. }
    ));
}

#[test]
fn save_note_trims_text_and_targets_first_selected_verse() {
    let mut s = with_selection(ready_john3(), &[5, 2]);
    let effects = reduce_with(
        &mut s,
        Action::SaveNote {
            text: "  grace  ".into(),
        },
    );
    assert_eq!(
        effects[0],
        Effect::SaveNote {
            passage: p("John", 3, None),
            verse: 2,
            content: "grace".into(),
        }
    );
}

#[test]
fn save_note_ignores_blank_text_and_empty_selection() {
    let mut s = with_selection(ready_john3(), &[2]);
    assert!(reduce_with(&mut s, Action::SaveNote { text: "  ".into() }).is_empty());
    let mut s = ready_john3();
    assert!(reduce_with(&mut s, Action::SaveNote { text: "hi".into() }).is_empty());
}

#[test]
fn delete_note_reloads_annotations_and_active_tab_data() {
    let mut s = ready_john3();
    s.active_tab = Tab::Notes;
    let effects = reduce_with(&mut s, Action::DeleteNote { id: 9 });
    assert_eq!(effects[0], Effect::DeleteNote { id: 9 });
    assert!(effects.contains(&Effect::LoadAnnotations(p("John", 3, None))));
    assert!(effects.contains(&Effect::LoadNotes));
}

#[test]
fn toggle_bookmark_passes_existing_bookmark_id() {
    let mut s = with_selection(ready_john3(), &[3]);
    let effects = reduce_with(&mut s, Action::ToggleBookmark);
    assert!(matches!(
        &effects[0],
        Effect::ToggleBookmark {
            verse: 3,
            bookmark_id: None,
            ..
        }
    ));

    let mut bookmarks = BTreeMap::new();
    bookmarks.insert(3, 42);
    s.annotations.bookmarks = bookmarks;
    let effects = reduce_with(&mut s, Action::ToggleBookmark);
    assert!(matches!(
        &effects[0],
        Effect::ToggleBookmark {
            bookmark_id: Some(42),
            ..
        }
    ));
}

#[test]
fn copy_verse_copies_selected_verses_with_references() {
    let mut s = with_selection(ready_john3(), &[2, 1]);
    let effects = reduce_with(&mut s, Action::CopyVerse);
    assert_eq!(
        effects,
        vec![Effect::CopyToClipboard {
            text: "John 3:1 verse 1\nJohn 3:2 verse 2".into(),
        }]
    );
}

#[test]
fn copy_verse_needs_loaded_chapter_and_selection() {
    let mut s = with_selection(
        State {
            passage: p("John", 3, None),
            chapter: Job::Loading,
            ..Default::default()
        },
        &[1],
    );
    assert!(reduce_with(&mut s, Action::CopyVerse).is_empty());
    let mut s = ready_john3();
    assert!(reduce_with(&mut s, Action::CopyVerse).is_empty());
}

#[test]
fn annotations_apply_only_to_their_chapter() {
    let mut s = ready_john3();
    let mut annotations = ChapterAnnotations::default();
    annotations.highlights.insert(1, "#fff".into());
    reduce_with(
        &mut s,
        Action::AnnotationsLoaded {
            passage: p("Genesis", 1, None),
            annotations: annotations.clone(),
        },
    );
    assert!(s.annotations.highlights.is_empty());

    reduce_with(
        &mut s,
        Action::AnnotationsLoaded {
            passage: p("John", 3, None),
            annotations: annotations.clone(),
        },
    );
    assert_eq!(s.annotations, annotations);
}

#[test]
fn navigate_clears_annotations_study_and_read_clock() {
    let mut s = ready_john3();
    s.annotations.highlights.insert(1, "#fff".into());
    s.study = Job::Ready(StudyData {
        verse: 1,
        words: vec![],
        cross_refs: vec![],
        selected_word: None,
        lexicon: None,
    });
    s.reading.started_ms = Some(5);
    reduce_with(
        &mut s,
        Action::Navigate {
            passage: p("Exodus", 1, None),
        },
    );
    assert!(s.annotations.highlights.is_empty());
    assert_eq!(s.study, Job::Idle);
    assert_eq!(s.reading, ReadingClock::default());
}

#[test]
fn write_failure_is_recorded_as_user_error() {
    let mut s = ready_john3();
    reduce_with(
        &mut s,
        Action::UserDataFailed {
            error: "disk full".into(),
        },
    );
    assert_eq!(s.user_error.as_deref(), Some("disk full"));
}

// ---------- study ----------

#[test]
fn study_loaded_applies_when_verse_is_selected() {
    let mut s = with_selection(ready_john3(), &[3]);
    reduce_with(
        &mut s,
        Action::StudyLoaded {
            passage: p("John", 3, None),
            verse: 3,
            words: vec![study_word("G1722"), study_word("G2316")],
            cross_refs: vec![CrossRefView {
                to_book: "Romans".into(),
                to_chapter: 5,
                to_verse: 8,
            }],
            lexicon: Some(lexicon("G1722")),
        },
    );
    let Job::Ready(data) = &s.study else {
        panic!("study not ready: {:?}", s.study);
    };
    assert_eq!(data.verse, 3);
    assert_eq!(data.words.len(), 2);
    assert_eq!(data.selected_word, Some(0));
    assert_eq!(data.cross_refs.len(), 1);
    assert_eq!(
        data.lexicon.as_ref().map(|l| l.strongs.as_str()),
        Some("G1722")
    );
}

#[test]
fn study_loaded_for_unselected_verse_is_ignored() {
    let mut s = with_selection(ready_john3(), &[3]);
    let before = s.study.clone();
    reduce_with(
        &mut s,
        Action::StudyLoaded {
            passage: p("John", 3, None),
            verse: 4,
            words: vec![],
            cross_refs: vec![],
            lexicon: None,
        },
    );
    assert_eq!(s.study, before);
}

#[test]
fn study_failed_is_recorded_for_selected_verse() {
    let mut s = with_selection(ready_john3(), &[3]);
    reduce_with(
        &mut s,
        Action::StudyFailed {
            passage: p("John", 3, None),
            verse: 3,
            error: "boom".into(),
        },
    );
    assert_eq!(s.study, Job::Failed("boom".into()));
}

fn study_ready_with_words() -> State {
    let mut s = with_selection(ready_john3(), &[3]);
    s.study = Job::Ready(StudyData {
        verse: 3,
        words: vec![study_word("H7225"), study_word("")],
        cross_refs: vec![],
        selected_word: Some(0),
        lexicon: Some(lexicon("H7225")),
    });
    s
}

#[test]
fn select_word_requests_lexicon_for_that_words_strongs() {
    let mut s = study_ready_with_words();
    let effects = reduce_with(&mut s, Action::SelectWord { index: 0 });
    assert_eq!(
        effects,
        vec![Effect::LoadLexicon {
            strongs: "H7225".into(),
        }]
    );
    let Job::Ready(data) = &s.study else {
        panic!("study lost");
    };
    assert_eq!(data.selected_word, Some(0));
    assert!(data.lexicon.is_none(), "stale entry cleared while loading");
}

#[test]
fn select_word_without_strongs_or_out_of_range_has_no_lookup() {
    let mut s = study_ready_with_words();
    assert!(reduce_with(&mut s, Action::SelectWord { index: 1 }).is_empty());
    let Job::Ready(data) = &s.study else {
        panic!("study lost");
    };
    assert_eq!(data.selected_word, Some(1));

    let mut s = study_ready_with_words();
    assert!(reduce_with(&mut s, Action::SelectWord { index: 9 }).is_empty());
}

#[test]
fn lexicon_loaded_applies_only_to_the_selected_word() {
    let mut s = study_ready_with_words();
    reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "G999".into(),
            entry: Some(lexicon("G999")),
        },
    );
    let Job::Ready(data) = &s.study else {
        panic!("study lost");
    };
    assert_eq!(
        data.lexicon.as_ref().map(|l| l.strongs.as_str()),
        Some("H7225")
    );

    reduce_with(
        &mut s,
        Action::LexiconLoaded {
            strongs: "H7225".into(),
            entry: None,
        },
    );
    let Job::Ready(data) = &s.study else {
        panic!("study lost");
    };
    assert!(data.lexicon.is_none());
}

// ---------- notes and library ----------

#[test]
fn load_notes_then_loaded() {
    let mut s = State::default();
    assert_eq!(
        reduce_with(&mut s, Action::LoadNotes),
        vec![Effect::LoadNotes]
    );
    assert_eq!(s.notes_list, Job::Loading);
    reduce_with(
        &mut s,
        Action::NotesLoaded {
            notes: vec![note(1, "John", 3, 16)],
        },
    );
    assert_eq!(s.notes_list, Job::Ready(vec![note(1, "John", 3, 16)]));
    reduce_with(
        &mut s,
        Action::NotesFailed {
            error: "nope".into(),
        },
    );
    assert_eq!(s.notes_list, Job::Failed("nope".into()));
}

#[test]
fn open_note_navigates_to_its_verse_and_selects_it() {
    let mut s = ready_john3();
    s.notes_list = Job::Ready(vec![note(7, "Exodus", 2, 3)]);
    let effects = reduce_with(&mut s, Action::OpenNote { id: 7 });
    assert_eq!(s.passage, Passage::new("greek-bible", "Exodus", 2, Some(3)));
    assert!(s.selection.contains(&3));
    assert_eq!(s.active_tab, Tab::Reader);
    assert!(effects.contains(&Effect::LoadChapter(Passage::new(
        "greek-bible",
        "Exodus",
        2,
        Some(3)
    ))));
}

#[test]
fn open_note_unknown_id_is_noop() {
    let mut s = ready_john3();
    s.notes_list = Job::Ready(vec![note(7, "Exodus", 2, 3)]);
    assert!(reduce_with(&mut s, Action::OpenNote { id: 8 }).is_empty());
    assert_eq!(s.passage, p("John", 3, None));
}

#[test]
fn open_verse_in_same_chapter_does_not_reload() {
    let mut s = ready_john3();
    s.active_tab = Tab::Library;
    let effects = reduce_with(
        &mut s,
        Action::OpenVerse {
            passage: p("John", 3, Some(4)),
            verse: 4,
        },
    );
    assert!(effects.iter().all(|e| !matches!(e, Effect::LoadChapter(_))));
    assert_eq!(s.active_tab, Tab::Reader);
    assert!(s.selection.contains(&4));
    assert!(matches!(s.chapter, Job::Ready(_)));
}

#[test]
fn open_verse_in_another_chapter_navigates() {
    let mut s = ready_john3();
    let effects = reduce_with(
        &mut s,
        Action::OpenVerse {
            passage: p("Genesis", 1, Some(1)),
            verse: 1,
        },
    );
    assert!(effects.contains(&Effect::LoadChapter(p("Genesis", 1, Some(1)))));
    assert!(s.selection.contains(&1));
}

#[test]
fn library_load_and_failure() {
    let mut s = State::default();
    assert_eq!(
        reduce_with(&mut s, Action::LoadLibrary),
        vec![Effect::LoadLibrary]
    );
    assert_eq!(s.library, Job::Loading);
    reduce_with(
        &mut s,
        Action::LibraryLoaded {
            data: LibraryData {
                bookmarks: vec![BookmarkEntry {
                    id: 1,
                    book: "John".into(),
                    chapter: 3,
                    verse: 16,
                    note: None,
                    created_at: "t".into(),
                }],
                highlights: vec![],
            },
        },
    );
    let Job::Ready(data) = &s.library else {
        panic!("library not ready");
    };
    assert_eq!(data.bookmarks.len(), 1);
    reduce_with(&mut s, Action::LibraryFailed { error: "x".into() });
    assert_eq!(s.library, Job::Failed("x".into()));
}

// ---------- search ----------

fn hit(book: &str, chapter: u16, verse: u16) -> SearchHit {
    SearchHit {
        passage: p(book, chapter, Some(verse)),
        text: "t".into(),
    }
}

#[test]
fn submit_search_opens_results_panel() {
    let mut s = State {
        search_query: "love".into(),
        ..Default::default()
    };
    reduce_with(&mut s, Action::SubmitSearch);
    assert!(s.search_open);
}

#[test]
fn open_and_close_search_move_between_search_and_reader() {
    let mut s = ready_john3();
    reduce_with(&mut s, Action::OpenSearch);
    assert!(s.search_open);
    assert_eq!(s.active_tab, Tab::Search);
    reduce_with(&mut s, Action::CloseSearch);
    assert!(!s.search_open);
    assert_eq!(s.active_tab, Tab::Reader);
}

#[test]
fn close_search_keeps_other_tab() {
    let mut s = ready_john3();
    s.active_tab = Tab::Notes;
    reduce_with(&mut s, Action::CloseSearch);
    assert_eq!(s.active_tab, Tab::Notes);
}

#[test]
fn clear_search_resets_query_and_results() {
    let mut s = State {
        search_query: "love".into(),
        search: Job::Ready(vec![hit("John", 3, 16)]),
        search_open: true,
        ..Default::default()
    };
    reduce_with(&mut s, Action::ClearSearch);
    assert!(s.search_query.is_empty());
    assert_eq!(s.search, Job::Idle);
    assert!(!s.search_open);
}

#[test]
fn open_search_hit_navigates_and_selects_verse() {
    let mut s = State {
        search: Job::Ready(vec![hit("John", 3, 16)]),
        ..Default::default()
    };
    reduce_with(&mut s, Action::OpenSearchHit { index: 0 });
    assert_eq!(s.passage.book, "John");
    assert_eq!(s.passage.chapter, 3);
    assert!(s.selection.contains(&16));
    assert_eq!(s.active_tab, Tab::Reader);
}

#[test]
fn open_search_hit_out_of_range_is_noop() {
    let mut s = State {
        search: Job::Ready(vec![hit("John", 3, 16)]),
        ..Default::default()
    };
    assert!(reduce_with(&mut s, Action::OpenSearchHit { index: 3 }).is_empty());
}

// ---------- stats and reading clock ----------

#[test]
fn load_stats_then_loaded_and_failed() {
    let mut s = State::default();
    assert_eq!(
        reduce_with(&mut s, Action::LoadStats),
        vec![Effect::LoadStats]
    );
    assert_eq!(s.stats, Job::Loading);
    let summary = StatsSummary {
        total_reads: 3,
        ..Default::default()
    };
    reduce_with(
        &mut s,
        Action::StatsLoaded {
            summary: summary.clone(),
        },
    );
    assert_eq!(s.stats, Job::Ready(summary));
    reduce_with(&mut s, Action::StatsFailed { error: "e".into() });
    assert_eq!(s.stats, Job::Failed("e".into()));
}

#[test]
fn tick_starts_clock_then_records_chapter_after_threshold_once() {
    let mut s = ready_john3();
    assert!(reduce_with(&mut s, Action::Tick { now_ms: 1_000 }).is_empty());
    assert_eq!(s.reading.started_ms, Some(1_000));

    let early = 1_000 + CHAPTER_READ_AFTER_MS - 1;
    assert!(reduce_with(&mut s, Action::Tick { now_ms: early }).is_empty());

    let due = 1_000 + CHAPTER_READ_AFTER_MS;
    assert_eq!(
        reduce_with(&mut s, Action::Tick { now_ms: due }),
        vec![Effect::RecordChapterRead {
            passage: p("John", 3, None),
            at_ms: due,
        }]
    );
    assert!(s.reading.recorded);
    assert!(reduce_with(
        &mut s,
        Action::Tick {
            now_ms: due + 5_000
        }
    )
    .is_empty());
}

#[test]
fn tick_before_chapter_is_ready_does_nothing() {
    let mut s = State {
        passage: p("John", 3, None),
        chapter: Job::Loading,
        ..Default::default()
    };
    assert!(reduce_with(&mut s, Action::Tick { now_ms: 0 }).is_empty());
    assert_eq!(s.reading, ReadingClock::default());
}

#[test]
fn navigating_restarts_the_read_clock() {
    let mut s = ready_john3();
    reduce_with(&mut s, Action::Tick { now_ms: 0 });
    reduce_with(
        &mut s,
        Action::Tick {
            now_ms: CHAPTER_READ_AFTER_MS,
        },
    );
    assert!(s.reading.recorded);
    reduce_with(&mut s, Action::NextChapter);
    assert!(!s.reading.recorded);
    s.chapter = Job::Ready(verses(2));
    reduce_with(&mut s, Action::Tick { now_ms: 100 });
    assert_eq!(s.reading.started_ms, Some(100));
}

#[test]
fn tick_on_stats_tab_reloads_stats_after_recording() {
    let mut s = ready_john3();
    s.active_tab = Tab::Stats;
    reduce_with(&mut s, Action::Tick { now_ms: 0 });
    let effects = reduce_with(
        &mut s,
        Action::Tick {
            now_ms: CHAPTER_READ_AFTER_MS,
        },
    );
    assert_eq!(effects.len(), 2);
    assert!(matches!(effects[0], Effect::RecordChapterRead { .. }));
    assert_eq!(effects[1], Effect::LoadStats);
}

// ---------- settings ----------

#[test]
fn new_settings_have_defaults() {
    let s = Settings::default();
    assert_eq!(s.accent_color, "#22d3ee");
    assert!((s.ui_scale - 1.0).abs() < f32::EPSILON);
    assert!(!s.reduce_motion);
    assert_eq!(s.glass_quality, GlassQuality::Fluid);
    assert_eq!(s.canon, "orthodox");
    assert_eq!(s.primary_witness, "greek-bible");
    assert!(!s.parallel);
    assert_eq!(s.parallel_witness, "english-bible");
    assert!(s.show_verse_numbers);
    assert!(s.show_apocrypha && s.show_ethiopian_canon);
}

#[test]
fn update_settings_patches_new_fields_and_clamps_ui_scale() {
    let mut s = State::default();
    reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                accent_color: Some("#112233".into()),
                ui_scale: Some(3.0),
                reduce_motion: Some(true),
                glass_quality: Some(GlassQuality::Off),
                primary_witness: Some("eng-web".into()),
                show_verse_numbers: Some(false),
                ..Default::default()
            },
        },
    );
    let st = &s.settings;
    assert_eq!(st.accent_color, "#112233");
    assert!((st.ui_scale - 1.6).abs() < f32::EPSILON);
    assert!(st.reduce_motion);
    assert_eq!(st.glass_quality, GlassQuality::Off);
    assert_eq!(st.primary_witness, "eng-web");
    assert!(!st.show_verse_numbers);

    reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                ui_scale: Some(0.1),
                ..Default::default()
            },
        },
    );
    assert!((s.settings.ui_scale - 0.8).abs() < f32::EPSILON);
}

#[test]
fn glass_quality_uses_snake_case_names() {
    let json = serde_json::to_string(&GlassQuality::Static).unwrap();
    assert_eq!(json, "\"static\"");
    let back: GlassQuality = serde_json::from_str("\"fluid\"").unwrap();
    assert_eq!(back, GlassQuality::Fluid);
}

// ---------- session ----------

#[test]
fn session_captures_and_restores_passage_tab_and_inspector() {
    let mut src = ready_john3();
    src.active_tab = Tab::Study;
    src.inspector_open = true;
    let session = Session::capture(&src);

    let mut dst = State::default();
    session.restore_into(&mut dst);
    assert_eq!(dst.passage, p("John", 3, None));
    assert_eq!(dst.active_tab, Tab::Study);
    assert!(dst.inspector_open);
    assert_eq!(dst.chapter, Job::Idle, "chapter data is not restored");
}

#[test]
fn tab_and_new_actions_use_snake_case_wire_names() {
    let json = serde_json::to_value(Action::SwitchTab { tab: Tab::Study }).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"type": "switch_tab", "tab": "study"})
    );
    let json = serde_json::to_value(Action::Tick { now_ms: 5 }).unwrap();
    assert_eq!(json, serde_json::json!({"type": "tick", "now_ms": 5}));
    let json = serde_json::to_value(Effect::LoadStudy {
        passage: p("John", 3, None),
        verse: 2,
    })
    .unwrap();
    assert_eq!(json["type"], "load_study");
}

#[test]
fn every_new_action_and_effect_roundtrips_through_json() {
    let actions = vec![
        Action::SwitchTab { tab: Tab::Notes },
        Action::ToggleInspector,
        Action::HighlightVerse {
            color: Some("#fff".into()),
        },
        Action::SaveNote { text: "t".into() },
        Action::DeleteNote { id: 1 },
        Action::ToggleBookmark,
        Action::CopyVerse,
        Action::AnnotationsLoaded {
            passage: p("John", 3, None),
            annotations: ChapterAnnotations::default(),
        },
        Action::UserDataFailed { error: "e".into() },
        Action::StudyLoaded {
            passage: p("John", 3, None),
            verse: 16,
            words: vec![study_word("G1")],
            cross_refs: vec![],
            lexicon: Some(lexicon("G1")),
        },
        Action::StudyFailed {
            passage: p("John", 3, None),
            verse: 16,
            error: "e".into(),
        },
        Action::SelectWord { index: 0 },
        Action::LexiconLoaded {
            strongs: "G1".into(),
            entry: None,
        },
        Action::LoadNotes,
        Action::NotesLoaded { notes: vec![] },
        Action::NotesFailed { error: "e".into() },
        Action::OpenNote { id: 2 },
        Action::LoadLibrary,
        Action::LibraryLoaded {
            data: LibraryData::default(),
        },
        Action::LibraryFailed { error: "e".into() },
        Action::OpenVerse {
            passage: p("John", 3, Some(16)),
            verse: 16,
        },
        Action::OpenSearch,
        Action::CloseSearch,
        Action::ClearSearch,
        Action::OpenSearchHit { index: 3 },
        Action::LoadStats,
        Action::StatsLoaded {
            summary: StatsSummary::default(),
        },
        Action::StatsFailed { error: "e".into() },
        Action::Tick { now_ms: 9 },
    ];
    for action in actions {
        let json = serde_json::to_string(&action).unwrap();
        let back: Action = serde_json::from_str(&json).unwrap();
        assert_eq!(back, action, "{json}");
    }

    let effects = vec![
        Effect::LoadAnnotations(p("John", 3, None)),
        Effect::SetHighlight {
            passage: p("John", 3, None),
            verses: vec![1],
            color: None,
        },
        Effect::SaveNote {
            passage: p("John", 3, None),
            verse: 1,
            content: "c".into(),
        },
        Effect::DeleteNote { id: 1 },
        Effect::ToggleBookmark {
            passage: p("John", 3, None),
            verse: 1,
            bookmark_id: Some(4),
        },
        Effect::CopyToClipboard { text: "t".into() },
        Effect::LoadStudy {
            passage: p("John", 3, None),
            verse: 1,
        },
        Effect::LoadLexicon {
            strongs: "G1".into(),
        },
        Effect::LoadNotes,
        Effect::LoadLibrary,
        Effect::LoadStats,
        Effect::RecordChapterRead {
            passage: p("John", 3, None),
            at_ms: 1,
        },
        Effect::PersistSession(Session::default()),
    ];
    for effect in effects {
        let json = serde_json::to_string(&effect).unwrap();
        let back: Effect = serde_json::from_str(&json).unwrap();
        assert_eq!(back, effect, "{json}");
    }
}

#[test]
fn default_passage_is_the_greek_bible_and_old_sessions_still_parse() {
    assert_eq!(
        Passage::default(),
        Passage::new("greek-bible", "Genesis", 1, None)
    );
    let old: Passage =
        serde_json::from_str(r#"{"version":"NKJV","book":"John","chapter":3,"verse":null}"#)
            .unwrap();
    assert_eq!(old.version, "NKJV");
}

#[test]
fn parallel_toggle_loads_second_witness_and_follows_navigation() {
    let mut s = State {
        passage: Passage::new("greek-bible", "John", 3, None),
        ..State::default()
    };
    let fx = reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(true),
                parallel_witness: Some("eng-web".into()),
                ..Default::default()
            },
        },
    );
    let want = Passage::new("eng-web", "John", 3, None);
    assert!(fx.contains(&Effect::LoadParallel(want.clone())), "{fx:?}");
    assert_eq!(s.parallel, Job::Loading);

    reduce_with(
        &mut s,
        Action::ParallelLoaded {
            passage: want.clone(),
            verses: vec![Verse {
                number: 1,
                text: "x".into(),
            }],
        },
    );
    assert!(matches!(s.parallel, Job::Ready(_)));

    // A stale result for another chapter is ignored; navigating reloads the pane.
    let fx = reduce_with(
        &mut s,
        Action::Navigate {
            passage: Passage::new("greek-bible", "John", 4, None),
        },
    );
    assert!(fx.contains(&Effect::LoadParallel(Passage::new(
        "eng-web", "John", 4, None
    ))));
    reduce_with(
        &mut s,
        Action::ParallelLoaded {
            passage: want,
            verses: vec![],
        },
    );
    assert_eq!(s.parallel, Job::Loading);

    // Turning parallel off clears the pane and loads nothing.
    let fx = reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(false),
                ..Default::default()
            },
        },
    );
    assert!(!fx.iter().any(|e| matches!(e, Effect::LoadParallel(_))));
    assert_eq!(s.parallel, Job::Idle);
}

#[test]
fn parallel_witness_without_the_book_settles_as_empty_ready() {
    let mut s = State {
        passage: Passage::new("eng-web", "Jonah", 4, None),
        ..State::default()
    };
    reduce_with(
        &mut s,
        Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(true),
                parallel_witness: Some("grc-rp2018".into()),
                ..Default::default()
            },
        },
    );
    assert_eq!(s.parallel, Job::Loading);
    reduce_with(
        &mut s,
        Action::ParallelLoaded {
            passage: Passage::new("grc-rp2018", "Jonah", 4, None),
            verses: vec![],
        },
    );
    // Absence is a settled, empty pane, never a failure.
    assert_eq!(s.parallel, Job::Ready(vec![]));
}
