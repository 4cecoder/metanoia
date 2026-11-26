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
