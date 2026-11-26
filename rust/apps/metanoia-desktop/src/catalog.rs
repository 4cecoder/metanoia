//! Version and book lists for the pickers, read once from the read-only content DB.

use std::collections::BTreeMap;
use std::path::Path;

use metanoia_db::{ContentDb, DbError};

use crate::format::book_order;

/// Versions and, per version, the books with their chapter counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    versions: Vec<String>,
    books: BTreeMap<String, Vec<(String, u16)>>,
}

impl Catalog {
    /// Reads every version and its books from the content DB.
    pub fn load(content_db: &Path) -> Result<Catalog, DbError> {
        let db = ContentDb::open_readonly(content_db)?;
        let mut catalog = Catalog::default();
        for version in db.versions()? {
            let books = db
                .books(&version.slug)?
                .into_iter()
                .map(|b| (b.name, u16::try_from(b.chapter_count).unwrap_or(u16::MAX)))
                .collect();
            catalog.versions.push(version.slug.clone());
            catalog.books.insert(version.slug, books);
        }
        Ok(catalog)
    }

    /// Builds a catalog from in-memory parts (used by tests).
    pub fn from_parts(versions: Vec<String>, books: BTreeMap<String, Vec<(String, u16)>>) -> Self {
        Self { versions, books }
    }

    pub fn versions(&self) -> &[String] {
        &self.versions
    }

    /// Book names for `version`, in canonical order.
    pub fn book_names(&self, version: &str) -> Vec<String> {
        let names: Vec<String> = self
            .books
            .get(version)
            .map(|v| v.iter().map(|(n, _)| n.clone()).collect())
            .unwrap_or_default();
        book_order(&names)
    }

    /// Chapter count of `book` in `version`, if the DB has that book.
    pub fn chapter_count(&self, version: &str, book: &str) -> Option<u16> {
        self.books
            .get(version)?
            .iter()
            .find(|(n, _)| n == book)
            .map(|(_, c)| *c)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn sample() -> Catalog {
        let mut books = BTreeMap::new();
        books.insert(
            "NKJV".to_string(),
            vec![("John".to_string(), 21), ("Genesis".to_string(), 50)],
        );
        Catalog::from_parts(vec!["NKJV".to_string()], books)
    }

    #[test]
    fn books_are_in_canonical_order() {
        assert_eq!(sample().book_names("NKJV"), vec!["Genesis", "John"]);
    }

    #[test]
    fn chapter_counts_and_unknown_version() {
        let c = sample();
        assert_eq!(c.chapter_count("NKJV", "John"), Some(21));
        assert_eq!(c.chapter_count("NKJV", "Nope"), None);
        assert!(c.book_names("XXX").is_empty());
    }

    #[test]
    fn loads_real_content_db() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/bible.db");
        let c = Catalog::load(Path::new(path)).unwrap();
        assert!(c.versions().iter().any(|v| v == "NKJV"));
        assert_eq!(c.chapter_count("NKJV", "John"), Some(21));
    }
}
