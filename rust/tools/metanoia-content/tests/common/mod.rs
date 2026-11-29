#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]

use std::path::PathBuf;

use metanoia_content::db::VerseRow;
use serde::de::DeserializeOwned;

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn fixture(rel: &str) -> PathBuf {
    crate_dir().join("tests").join("fixtures").join(rel)
}

pub fn golden<T: DeserializeOwned>(name: &str) -> T {
    let path = crate_dir().join("tests").join("golden").join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Golden rows carry a `source` annotation (the input file) that the database
/// does not store; it is ignored by the `VerseRow` deserializer.
pub fn golden_rows(name: &str) -> Vec<VerseRow> {
    let mut rows: Vec<VerseRow> = golden(name);
    rows.sort_by(|a, b| {
        (a.book.as_str(), a.chapter, a.verse, a.version.as_str()).cmp(&(
            b.book.as_str(),
            b.chapter,
            b.verse,
            b.version.as_str(),
        ))
    });
    rows
}

/// The tracked real content DB. Tests must only ever read it through a copy.
pub fn real_db() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../data/bible.db"
    ))
}

/// Copies the real `data/bible.db` into `dir` under `name` and returns the copy.
pub fn copy_real(dir: &std::path::Path, name: &str) -> PathBuf {
    let dst = dir.join(name);
    std::fs::copy(real_db(), &dst).unwrap();
    dst
}

/// Copies the small fixture DB (Jude + John 3-4, see `golden/db/make_db_goldens.py`).
pub fn copy_fixture(dir: &std::path::Path, name: &str) -> PathBuf {
    let dst = dir.join(name);
    std::fs::copy(fixture("content/bible_fixture.db"), &dst).unwrap();
    dst
}
