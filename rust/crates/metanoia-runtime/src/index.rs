//! `metanoia_state::Canon` backed by the metanoia-core book table and the
//! chapter counts found in the content DB.

use std::collections::{BTreeMap, BTreeSet};

use metanoia_db::{ContentDb, DbError};

#[derive(Debug, Clone)]
pub(crate) struct ChapterIndex {
    /// Books present in the content DB, in canonical order.
    order: Vec<String>,
    /// Largest chapter count of each book across all versions.
    chapters: BTreeMap<String, u16>,
}

impl ChapterIndex {
    pub(crate) fn from_db(db: &ContentDb) -> Result<Self, DbError> {
        let mut chapters: BTreeMap<String, u16> = BTreeMap::new();
        for version in db.versions()? {
            for book in db.books(&version.slug)? {
                let count = to_u16(book.chapter_count);
                let slot = chapters.entry(book.name).or_insert(0);
                *slot = (*slot).max(count);
            }
        }

        let mut known = metanoia_core::canon::books()
            .iter()
            .filter(|b| chapters.contains_key(&b.name))
            .collect::<Vec<_>>();
        known.sort_by_key(|b| b.canonical_order());
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut order: Vec<String> = Vec::with_capacity(chapters.len());
        for book in known {
            if seen.insert(book.name.clone()) {
                order.push(book.name.clone());
            }
        }
        // Books the DB has but the core table does not list go last, by name.
        for name in chapters.keys() {
            if seen.insert(name.clone()) {
                order.push(name.clone());
            }
        }
        Ok(Self { order, chapters })
    }

    fn position(&self, book: &str) -> Option<usize> {
        self.order.iter().position(|b| b == book)
    }
}

impl metanoia_state::Canon for ChapterIndex {
    fn chapter_count(&self, book: &str) -> Option<u16> {
        self.chapters.get(book).copied()
    }

    fn next_book(&self, book: &str) -> Option<String> {
        let pos = self.position(book)?;
        self.order.get(pos + 1).cloned()
    }

    fn prev_book(&self, book: &str) -> Option<String> {
        let pos = self.position(book)?;
        self.order.get(pos.checked_sub(1)?).cloned()
    }
}

pub(crate) fn to_u16(n: impl TryInto<u16>) -> u16 {
    n.try_into().unwrap_or(u16::MAX)
}
