use std::path::PathBuf;

/// Verse count for one book, in first-seen order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookCount {
    pub book: String,
    pub verses: usize,
}

/// Result of one import: per-book counts plus files that were skipped or missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub version: String,
    pub db: PathBuf,
    pub per_book: Vec<BookCount>,
    pub total: usize,
    pub skipped: Vec<String>,
    pub missing: Vec<String>,
}

impl Summary {
    pub fn new(version: &str, db: PathBuf) -> Self {
        Self {
            version: version.to_string(),
            db,
            per_book: Vec::new(),
            total: 0,
            skipped: Vec::new(),
            missing: Vec::new(),
        }
    }

    pub fn add(&mut self, book: &str, verses: usize) {
        self.total += verses;
        match self.per_book.iter_mut().find(|b| b.book == book) {
            Some(entry) => entry.verses += verses,
            None => self.per_book.push(BookCount {
                book: book.to_string(),
                verses,
            }),
        }
    }
}
