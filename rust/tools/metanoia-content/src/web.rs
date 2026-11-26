//! WEB importer: a port of `import_web.py`. Two sources: the eBible USFM
//! directory (default shape) and a Fedora-style per-book JSON directory.

use std::path::Path;

use crate::db::{self, VerseRow};
use crate::error::{io_err, ContentError, Result};
use crate::json_book;
use crate::summary::Summary;
use crate::usfm::parse_usfm;

pub const VERSION: &str = "WEB";
pub const VERSION_NAME: &str = "World English Bible (WEB, 2020 stable, PD)";

/// USFM book code -> Metanoia book name (`"__skip__"` = not a book).
pub const USFM_CODE_TO_BOOK: &[(&str, &str)] = &[
    ("GEN", "Genesis"),
    ("EXO", "Exodus"),
    ("LEV", "Leviticus"),
    ("NUM", "Numbers"),
    ("DEU", "Deuteronomy"),
    ("JOS", "Joshua"),
    ("JDG", "Judges"),
    ("RUT", "Ruth"),
    ("1SA", "1Samuel"),
    ("2SA", "2Samuel"),
    ("1KI", "1Kings"),
    ("2KI", "2Kings"),
    ("1CH", "1Chronicles"),
    ("2CH", "2Chronicles"),
    ("EZR", "Ezra"),
    ("NEH", "Nehemiah"),
    ("EST", "Esther"),
    ("JOB", "Job"),
    ("PSA", "Psalms"),
    ("PRO", "Proverbs"),
    ("ECC", "Ecclesiastes"),
    ("SNG", "SongofSolomon"),
    ("ISA", "Isaiah"),
    ("JER", "Jeremiah"),
    ("LAM", "Lamentations"),
    ("EZK", "Ezekiel"),
    ("DAN", "Daniel"),
    ("HOS", "Hosea"),
    ("JOL", "Joel"),
    ("AMO", "Amos"),
    ("OBA", "Obadiah"),
    ("JON", "Jonah"),
    ("MIC", "Micah"),
    ("NAM", "Nahum"),
    ("HAB", "Habakkuk"),
    ("ZEP", "Zephaniah"),
    ("HAG", "Haggai"),
    ("ZEC", "Zechariah"),
    ("MAL", "Malachi"),
    ("TOB", "Tobit"),
    ("JDT", "Judith"),
    ("ESG", "Esther"),
    ("DAG", "Daniel"),
    ("WIS", "Wisdom"),
    ("SIR", "Sirach"),
    ("BAR", "Baruch"),
    ("1MA", "1Maccabees"),
    ("2MA", "2Maccabees"),
    ("GLO", "__skip__"),
    ("MAT", "Matthew"),
    ("MRK", "Mark"),
    ("LUK", "Luke"),
    ("JHN", "John"),
    ("ACT", "Acts"),
    ("ROM", "Romans"),
    ("1CO", "1Corinthians"),
    ("2CO", "2Corinthians"),
    ("GAL", "Galatians"),
    ("EPH", "Ephesians"),
    ("PHP", "Philippians"),
    ("COL", "Colossians"),
    ("1TH", "1Thessalonians"),
    ("2TH", "2Thessalonians"),
    ("1TI", "1Timothy"),
    ("2TI", "2Timothy"),
    ("TIT", "Titus"),
    ("PHM", "Philemon"),
    ("HEB", "Hebrews"),
    ("JAS", "James"),
    ("1PE", "1Peter"),
    ("2PE", "2Peter"),
    ("1JN", "1John"),
    ("2JN", "2John"),
    ("3JN", "3John"),
    ("JUD", "Jude"),
    ("REV", "Revelation"),
];

fn book_for_code(code: &str) -> Option<&'static str> {
    USFM_CODE_TO_BOOK
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, b)| *b)
        .filter(|b| *b != "__skip__")
}

fn sorted_entries(dir: &Path) -> Result<Vec<std::path::PathBuf>> {
    if !dir.is_dir() {
        return Err(ContentError::NotADirectory(dir.display().to_string()));
    }
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(io_err(dir))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    Ok(files)
}

/// Import every `*.usfm` file in `dir` (file name -> code, `\id` line overrides).
pub fn import_usfm_dir(dir: &Path, db_path: &Path) -> Result<Summary> {
    let mut summary = Summary::new(VERSION, db_path.to_path_buf());
    let mut rows: Vec<VerseRow> = Vec::new();
    for path in sorted_entries(dir)? {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if !name.to_lowercase().ends_with(".usfm") {
            continue;
        }
        let upper = name.to_uppercase();
        let Some(found) = re!(r"[A-Z0-9]{2,4}").find(&upper) else {
            continue;
        };
        let mut code = found.as_str().to_string();
        let raw = std::fs::read(&path).map_err(io_err(&path))?;
        let raw = String::from_utf8_lossy(&raw).into_owned();
        if let Some(caps) = re!(r"(?m)^\\id\s+([A-Z0-9]+)").captures(&raw) {
            code = caps[1].to_uppercase();
        }
        let Some(book) = book_for_code(&code) else {
            summary.skipped.push(name);
            continue;
        };
        let mut count = 0;
        for chapter in parse_usfm(&raw) {
            for verse in chapter.verses {
                rows.push(VerseRow {
                    book: book.to_string(),
                    chapter: chapter.chapter,
                    verse: verse.verse,
                    text: verse.text,
                    version: VERSION.to_string(),
                });
                count += 1;
            }
        }
        summary.add(book, count);
    }
    let mut conn = db::open(db_path)?;
    db::replace_version(&mut conn, VERSION, VERSION_NAME, &rows)?;
    Ok(summary)
}

/// Import a per-book JSON directory (`Books.json` order, else sorted scan).
pub fn import_json_dir(dir: &Path, db_path: &Path) -> Result<Summary> {
    let mut summary = Summary::new(VERSION, db_path.to_path_buf());
    let mut rows: Vec<VerseRow> = Vec::new();
    for path in json_book::book_files(dir)? {
        let entry = json_book::load_json_book(&path)?;
        let book = entry.name.replace(' ', "");
        let mut count = 0;
        for chapter in &entry.chapters {
            for verse in &chapter.verses {
                rows.push(VerseRow {
                    book: book.clone(),
                    chapter: chapter.chapter,
                    verse: verse.verse,
                    text: verse.text.clone(),
                    version: VERSION.to_string(),
                });
                count += 1;
            }
        }
        summary.add(&book, count);
    }
    let mut conn = db::open(db_path)?;
    db::replace_version(&mut conn, VERSION, VERSION_NAME, &rows)?;
    Ok(summary)
}
