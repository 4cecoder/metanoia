//! Chapter cache: the last `CAPACITY` loaded chapters of each witness, most recent last.
//! Shared by the runtime (synchronous hits) and the workers (fills and idle prefetch).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use metanoia_state::{Passage, Verse};

/// Chapters kept per witness (the primary and the parallel witness each get their own list).
pub const CAPACITY: usize = 12;

type Chapter = Arc<Vec<Verse>>;

#[derive(Debug, Default)]
struct Lru {
    /// `(book, chapter)` and its verses, least recently used first.
    entries: Vec<((String, u16), Chapter)>,
}

impl Lru {
    fn get(&mut self, book: &str, chapter: u16) -> Option<Chapter> {
        let i = self
            .entries
            .iter()
            .position(|((b, c), _)| b == book && *c == chapter)?;
        let entry = self.entries.remove(i);
        let verses = Arc::clone(&entry.1);
        self.entries.push(entry);
        Some(verses)
    }

    fn put(&mut self, book: &str, chapter: u16, verses: Chapter) {
        self.entries
            .retain(|((b, c), _)| !(b == book && *c == chapter));
        self.entries.push(((book.to_string(), chapter), verses));
        if self.entries.len() > CAPACITY {
            self.entries.remove(0);
        }
    }
}

/// Hit and miss counts, for tests and diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    /// Chapters currently cached, over every witness.
    pub chapters: usize,
}

#[derive(Debug, Default)]
pub(crate) struct ChapterCache {
    witnesses: HashMap<String, Lru>,
    hits: u64,
    misses: u64,
}

impl ChapterCache {
    /// The cached chapter, counted as a hit or a miss and marked most recently used.
    pub(crate) fn get(&mut self, passage: &Passage) -> Option<Chapter> {
        let found = self
            .witnesses
            .get_mut(&passage.version)
            .and_then(|lru| lru.get(&passage.book, passage.chapter));
        if found.is_some() {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        found
    }

    /// True when the chapter is cached (no counting, no reordering).
    pub(crate) fn contains(&self, passage: &Passage) -> bool {
        self.witnesses.get(&passage.version).is_some_and(|lru| {
            lru.entries
                .iter()
                .any(|((b, c), _)| *b == passage.book && *c == passage.chapter)
        })
    }

    pub(crate) fn put(&mut self, passage: &Passage, verses: Vec<Verse>) {
        self.witnesses
            .entry(passage.version.clone())
            .or_default()
            .put(&passage.book, passage.chapter, Arc::new(verses));
    }

    pub(crate) fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits,
            misses: self.misses,
            chapters: self.witnesses.values().map(|l| l.entries.len()).sum(),
        }
    }
}

pub(crate) type SharedCache = Arc<Mutex<ChapterCache>>;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn p(version: &str, chapter: u16) -> Passage {
        Passage::new(version, "John", chapter, None)
    }

    #[test]
    fn evicts_the_least_recently_used_chapter_per_witness() {
        let mut cache = ChapterCache::default();
        for ch in 1..=CAPACITY as u16 {
            cache.put(&p("a", ch), vec![]);
        }
        // Touch chapter 1 so chapter 2 is the oldest.
        assert!(cache.get(&p("a", 1)).is_some());
        cache.put(&p("a", 99), vec![]);
        assert!(cache.contains(&p("a", 1)));
        assert!(!cache.contains(&p("a", 2)));
        assert!(cache.contains(&p("a", 99)));
        assert_eq!(cache.stats().chapters, CAPACITY);
    }

    #[test]
    fn witnesses_do_not_evict_each_other() {
        let mut cache = ChapterCache::default();
        for ch in 1..=CAPACITY as u16 {
            cache.put(&p("a", ch), vec![]);
        }
        cache.put(&p("b", 1), vec![]);
        assert!(cache.contains(&p("a", 1)));
        assert!(cache.contains(&p("b", 1)));
    }

    #[test]
    fn counts_hits_and_misses() {
        let mut cache = ChapterCache::default();
        cache.put(&p("a", 1), vec![]);
        assert!(cache.get(&p("a", 1)).is_some());
        assert!(cache.get(&p("a", 2)).is_none());
        let stats = cache.stats();
        assert_eq!((stats.hits, stats.misses), (1, 1));
    }
}
