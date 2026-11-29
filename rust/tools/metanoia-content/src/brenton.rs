//! Brenton 1851 Septuagint (LXXE) importer: a port of
//! `import_brenton_septuagint.py`. Reads an extracted eBible `*.htm` directory.

use std::path::Path;

use crate::db::{self, VerseRow};
use crate::error::{io_err, ContentError, Result};
use crate::html::parse_chapter;
use crate::summary::Summary;

pub const VERSION: &str = "LXXE";
pub const VERSION_NAME: &str = "Brenton's English Septuagint (1851)";

/// (Metanoia book, eBible code, chapter count accepted).
pub const BOOK_MAP: &[(&str, &str, u32)] = &[
    ("Genesis", "GEN", 50),
    ("Exodus", "EXO", 40),
    ("Leviticus", "LEV", 27),
    ("Numbers", "NUM", 36),
    ("Deuteronomy", "DEU", 34),
    ("Joshua", "JOS", 24),
    ("Judges", "JDG", 21),
    ("Ruth", "RUT", 4),
    ("1Samuel", "1SA", 31),
    ("2Samuel", "2SA", 24),
    ("1Kings", "1KI", 22),
    ("2Kings", "2KI", 25),
    ("1Chronicles", "1CH", 29),
    ("2Chronicles", "2CH", 36),
    ("Ezra", "EZR", 10),
    ("Nehemiah", "NEH", 13),
    ("Esther", "ESG", 10),
    ("Job", "JOB", 42),
    // PSA151 deliberately skipped (see import_brenton_septuagint.py).
    ("Psalms", "PSA", 150),
    ("Proverbs", "PRO", 31),
    ("Ecclesiastes", "ECC", 12),
    ("SongofSolomon", "SNG", 8),
    ("Isaiah", "ISA", 66),
    ("Jeremiah", "JER", 52),
    ("Lamentations", "LAM", 5),
    ("Ezekiel", "EZK", 48),
    ("Daniel", "DAG", 12),
    ("Hosea", "HOS", 14),
    ("Joel", "JOL", 3),
    ("Amos", "AMO", 9),
    ("Obadiah", "OBA", 1),
    ("Jonah", "JON", 4),
    ("Micah", "MIC", 7),
    ("Nahum", "NAM", 3),
    ("Habakkuk", "HAB", 3),
    ("Zephaniah", "ZEP", 3),
    ("Haggai", "HAG", 2),
    ("Zechariah", "ZEC", 14),
    ("Malachi", "MAL", 3),
    ("Tobit", "TOB", 14),
    ("Judith", "JDT", 16),
    ("Wisdom", "WIS", 19),
    ("Sirach", "SIR", 51),
    ("Baruch", "BAR", 5),
    ("1Maccabees", "1MA", 16),
    ("2Maccabees", "2MA", 15),
];

/// Import every chapter listed in [`BOOK_MAP`] from `src` (a directory of
/// `CODENN.htm` / `CODENNN.htm` files). Missing chapters are reported in
/// `Summary::missing`, not treated as errors.
pub fn import_brenton_dir(src: &Path, db_path: &Path) -> Result<Summary> {
    if !src.is_dir() {
        return Err(ContentError::NotADirectory(src.display().to_string()));
    }
    let mut summary = Summary::new(VERSION, db_path.to_path_buf());
    let mut rows: Vec<VerseRow> = Vec::new();

    for (book, code, chapters) in BOOK_MAP {
        let mut book_verses = 0;
        for chapter in 1..=*chapters {
            let mut fname = format!("{code}{chapter:02}.htm");
            if !src.join(&fname).is_file() {
                let padded = format!("{code}{chapter:03}.htm");
                if src.join(&padded).is_file() {
                    fname = padded;
                } else {
                    summary.missing.push(fname);
                    continue;
                }
            }
            let path = src.join(&fname);
            let html = std::fs::read_to_string(&path).map_err(io_err(&path))?;
            for (verse, text) in parse_chapter(&html)? {
                rows.push(VerseRow {
                    book: (*book).to_string(),
                    chapter,
                    verse,
                    text,
                    version: VERSION.to_string(),
                });
                book_verses += 1;
            }
        }
        summary.add(book, book_verses);
    }

    let mut conn = db::open(db_path)?;
    db::replace_version(&mut conn, VERSION, VERSION_NAME, &rows)?;
    Ok(summary)
}
