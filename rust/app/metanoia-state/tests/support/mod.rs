#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code)]

use metanoia_state::{Canon, Passage, Verse};

/// Small canon for tests: (book, chapter count) in canonical order.
pub struct TestCanon {
    books: Vec<(&'static str, u16)>,
}

impl TestCanon {
    pub fn new() -> Self {
        Self {
            books: vec![
                ("Genesis", 50),
                ("Exodus", 40),
                ("John", 21),
                ("Revelation", 22),
            ],
        }
    }
}

impl Canon for TestCanon {
    fn chapter_count(&self, book: &str) -> Option<u16> {
        self.books.iter().find(|(b, _)| *b == book).map(|(_, c)| *c)
    }

    fn next_book(&self, book: &str) -> Option<String> {
        let i = self.books.iter().position(|(b, _)| *b == book)?;
        self.books.get(i + 1).map(|(b, _)| (*b).to_string())
    }

    fn prev_book(&self, book: &str) -> Option<String> {
        let i = self.books.iter().position(|(b, _)| *b == book)?;
        i.checked_sub(1).map(|j| self.books[j].0.to_string())
    }
}

pub fn p(book: &str, chapter: u16, verse: Option<u16>) -> Passage {
    Passage {
        version: "greek-bible".to_string(),
        book: book.to_string(),
        chapter,
        verse,
    }
}

pub fn verses(n: u16) -> Vec<Verse> {
    (1..=n)
        .map(|i| Verse {
            number: i,
            text: format!("verse {i}"),
        })
        .collect()
}
