//! Seeded generator of adversarial step sequences for `mh qa`.
//!
//! A sequence is a list of [`QaStep`]s. Every dispatched action is schema-valid
//! (it deserializes into `metanoia_state::Action`, see the tests). Only user
//! intents are generated; effect results (`ChapterLoaded`, `SearchLoaded`, ...)
//! would fake engine output, so they are left out on purpose.

use std::collections::BTreeMap;
use std::path::Path;

use metanoia_state::Action;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::rng::Rng;
use super::sqlite;

/// One step of a QA sequence. Serialized with an `op` tag into the report JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum QaStep {
    Click {
        label: String,
    },
    Type {
        label: String,
        text: String,
    },
    Key {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    Scroll {
        #[serde(default)]
        label: Option<String>,
        dy: f32,
    },
    Dispatch {
        action: Value,
    },
    Resize {
        w: u32,
        h: u32,
    },
    Pause {
        ms: u64,
    },
    /// Kill -9 the app and relaunch it on the same data dir. With `await_marker`, the
    /// generator first waits (bounded) for a note with that text to show up in state,
    /// so the write counts as acknowledged. Without it, the kill lands mid-write.
    Kill {
        #[serde(default)]
        await_marker: Option<String>,
    },
}

/// Book and chapter facts read from the content shards, used to make valid passages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Corpus {
    /// Union over witnesses: book -> highest chapter.
    pub union: BTreeMap<String, u16>,
    /// witness id -> (book -> highest chapter).
    pub witnesses: BTreeMap<String, BTreeMap<String, u16>>,
}

impl Corpus {
    /// Reads every `witness-*.db` shard in `content_dir`.
    pub fn load(content_dir: &Path) -> Result<Self, String> {
        let mut corpus = Self::default();
        let entries = std::fs::read_dir(content_dir)
            .map_err(|e| format!("cannot read {}: {e}", content_dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(id) = name
                .strip_prefix("witness-")
                .and_then(|s| s.strip_suffix(".db"))
            else {
                continue;
            };
            let rows = sqlite::query(&path, "SELECT work, MAX(chapter) FROM texts GROUP BY work")?;
            let mut books = BTreeMap::new();
            for line in rows.lines() {
                let Some((book, chapter)) = line.split_once('|') else {
                    continue;
                };
                let Ok(chapter) = chapter.parse::<u16>() else {
                    continue;
                };
                books.insert(book.to_string(), chapter);
                let best = corpus.union.entry(book.to_string()).or_insert(0);
                *best = (*best).max(chapter);
            }
            corpus.witnesses.insert(id.to_string(), books);
        }
        if corpus.union.is_empty() {
            return Err(format!(
                "no witness-*.db shards with texts in {}",
                content_dir.display()
            ));
        }
        Ok(corpus)
    }

    /// Small built-in corpus for tests that do not touch the shards.
    pub fn fixture() -> Self {
        let union: BTreeMap<String, u16> = [("Genesis", 50u16), ("John", 21), ("Psalms", 150)]
            .iter()
            .map(|(b, c)| ((*b).to_string(), *c))
            .collect();
        let witnesses = [("eng-web", union.clone()), ("grc-rp2018", union.clone())]
            .into_iter()
            .map(|(id, books)| (id.to_string(), books))
            .collect();
        Self { union, witnesses }
    }

    pub fn witness_ids(&self) -> Vec<String> {
        self.witnesses.keys().cloned().collect()
    }
}

/// Tab labels in rail order (the control labels the app registers).
pub const TAB_LABELS: [&str; 8] = [
    "Reader", "Search", "Study", "Notes", "Library", "Voice", "Stats", "Settings",
];

/// Tab ids as the state serializes them (`active_tab`).
const TAB_IDS: [&str; 8] = [
    "reader", "search", "study", "notes", "library", "voice", "stats", "settings",
];

const PANELS: [&str; 4] = ["interlinear", "lexicon", "notes", "cross_refs"];
const GLASS: [&str; 3] = ["off", "static", "fluid"];

/// Search strings that stress the query path: empty, huge, unicode, RTL, polytonic
/// Greek, emoji, and FTS or SQL syntax.
pub const ADVERSARIAL_QUERIES: &[&str] = &[
    "",
    " ",
    "\"",
    "\"unterminated",
    "*",
    "john*",
    "NEAR(",
    "NEAR(john love, 3)",
    "OR",
    "AND OR NOT",
    "'; DROP TABLE notes; --",
    "%_\\",
    "\u{0000}",
    "שלום עולם",
    "ἐν ἀρχῇ ἦν ὁ λόγος",
    "🙂🙏🏽👩‍👩‍👧",
    "a\u{0301}\u{0301}\u{0301}\u{0301}",
    "john:love",
    "(((",
    ")))",
];

/// Quick-jump garbage (the "Go to" field).
const QUICK_JUMP: &[&str] = &[
    "",
    "99999:99999",
    "-1",
    "Gen 0:0",
    "jn 3:16-",
    "🙂",
    "::::",
    "1 2 3 4 5 6",
    "ΓΕΝΕΣΙΣ 1",
];

/// Note and highlight texts, including the 5k and unicode cases.
fn long_text(rng: &mut Rng, len: usize) -> String {
    const POOL: &[char] = &['a', 'β', 'ש', '🙂', ' ', '\u{0301}', 'ἐ', 'x'];
    (0..len).map(|_| *rng.pick(POOL)).collect()
}

fn adversarial_text(rng: &mut Rng) -> String {
    match rng.below(7) {
        0 => String::new(),
        1 => "   \n\t  ".to_string(),
        2 => long_text(rng, 5000),
        3 => "ἐν ἀρχῇ ἦν ὁ λόγος · 𝔘𝔫𝔦𝔠𝔬𝔡𝔢 🙂 שלום".to_string(),
        4 => "<script>alert(1)</script>".to_string(),
        5 => "\u{202E}RTL override\u{202C} zero\u{200B}width".to_string(),
        _ => long_text(rng, 40),
    }
}

/// Random chapter in `book`, drawn from the corpus.
fn random_passage(rng: &mut Rng, corpus: &Corpus) -> Value {
    let version = if corpus.witnesses.is_empty() || rng.chance(30) {
        "greek-bible".to_string()
    } else {
        rng.pick(&corpus.witness_ids()).clone()
    };
    // A witness passage only names books that witness carries; the composite uses the union.
    let books_map = corpus.witnesses.get(&version).unwrap_or(&corpus.union);
    let books: Vec<(&String, &u16)> = books_map.iter().collect();
    let (book, max) = if books.is_empty() {
        (String::from("Genesis"), 1u16)
    } else {
        let (b, c) = books[rng.below(books.len())];
        (b.clone(), *c)
    };
    let chapter = u16::try_from(rng.range_inclusive(1, u64::from(max.max(1)))).unwrap_or(1);
    json!({
        "version": version,
        "book": book,
        "chapter": chapter,
        "verse": if rng.chance(50) { Value::Null } else { json!(rng.range_inclusive(1, 40)) },
    })
}

fn dispatch(action: Value) -> QaStep {
    QaStep::Dispatch { action }
}

/// Action tags the generator produces. Every tag must have a sample generator (see tests).
pub const INTENT_TAGS: &[&str] = &[
    "navigate",
    "next_chapter",
    "prev_chapter",
    "extend_window",
    "focus_chapter",
    "prefetch_neighbours",
    "select_verse",
    "move_verse",
    "clear_selection",
    "set_search_query",
    "submit_search",
    "update_settings",
    "toggle_panel",
    "switch_tab",
    "toggle_inspector",
    "highlight_verse",
    "save_note",
    "delete_note",
    "toggle_bookmark",
    "copy_verse",
    "load_notes",
    "open_note",
    "load_library",
    "open_verse",
    "open_search",
    "close_search",
    "clear_search",
    "open_search_hit",
    "load_stats",
    "select_word",
    "tts_play",
    "tts_pause",
    "tts_stop",
    "tick",
];

/// One random user-intent action with random but schema-valid arguments.
pub fn random_intent(rng: &mut Rng, corpus: &Corpus) -> Value {
    let tag = *rng.pick(INTENT_TAGS);
    intent_for_tag(rng, corpus, tag)
}

/// A random action of the given tag. Panics are impossible: unknown tags return `tick`.
pub fn intent_for_tag(rng: &mut Rng, corpus: &Corpus, tag: &str) -> Value {
    match tag {
        "navigate" => json!({"type": "navigate", "passage": random_passage(rng, corpus)}),
        "extend_window" => json!({"type": "extend_window", "forward": rng.chance(50)}),
        "focus_chapter" => json!({"type": "focus_chapter", "passage": random_passage(rng, corpus)}),
        "select_verse" => json!({"type": "select_verse", "number": rng.range_inclusive(0, 200)}),
        "move_verse" => {
            let delta = rng.range_inclusive(0, 4) as i64 - 2;
            json!({"type": "move_verse", "delta": delta})
        }
        "set_search_query" => {
            let q = *rng.pick(ADVERSARIAL_QUERIES);
            json!({"type": "set_search_query", "query": q})
        }
        "update_settings" => json!({"type": "update_settings", "patch": random_patch(rng, corpus)}),
        "toggle_panel" => json!({"type": "toggle_panel", "panel": rng.pick(&PANELS)}),
        "switch_tab" => json!({"type": "switch_tab", "tab": rng.pick(&TAB_IDS)}),
        "highlight_verse" => {
            let color = match rng.below(4) {
                0 => Value::Null,
                1 => json!("yellow"),
                2 => json!("🙂"),
                _ => json!(long_text(rng, 300)),
            };
            json!({"type": "highlight_verse", "color": color})
        }
        "save_note" => json!({"type": "save_note", "text": adversarial_text(rng)}),
        "delete_note" => json!({"type": "delete_note", "id": rng.range_inclusive(0, 5000)}),
        "open_note" => json!({"type": "open_note", "id": rng.range_inclusive(0, 5000)}),
        "open_verse" => json!({
            "type": "open_verse",
            "passage": random_passage(rng, corpus),
            "verse": rng.range_inclusive(0, 200),
        }),
        "open_search_hit" => {
            json!({"type": "open_search_hit", "index": rng.range_inclusive(0, 500)})
        }
        "select_word" => json!({"type": "select_word", "index": rng.range_inclusive(0, 500)}),
        "tick" => json!({"type": "tick", "now_ms": rng.range_inclusive(0, 4_000_000_000_000)}),
        other => json!({"type": other}),
    }
}

/// A settings patch that sets one field to an extreme or odd value.
fn random_patch(rng: &mut Rng, corpus: &Corpus) -> Value {
    match rng.below(9) {
        0 => json!({"ui_scale": *rng.pick(&[0.0f32, 0.1, 0.5, 1.0, 2.0, 3.0, 10.0])}),
        1 => json!({"english_font_size": *rng.pick(&[-5i32, 0, 8, 12, 48, 200])}),
        2 => json!({"ancient_font_size": *rng.pick(&[-5i32, 0, 8, 12, 48, 200])}),
        3 => json!({"glass_quality": rng.pick(&GLASS)}),
        4 => json!({"reduce_motion": rng.chance(50)}),
        5 => json!({"theme_mode": *rng.pick(&["light", "dark", "system", "🙂", ""])}),
        6 => {
            let witness = if corpus.witnesses.is_empty() {
                "grc-rp2018".to_string()
            } else {
                rng.pick(&corpus.witness_ids()).clone()
            };
            json!({"parallel_witness": witness, "parallel": rng.chance(50)})
        }
        7 => json!({"primary_witness": *rng.pick(&["eng-web", "grc-rp2018", "eng-lxxe", "nope"])}),
        _ => json!({"show_verse_numbers": rng.chance(50), "show_apocrypha": rng.chance(50)}),
    }
}

/// Generates `len` steps (roughly; bursts may overshoot slightly) from `seed`.
pub fn generate(rng: &mut Rng, corpus: &Corpus, len: usize) -> Vec<QaStep> {
    let mut out: Vec<QaStep> = Vec::with_capacity(len + 8);
    while out.len() < len {
        let category = *rng.weighted(&CATEGORIES);
        emit(category, rng, corpus, &mut out);
    }
    out
}

const CATEGORIES: [(u32, Category); 15] = [
    (10, Category::TabClick),
    (12, Category::ChapterBurst),
    (8, Category::Navigate),
    (4, Category::Witness),
    (4, Category::ParallelToggle),
    (8, Category::Search),
    (4, Category::QuickJump),
    (10, Category::VerseAction),
    (6, Category::SettingsExtreme),
    (6, Category::ResizeStorm),
    (8, Category::RandomIntent),
    (3, Category::Panels),
    (2, Category::Tts),
    (2, Category::KillRelaunch),
    (2, Category::Scroll),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    TabClick,
    ChapterBurst,
    Navigate,
    Witness,
    ParallelToggle,
    Search,
    QuickJump,
    VerseAction,
    SettingsExtreme,
    ResizeStorm,
    RandomIntent,
    Panels,
    Tts,
    KillRelaunch,
    Scroll,
}

const RESIZES: [(u32, u32); 6] = [
    (320, 240),
    (4096, 2160),
    (1280, 800),
    (480, 320),
    (1920, 1080),
    (700, 1600),
];

fn emit(category: Category, rng: &mut Rng, corpus: &Corpus, out: &mut Vec<QaStep>) {
    match category {
        Category::TabClick => {
            let label = (*rng.pick(&TAB_LABELS)).to_string();
            out.push(QaStep::Click { label });
        }
        Category::ChapterBurst => {
            // Half the bursts are exactly 50 rapid clicks, the rest are short.
            let count = if rng.chance(50) {
                50
            } else {
                rng.range_inclusive(1, 10)
            };
            let label = if rng.chance(50) {
                "Next chapter"
            } else {
                "Previous chapter"
            };
            for _ in 0..count {
                out.push(QaStep::Click {
                    label: label.to_string(),
                });
            }
        }
        Category::Navigate => out.push(dispatch(json!({
            "type": "navigate",
            "passage": random_passage(rng, corpus),
        }))),
        Category::Witness => out.push(dispatch(json!({
            "type": "update_settings",
            "patch": random_patch_witness(rng, corpus),
        }))),
        Category::ParallelToggle => {
            if rng.chance(50) {
                out.push(QaStep::Click {
                    label: "Parallel".into(),
                });
            } else {
                out.push(dispatch(json!({
                    "type": "update_settings",
                    "patch": {"parallel": rng.chance(50)},
                })));
            }
        }
        Category::Search => {
            let q = (*rng.pick(ADVERSARIAL_QUERIES)).to_string();
            out.push(dispatch(json!({"type": "set_search_query", "query": q})));
            out.push(dispatch(json!({"type": "submit_search"})));
            if rng.chance(30) {
                out.push(dispatch(json!({"type": "clear_search"})));
            }
        }
        Category::QuickJump => {
            let text = (*rng.pick(QUICK_JUMP)).to_string();
            out.push(QaStep::Type {
                label: "Go to".into(),
                text,
            });
        }
        Category::VerseAction => {
            out.push(dispatch(
                json!({"type": "select_verse", "number": rng.range_inclusive(1, 40)}),
            ));
            match rng.below(6) {
                0 => out.push(dispatch(intent_for_tag(rng, corpus, "highlight_verse"))),
                1 => out.push(dispatch(intent_for_tag(rng, corpus, "save_note"))),
                2 => out.push(dispatch(json!({"type": "toggle_bookmark"}))),
                3 => out.push(dispatch(json!({"type": "copy_verse"}))),
                4 => out.push(dispatch(json!({"type": "move_verse", "delta": -1}))),
                _ => out.push(dispatch(json!({"type": "clear_selection"}))),
            }
        }
        Category::SettingsExtreme => out.push(dispatch(json!({
            "type": "update_settings",
            "patch": random_patch(rng, corpus),
        }))),
        Category::ResizeStorm => {
            let n = rng.range_inclusive(2, 6);
            for _ in 0..n {
                let (w, h) = *rng.pick(&RESIZES);
                out.push(QaStep::Resize { w, h });
                out.push(QaStep::Pause { ms: 60 });
            }
        }
        Category::RandomIntent => out.push(dispatch(random_intent(rng, corpus))),
        Category::Panels => {
            if rng.chance(50) {
                out.push(dispatch(json!({"type": "toggle_inspector"})));
            } else {
                out.push(dispatch(
                    json!({"type": "toggle_panel", "panel": rng.pick(&PANELS)}),
                ));
            }
        }
        Category::Tts => {
            let tag = *rng.pick(&["tts_play", "tts_pause", "tts_stop"]);
            out.push(dispatch(json!({"type": tag})));
        }
        Category::KillRelaunch => {
            let marker = format!("qa-marker-{}", rng.next_u64() % 1_000_000_000);
            out.push(dispatch(random_passage_action(rng, corpus)));
            out.push(dispatch(
                json!({"type": "select_verse", "number": rng.range_inclusive(1, 30)}),
            ));
            out.push(dispatch(
                json!({"type": "save_note", "text": marker.clone()}),
            ));
            // Half the time wait for the ack (strict durability check); half the time
            // kill mid-write (integrity check only).
            let await_marker = if rng.chance(50) { Some(marker) } else { None };
            out.push(QaStep::Kill { await_marker });
        }
        Category::Scroll => {
            let dy = rng.range_inclusive(0, 4000) as f32 * if rng.chance(50) { -1.0 } else { 1.0 };
            out.push(QaStep::Scroll { label: None, dy });
            out.push(QaStep::Key {
                key: (*rng.pick(&["ArrowDown", "PageDown", "Home", "End", "Escape", "Tab"]))
                    .to_string(),
                modifiers: Vec::new(),
            });
        }
    }
}

fn random_passage_action(rng: &mut Rng, corpus: &Corpus) -> Value {
    json!({"type": "navigate", "passage": random_passage(rng, corpus)})
}

fn random_patch_witness(rng: &mut Rng, corpus: &Corpus) -> Value {
    let witness = if corpus.witnesses.is_empty() {
        "eng-web".to_string()
    } else {
        rng.pick(&corpus.witness_ids()).clone()
    };
    if rng.chance(50) {
        json!({"primary_witness": witness})
    } else {
        json!({"parallel_witness": witness})
    }
}

/// Compile-time coverage guard: a new `Action` variant breaks this match until it is
/// classified here. Returns the tag the variant serializes as.
pub fn action_tag(action: &Action) -> &'static str {
    match action {
        Action::Navigate { .. } => "navigate",
        Action::NextChapter => "next_chapter",
        Action::PrevChapter => "prev_chapter",
        Action::ExtendWindow { .. } => "extend_window",
        Action::FocusChapter { .. } => "focus_chapter",
        Action::PrefetchNeighbours => "prefetch_neighbours",
        Action::SelectVerse { .. } => "select_verse",
        Action::MoveVerse { .. } => "move_verse",
        Action::ClearSelection => "clear_selection",
        Action::SetSearchQuery { .. } => "set_search_query",
        Action::SubmitSearch => "submit_search",
        Action::SearchLoaded { .. } => "search_loaded",
        Action::SearchFailed { .. } => "search_failed",
        Action::ChapterLoaded { .. } => "chapter_loaded",
        Action::ChapterFailed { .. } => "chapter_failed",
        Action::ParallelLoaded { .. } => "parallel_loaded",
        Action::ParallelFailed { .. } => "parallel_failed",
        Action::TtsPlay => "tts_play",
        Action::TtsPause => "tts_pause",
        Action::TtsStop => "tts_stop",
        Action::TtsVerseStarted { .. } => "tts_verse_started",
        Action::TtsFinished => "tts_finished",
        Action::UpdateSettings { .. } => "update_settings",
        Action::SetRemoteServer { .. } => "set_remote_server",
        Action::TogglePanel { .. } => "toggle_panel",
        Action::SwitchTab { .. } => "switch_tab",
        Action::ToggleInspector => "toggle_inspector",
        Action::HighlightVerse { .. } => "highlight_verse",
        Action::SaveNote { .. } => "save_note",
        Action::DeleteNote { .. } => "delete_note",
        Action::ToggleBookmark => "toggle_bookmark",
        Action::CopyVerse => "copy_verse",
        Action::AnnotationsLoaded { .. } => "annotations_loaded",
        Action::UserDataFailed { .. } => "user_data_failed",
        Action::StudyLoaded { .. } => "study_loaded",
        Action::StudyFailed { .. } => "study_failed",
        Action::SelectWord { .. } => "select_word",
        Action::LexiconLoaded { .. } => "lexicon_loaded",
        Action::LoadNotes => "load_notes",
        Action::NotesLoaded { .. } => "notes_loaded",
        Action::NotesFailed { .. } => "notes_failed",
        Action::OpenNote { .. } => "open_note",
        Action::LoadLibrary => "load_library",
        Action::LibraryLoaded { .. } => "library_loaded",
        Action::LibraryFailed { .. } => "library_failed",
        Action::OpenVerse { .. } => "open_verse",
        Action::OpenLink { .. } => "open_link",
        Action::LinkResolved { .. } => "link_resolved",
        Action::OpenSearch => "open_search",
        Action::CloseSearch => "close_search",
        Action::ClearSearch => "clear_search",
        Action::OpenSearchHit { .. } => "open_search_hit",
        Action::LoadStats => "load_stats",
        Action::StatsLoaded { .. } => "stats_loaded",
        Action::StatsFailed { .. } => "stats_failed",
        Action::Tick { .. } => "tick",
        Action::ToggleLexiconFavorite => "toggle_lexicon_favorite",
        Action::ResetHistory => "reset_history",
        Action::TtsPlayFrom { .. } => "tts_play_from",
        Action::TtsSpeakVerse { .. } => "tts_speak_verse",
        Action::TtsRerenderVerse { .. } => "tts_rerender_verse",
        Action::TtsTestVoice => "tts_test_voice",
        Action::TtsSpeakText { .. } => "tts_speak_text",
        Action::RunLlm { .. } => "run_llm",
        Action::LlmFinished { .. } => "llm_finished",
        Action::CheckForUpdate { .. } => "check_for_update",
        Action::UpdateChecked { .. } => "update_checked",
        Action::DismissUpdate => "dismiss_update",
        Action::ReminderCheck { .. } => "reminder_check",
        Action::BackupNow { .. } => "backup_now",
        Action::BackupFinished { .. } => "backup_finished",
        Action::RestoreDefaultSettings => "restore_default_settings",
        Action::CancelSettings => "cancel_settings",
        Action::SaveSettings => "save_settings",
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn seq(seed: u64) -> Vec<QaStep> {
        generate(&mut Rng::new(seed), &Corpus::fixture(), 200)
    }

    #[test]
    fn same_seed_gives_identical_sequences() {
        assert_eq!(seq(5), seq(5));
    }

    #[test]
    fn different_seeds_give_different_sequences() {
        assert_ne!(seq(5), seq(6));
    }

    #[test]
    fn every_dispatched_action_deserializes_as_an_action() {
        let corpus = Corpus::fixture();
        for seed in 0..50 {
            for step in generate(&mut Rng::new(seed), &corpus, 120) {
                if let QaStep::Dispatch { action } = step {
                    let parsed: Result<Action, _> = serde_json::from_value(action.clone());
                    assert!(parsed.is_ok(), "bad action {action}: {parsed:?}");
                }
            }
        }
    }

    #[test]
    fn every_intent_tag_is_generated_and_classified() {
        let corpus = Corpus::fixture();
        let mut seen = BTreeSet::new();
        let mut rng = Rng::new(3);
        for _ in 0..4000 {
            let value = random_intent(&mut rng, &corpus);
            let action: Action = serde_json::from_value(value).expect("valid action");
            seen.insert(action_tag(&action));
        }
        for tag in INTENT_TAGS {
            assert!(seen.contains(tag), "tag `{tag}` never generated");
        }
    }

    #[test]
    fn generated_sequences_contain_the_adversarial_shapes() {
        let mut steps = Vec::new();
        for seed in 0..20 {
            steps.extend(seq(seed));
        }
        let any = |pred: &dyn Fn(&QaStep) -> bool| steps.iter().any(pred);
        assert!(any(&|s| matches!(s, QaStep::Resize { w: 320, h: 240 })));
        assert!(any(&|s| matches!(s, QaStep::Resize { w: 4096, .. })));
        assert!(any(
            &|s| matches!(s, QaStep::Type { label, .. } if label == "Go to")
        ));
        assert!(any(&|s| matches!(
            s,
            QaStep::Kill {
                await_marker: Some(_)
            }
        )));
        assert!(any(&|s| matches!(s, QaStep::Kill { await_marker: None })));
        assert!(any(
            &|s| matches!(s, QaStep::Dispatch { action } if action["patch"]["ui_scale"].is_number())
        ));
        let burst = steps
            .windows(50)
            .any(|w| w.iter().all(|s| matches!(s, QaStep::Click { label } if label == "Next chapter" || label == "Previous chapter")));
        assert!(burst, "no 50x chapter burst generated");
    }

    #[test]
    fn steps_round_trip_through_json() {
        for step in seq(8) {
            let text = serde_json::to_string(&step).expect("encode");
            let back: QaStep = serde_json::from_str(&text).expect("decode");
            assert_eq!(back, step);
        }
    }

    #[test]
    fn corpus_passages_point_at_known_books() {
        let corpus = Corpus::fixture();
        for seed in 0..20 {
            for step in generate(&mut Rng::new(seed), &corpus, 80) {
                if let QaStep::Dispatch { action } = step {
                    if action["type"] == "navigate" {
                        let book = action["passage"]["book"].as_str().unwrap_or_default();
                        assert!(corpus.union.contains_key(book), "unknown book {book}");
                    }
                }
            }
        }
    }
}
