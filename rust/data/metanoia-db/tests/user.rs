#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! User-data DB (`user.db`) tests: schema versioning, CRUD per table, and the
//! one-time import from the legacy on-device `bible.db`.
//!
//! The legacy file is never opened read-write: each import test compares the
//! legacy file's bytes before and after, and the real `data/bible.db` is only
//! ever read through a temporary copy.

use metanoia_db::user::{ImportReport, UserDb, UserDbError, SCHEMA_VERSION};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const REAL_BIBLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/bible.db");

fn fresh() -> (TempDir, UserDb) {
    let dir = TempDir::new().expect("tempdir");
    let db = UserDb::open(dir.path().join("user.db")).expect("open user.db");
    (dir, db)
}

/// Builds a legacy `bible.db` with the desktop user tables and a few rows.
fn make_legacy(path: &Path) {
    let c = Connection::open(path).expect("create legacy");
    c.execute_batch(
        "CREATE TABLE verses (id INTEGER PRIMARY KEY, book TEXT, chapter INTEGER, verse INTEGER, text TEXT, version TEXT);
         INSERT INTO verses (book, chapter, verse, text, version) VALUES ('John', 3, 16, 'For God so loved', 'NKJV');
         CREATE TABLE bookmarks (id INTEGER PRIMARY KEY, book TEXT, chapter INTEGER, verse INTEGER, note TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP);
         CREATE TABLE highlights (book TEXT, chapter INTEGER, verse INTEGER, color TEXT, PRIMARY KEY(book, chapter, verse));
         CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT, book TEXT, chapter INTEGER, verse INTEGER, content TEXT, created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP);
         CREATE TABLE lexical_favorites (strongs TEXT PRIMARY KEY, lemma TEXT, definition TEXT);
         CREATE TABLE vocab_list (id INTEGER PRIMARY KEY, word TEXT, language TEXT, strongs TEXT, definition TEXT);
         INSERT INTO bookmarks (id, book, chapter, verse, note, created_at) VALUES (1, 'John', 3, 16, 'key verse', '2024-01-02 03:04:05');
         INSERT INTO highlights (book, chapter, verse, color) VALUES ('John', 3, 16, '#ffdfa344'), ('Genesis', 1, 1, '#7da6ff44');
         INSERT INTO notes (id, book, chapter, verse, content, created_at) VALUES (1, 'John', 3, 16, 'first note', '2024-01-02 03:04:05'), (2, 'Romans', 8, 28, 'second note', '2024-01-03 00:00:00');
         INSERT INTO lexical_favorites (strongs, lemma, definition) VALUES ('G26', 'agape', 'love');
         INSERT INTO vocab_list (id, word, language, strongs, definition) VALUES (1, 'agape', 'grc', 'G26', 'love');",
    )
    .expect("seed legacy");
}

fn row_count(path: &Path, table: &str) -> i64 {
    let c = Connection::open(path).unwrap();
    c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

// ---------- schema versioning ----------

#[test]
fn new_db_is_created_at_current_schema_version_in_wal_mode() {
    let (_dir, db) = fresh();
    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(db.journal_mode().unwrap().to_lowercase(), "wal");
}

#[test]
fn reopening_keeps_version_and_rows() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("user.db");
    {
        let db = UserDb::open(&path).unwrap();
        db.add_note("John", 3, 16, "kept").unwrap();
    }
    let db = UserDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(db.notes("John", 3, 16).unwrap().len(), 1);
}

#[test]
fn newer_schema_than_supported_is_rejected() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("user.db");
    {
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let err = UserDb::open(&path).unwrap_err();
    assert!(
        matches!(err, UserDbError::NewerSchema { found, supported }
            if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION),
        "got {err:?}"
    );
}

// ---------- notes ----------

#[test]
fn notes_crud_newest_first_per_verse() {
    let (_dir, db) = fresh();
    let a = db.add_note("John", 3, 16, "first").unwrap();
    let b = db.add_note("John", 3, 16, "second").unwrap();
    db.add_note("John", 3, 17, "other verse").unwrap();

    let notes = db.notes("John", 3, 16).unwrap();
    let contents: Vec<&str> = notes.iter().map(|n| n.content.as_str()).collect();
    assert_eq!(contents, vec!["second", "first"]);
    assert_eq!(notes[0].id, b);
    assert_eq!(notes[1].id, a);
    assert_eq!(
        (notes[0].book.as_str(), notes[0].chapter, notes[0].verse),
        ("John", 3, 16)
    );

    assert!(db.delete_note(a).unwrap());
    assert!(!db.delete_note(a).unwrap());
    assert_eq!(db.notes("John", 3, 16).unwrap().len(), 1);
}

// ---------- highlights ----------

#[test]
fn highlights_set_overwrite_and_clear() {
    let (_dir, db) = fresh();
    db.set_highlight("John", 3, 16, Some("#ffdfa3")).unwrap();
    db.set_highlight("John", 3, 17, Some("#7da6ff")).unwrap();
    db.set_highlight("John", 3, 16, Some("#b9f27c")).unwrap();

    let map = db.highlights("John", 3).unwrap();
    assert_eq!(map.len(), 2);
    assert_eq!(map[&16], "#b9f27c");
    assert_eq!(map[&17], "#7da6ff");

    db.set_highlight("John", 3, 16, None).unwrap();
    let map = db.highlights("John", 3).unwrap();
    assert_eq!(map.keys().copied().collect::<Vec<_>>(), vec![17]);
    assert!(db.highlights("Genesis", 1).unwrap().is_empty());
}

// ---------- bookmarks ----------

#[test]
fn bookmarks_crud() {
    let (_dir, db) = fresh();
    let id = db.add_bookmark("John", 3, 16, Some("memorise")).unwrap();
    db.add_bookmark("Romans", 8, 28, None).unwrap();

    let all = db.bookmarks().unwrap();
    assert_eq!(all.len(), 2);
    let john = all.iter().find(|b| b.id == id).unwrap();
    assert_eq!(john.book, "John");
    assert_eq!(john.verse, 16);
    assert_eq!(john.note.as_deref(), Some("memorise"));

    assert!(db.delete_bookmark(id).unwrap());
    assert_eq!(db.bookmarks().unwrap().len(), 1);
    assert!(!db.delete_bookmark(id).unwrap());
}

// ---------- lexical favorites ----------

#[test]
fn favorites_save_replaces_and_delete() {
    let (_dir, db) = fresh();
    db.save_favorite("G26", "agape", "love").unwrap();
    db.save_favorite("G26", "agape", "charity, love").unwrap();
    db.save_favorite("H2617", "chesed", "kindness").unwrap();

    let mut favs = db.favorites().unwrap();
    favs.sort_by(|a, b| a.strongs.cmp(&b.strongs));
    assert_eq!(favs.len(), 2);
    assert_eq!(favs[0].definition, "charity, love");

    db.delete_favorite("G26").unwrap();
    let favs = db.favorites().unwrap();
    assert_eq!(favs.len(), 1);
    assert_eq!(favs[0].strongs, "H2617");
}

// ---------- vocab list ----------

#[test]
fn vocab_crud() {
    let (_dir, db) = fresh();
    let id = db
        .add_vocab("agape", "grc", Some("G26"), Some("love"))
        .unwrap();
    db.add_vocab("shalom", "heb", None, None).unwrap();

    let list = db.vocab().unwrap();
    assert_eq!(list.len(), 2);
    let agape = list.iter().find(|v| v.id == id).unwrap();
    assert_eq!(agape.word, "agape");
    assert_eq!(agape.strongs.as_deref(), Some("G26"));

    assert!(db.delete_vocab(id).unwrap());
    assert!(!db.delete_vocab(id).unwrap());
    assert_eq!(db.vocab().unwrap().len(), 1);
}

// ---------- reading analytics ----------

#[test]
fn reading_progress_and_events() {
    let (_dir, db) = fresh();
    db.record_chapter_read("John", 3, 1_000).unwrap();
    db.record_chapter_read("John", 3, 2_000).unwrap();
    db.record_chapter_read("Genesis", 1, 3_000).unwrap();

    let completed = db.read_chapter_counts().unwrap();
    assert_eq!(completed.get("John"), Some(&1));
    assert_eq!(completed.get("Genesis"), Some(&1));

    assert_eq!(
        db.most_read_books(5).unwrap(),
        vec![("John".to_string(), 2), ("Genesis".to_string(), 1)]
    );
    let hot = db.hot_chapters(1).unwrap();
    assert_eq!(hot.len(), 1);
    assert_eq!(
        (hot[0].book.as_str(), hot[0].chapter, hot[0].count),
        ("John", 3, 2)
    );

    assert_eq!(db.reading_event_count_since(2_000).unwrap(), 2);
    assert_eq!(db.first_read_timestamp().unwrap(), Some(1_000));
}

#[test]
fn reading_time_accumulates_and_ignores_non_positive() {
    let (_dir, db) = fresh();
    db.add_reading_time("John", 3, 90).unwrap();
    db.add_reading_time("John", 3, 30).unwrap();
    db.add_reading_time("John", 3, 0).unwrap();
    db.add_reading_time("John", 3, -5).unwrap();
    assert_eq!(
        db.chapter_reading_times("John").unwrap().get(&3),
        Some(&120)
    );
    assert!(db.chapter_reading_times("Romans").unwrap().is_empty());
}

#[test]
fn clear_reading_history_wipes_progress_and_events() {
    let (_dir, db) = fresh();
    db.record_chapter_read("John", 3, 1_000).unwrap();
    db.add_reading_time("John", 3, 60).unwrap();
    db.clear_reading_history().unwrap();
    assert_eq!(db.first_read_timestamp().unwrap(), None);
    assert!(db.read_chapter_counts().unwrap().is_empty());
    assert!(db.chapter_reading_times("John").unwrap().is_empty());
}

// ---------- stats: daily chart, habits, overview counts ----------

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

#[test]
fn reads_per_day_buckets_events_since_cutoff() {
    let (_dir, db) = fresh();
    db.record_chapter_read("John", 3, DAY_MS + 5).unwrap();
    db.record_chapter_read("John", 3, 5 * DAY_MS + 1).unwrap();
    db.record_chapter_read("John", 4, 5 * DAY_MS + 2).unwrap();
    db.record_chapter_read("John", 5, 6 * DAY_MS + 5).unwrap();
    assert_eq!(db.reads_per_day(5 * DAY_MS).unwrap(), vec![(5, 2), (6, 1)]);
    assert!(db.reads_per_day(7 * DAY_MS).unwrap().is_empty());
}

#[test]
fn reads_by_weekday_and_hour_use_sunday_as_zero() {
    let (_dir, db) = fresh();
    // Epoch day 0 (1970-01-01) was a Thursday, index 4 with Sunday = 0.
    db.record_chapter_read("John", 3, 0).unwrap();
    // Friday 1970-01-02 at 13:00 UTC, index 5.
    db.record_chapter_read("John", 3, DAY_MS + 13 * HOUR_MS)
        .unwrap();
    db.record_chapter_read("John", 4, DAY_MS + 13 * HOUR_MS + 1)
        .unwrap();
    assert_eq!(
        db.reads_by_weekday_hour_at(0).unwrap(),
        vec![(4, 0, 1), (5, 13, 2)]
    );
}

#[test]
fn reads_by_weekday_and_hour_shift_to_local_time() {
    let (_dir, db) = fresh();
    // Friday 1970-01-02 02:00 UTC is Thursday 21:00 at UTC-5.
    db.record_chapter_read("John", 3, DAY_MS + 2 * HOUR_MS)
        .unwrap();
    assert_eq!(
        db.reads_by_weekday_hour_at(-5 * 3600).unwrap(),
        vec![(4, 21, 1)]
    );
    assert_eq!(db.reads_by_weekday_hour_at(0).unwrap(), vec![(5, 2, 1)]);
}

#[test]
fn table_row_count_counts_known_tables_and_rejects_others() {
    let (_dir, db) = fresh();
    db.add_bookmark("John", 3, 16, None).unwrap();
    db.add_bookmark("John", 3, 17, Some("note")).unwrap();
    db.save_favorite("G2316", "theos", "God").unwrap();
    db.record_chapter_read("John", 3, 1_000).unwrap();
    assert_eq!(db.table_row_count("bookmarks").unwrap(), 2);
    assert_eq!(db.table_row_count("lexical_favorites").unwrap(), 1);
    assert_eq!(db.table_row_count("reading_events").unwrap(), 1);
    assert_eq!(db.table_row_count("notes").unwrap(), 0);
    assert!(db
        .table_row_count("sqlite_master; DROP TABLE notes")
        .is_err());
}

// ---------- legacy import ----------

#[test]
fn import_copies_all_user_rows_and_leaves_legacy_untouched() {
    let dir = TempDir::new().unwrap();
    let legacy = dir.path().join("legacy_bible.db");
    make_legacy(&legacy);
    let before = std::fs::read(&legacy).unwrap();

    let mut db = UserDb::open(dir.path().join("user.db")).unwrap();
    let report: ImportReport = db.import_legacy(&legacy).unwrap();

    assert!(!report.already_imported);
    assert_eq!(report.count("bookmarks"), 1);
    assert_eq!(report.count("highlights"), 2);
    assert_eq!(report.count("notes"), 2);
    assert_eq!(report.count("lexical_favorites"), 1);
    assert_eq!(report.count("vocab_list"), 1);
    assert_eq!(report.total(), 7);

    assert_eq!(db.notes("John", 3, 16).unwrap()[0].content, "first note");
    assert_eq!(
        db.bookmarks().unwrap()[0].note.as_deref(),
        Some("key verse")
    );
    assert_eq!(db.highlights("John", 3).unwrap()[&16], "#ffdfa344");
    assert_eq!(db.favorites().unwrap()[0].lemma, "agape");
    assert_eq!(db.vocab().unwrap()[0].word, "agape");

    assert_eq!(
        std::fs::read(&legacy).unwrap(),
        before,
        "legacy file must not change"
    );
}

#[test]
fn second_import_adds_zero_rows() {
    let dir = TempDir::new().unwrap();
    let legacy = dir.path().join("legacy_bible.db");
    make_legacy(&legacy);
    let user_path = dir.path().join("user.db");

    let mut db = UserDb::open(&user_path).unwrap();
    db.import_legacy(&legacy).unwrap();
    drop(db);

    let mut db = UserDb::open(&user_path).unwrap();
    let report = db.import_legacy(&legacy).unwrap();
    assert!(report.already_imported);
    assert_eq!(report.total(), 0);
    drop(db);

    assert_eq!(row_count(&user_path, "notes"), 2);
    assert_eq!(row_count(&user_path, "bookmarks"), 1);
    assert_eq!(row_count(&user_path, "highlights"), 2);
}

#[test]
fn import_of_missing_legacy_file_is_typed_error_and_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let user_path = dir.path().join("user.db");
    let mut db = UserDb::open(&user_path).unwrap();
    let err = db.import_legacy(&dir.path().join("nope.db")).unwrap_err();
    assert!(
        matches!(err, UserDbError::Db(metanoia_db::DbError::Missing(_))),
        "got {err:?}"
    );
    assert!(!dir.path().join("nope.db").exists());
    assert!(db.notes("John", 3, 16).unwrap().is_empty());
}

#[test]
fn import_from_temp_copy_of_real_bible_db_succeeds() {
    let dir = TempDir::new().unwrap();
    let copy: PathBuf = dir.path().join("bible_copy.db");
    std::fs::copy(REAL_BIBLE, &copy).expect("copy data/bible.db");
    let before = std::fs::read(&copy).unwrap();

    let mut db = UserDb::open(dir.path().join("user.db")).unwrap();
    let report = db.import_legacy(&copy).expect("import real legacy copy");
    assert!(!report.already_imported);
    assert_eq!(report.count("highlights"), 4);
    assert_eq!(report.count("notes"), 4);
    assert_eq!(report.count("bookmarks"), 0);
    assert_eq!(std::fs::read(&copy).unwrap(), before);
}

// ---------- canonical LXX key migration ----------

mod canonical {
    use super::*;
    use metanoia_db::user::CANONICAL_KEYS_MARKER;

    /// The English numbering is one psalm ahead for Psalms 10-147 in this toy map.
    fn psalms_map(book: &str, chapter: u32, verse: u32) -> (String, u32, u32) {
        if book == "Psalms" && (10..=147).contains(&chapter) {
            (book.to_string(), chapter - 1, verse)
        } else {
            (book.to_string(), chapter, verse)
        }
    }

    #[test]
    fn psalm_23_note_becomes_lxx_psalm_22_once() {
        let (_d, mut db) = fresh();
        db.add_note("Psalms", 23, 1, "shepherd").unwrap();
        db.add_note("John", 3, 16, "unchanged").unwrap();
        db.set_highlight("Psalms", 23, 4, Some("gold")).unwrap();
        db.add_bookmark("Psalms", 51, 1, None).unwrap();
        db.record_chapter_read("Psalms", 23, 1000).unwrap();

        let report = db.migrate_to_canonical(&mut psalms_map).unwrap();
        assert!(!report.already_done);
        assert_eq!(report.moved["notes"], 1);
        assert_eq!(report.moved["highlights"], 1);
        assert_eq!(report.moved["bookmarks"], 1);

        assert_eq!(db.notes("Psalms", 22, 1).unwrap().len(), 1);
        assert!(db.notes("Psalms", 23, 1).unwrap().is_empty());
        assert_eq!(db.notes("John", 3, 16).unwrap().len(), 1);
        assert_eq!(db.highlights("Psalms", 22).unwrap()[&4], "gold");
        assert_eq!(db.bookmarks().unwrap()[0].chapter, 50);
        assert_eq!(db.read_chapter_counts().unwrap()["Psalms"], 1);

        // Idempotent: a second run (with a mapper that would move it again) does nothing.
        let again = db.migrate_to_canonical(&mut psalms_map).unwrap();
        assert!(again.already_done);
        assert_eq!(db.notes("Psalms", 22, 1).unwrap().len(), 1);
        assert!(db.notes("Psalms", 21, 1).unwrap().is_empty());
    }

    #[test]
    fn empty_database_is_stamped_and_later_rows_are_left_alone() {
        let (_d, mut db) = fresh();
        let report = db.migrate_to_canonical(&mut psalms_map).unwrap();
        assert_eq!(report.total(), 0);
        db.add_note("Psalms", 23, 1, "written after migration")
            .unwrap();
        assert!(
            db.migrate_to_canonical(&mut psalms_map)
                .unwrap()
                .already_done
        );
        assert_eq!(db.notes("Psalms", 23, 1).unwrap().len(), 1);
    }

    #[test]
    fn legacy_import_can_map_keys_while_copying() {
        let dir = TempDir::new().unwrap();
        let legacy = dir.path().join("bible.db");
        make_legacy(&legacy);
        Connection::open(&legacy)
            .unwrap()
            .execute(
                "INSERT INTO notes (id, book, chapter, verse, content) VALUES (3, 'Psalms', 23, 1, 'legacy shepherd')",
                [],
            )
            .unwrap();
        let mut db = UserDb::open(dir.path().join("user.db")).unwrap();
        let report = db
            .import_legacy_canonical(&legacy, &mut psalms_map)
            .unwrap();
        assert_eq!(report.count("notes"), 3);
        assert_eq!(
            db.notes("Psalms", 22, 1).unwrap()[0].content,
            "legacy shepherd"
        );
        assert!(db.notes("Psalms", 23, 1).unwrap().is_empty());
        // The import already wrote canonical keys, so the migration must not move them again.
        assert!(
            db.migrate_to_canonical(&mut psalms_map)
                .unwrap()
                .already_done
        );
        assert_eq!(db.notes("Psalms", 22, 1).unwrap().len(), 1);
        let _ = CANONICAL_KEYS_MARKER;
    }
}

#[test]
fn first_launch_creates_missing_data_directory_and_reopens() {
    let home = TempDir::new().unwrap();
    let db = home.path().join(".local/share/Metanoia/user.db");
    drop(UserDb::open(&db).unwrap());
    assert!(db.is_file());
    assert_eq!(
        UserDb::open(&db).unwrap().schema_version().unwrap(),
        SCHEMA_VERSION
    );
}

#[test]
fn first_launch_reports_a_blocked_directory() {
    let home = TempDir::new().unwrap();
    let path = home.path().join("Metanoia");
    std::fs::write(&path, "untouched").unwrap();
    let err = UserDb::open(path.join("user.db")).unwrap_err();
    assert!(err.to_string().contains("create user data directory"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "untouched");
}
