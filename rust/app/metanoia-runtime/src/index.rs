//! `metanoia_state::Canon` backed by the books the corpus has text for, in
//! Orthodox/LXX order. Next/previous chapter crosses book boundaries seamlessly
//! (last OT book, the Anagignoskomena, then Matthew).

use std::collections::BTreeMap;

use metanoia_db::corpus::{CanonFilter, Corpus, CorpusError};

#[derive(Debug, Clone)]
pub(crate) struct ChapterIndex {
    /// Books with text in any witness, in Orthodox order.
    order: Vec<String>,
    /// Chapter count of each book (largest across witnesses).
    chapters: BTreeMap<String, u16>,
}

impl ChapterIndex {
    pub(crate) fn from_corpus(corpus: &Corpus, canon: CanonFilter) -> Result<Self, CorpusError> {
        let books = corpus.books(canon, &[])?;
        let chapters = books
            .iter()
            .map(|b| (b.work.clone(), to_u16(b.chapters)))
            .collect();
        let order = books.into_iter().map(|b| b.work).collect();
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
