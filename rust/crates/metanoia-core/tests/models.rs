#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Port of ModelsTest data classes plus serde round-trips for every model.
//! Kotlin source: mobile/app/src/main/java/com/bytecats/metanoia/models/BibleModels.kt

use metanoia_core::models::*;

#[test]
fn verse_data_class() {
    let v = Verse {
        number: 1,
        text: "In the beginning God created the heavens and the earth.".into(),
    };
    assert_eq!(v.number, 1);
    assert_eq!(
        v.text,
        "In the beginning God created the heavens and the earth."
    );
}

#[test]
fn lexicon_entry_data_class() {
    let e = LexiconEntry {
        lemma: "אֱלֹהִים".into(),
        definition: "God, gods, judges".into(),
    };
    assert_eq!(e.lemma, "אֱלֹהִים");
    assert_eq!(e.definition, "God, gods, judges");
}

#[test]
fn verse_list_operations() {
    let verses = [
        Verse {
            number: 1,
            text: "Verse one".into(),
        },
        Verse {
            number: 2,
            text: "Verse two".into(),
        },
        Verse {
            number: 3,
            text: "Verse three".into(),
        },
    ];
    assert_eq!(verses.len(), 3);
    assert_eq!(
        verses
            .iter()
            .find(|v| v.number == 2)
            .map(|v| v.text.as_str()),
        Some("Verse two")
    );
}

#[test]
fn highlight_and_note_fields() {
    let h = Highlight {
        book: "John".into(),
        chapter: 3,
        verse: 16,
        color: 0xFF00FF,
    };
    assert_eq!(h.color, 0xFF00FF);
    let n = Note {
        id: 0,
        book: "John".into(),
        chapter: 3,
        verse: 16,
        content: "x".into(),
        timestamp: 1_700_000_000_000,
    };
    assert_eq!(n.id, 0);
    assert_eq!(n.timestamp, 1_700_000_000_000);
}

#[test]
fn library_stats_and_hot_chapter_round_trip_json() {
    let stats = LibraryStats {
        verses_ot: 23145,
        verses_nt: 7957,
        lexicon_heb: 8674,
        lexicon_gk: 5624,
        notes_count: 2,
        highlights_count: 3,
        interlinear_count: 4,
        db_size_mb: 43.5,
    };
    let json = serde_json::to_string(&stats).unwrap();
    assert_eq!(serde_json::from_str::<LibraryStats>(&json).unwrap(), stats);

    let hot = HotChapter {
        book: "Psalms".into(),
        chapter: 23,
        views: 9,
    };
    let json = serde_json::to_string(&hot).unwrap();
    assert_eq!(serde_json::from_str::<HotChapter>(&json).unwrap(), hot);
}

#[test]
fn all_models_round_trip_json() {
    let word = InterlinearWord {
        original: "x".into(),
        strongs: "G1".into(),
        translation: "t".into(),
    };
    let fav = Favorite {
        strongs: "H430".into(),
        lemma: "אֱלֹהִים".into(),
        definition: "God".into(),
    };
    let search = SearchResult {
        book: "John".into(),
        chapter: 1,
        verse: 1,
        text: "In the beginning".into(),
    };
    let lex = LexiconEntry {
        lemma: "a".into(),
        definition: "b".into(),
    };
    let iwv = InterlinearWordWithVerse {
        verse: 1,
        word_index: 0,
        original: "o".into(),
        translation: "t".into(),
        strongs: "G1".into(),
    };
    macro_rules! rt {
        ($v:expr, $t:ty) => {{
            let json = serde_json::to_string(&$v).unwrap();
            assert_eq!(serde_json::from_str::<$t>(&json).unwrap(), $v);
        }};
    }
    rt!(word, InterlinearWord);
    rt!(fav, Favorite);
    rt!(search, SearchResult);
    rt!(lex, LexiconEntry);
    rt!(iwv, InterlinearWordWithVerse);
    rt!(
        Verse {
            number: 1,
            text: "a".into()
        },
        Verse
    );
}
