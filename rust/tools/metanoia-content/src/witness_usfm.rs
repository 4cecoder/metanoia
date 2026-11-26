//! Generalized USFM witness importer (the v2 successor to `web.rs` and the
//! USFM path of `brenton.rs`). Reads an extracted eBible USFM directory and
//! writes one witness into a v2 corpus DB, keeping `\w` Strong's numbers as
//! token strongs.
//!
//! Canonical keys: Brenton is already LXX-numbered, so its keys are its own
//! numbering. WEB is MT-numbered; its Psalms are mapped to LXX numbering with
//! [`mt_psalm_to_lxx`]. WEB Psalms whose LXX chapter is ambiguous (MT 9, 10,
//! 114, 115, 116, 147) are skipped and reported, not guessed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use metanoia_core::canon;

use crate::corpus::{self, Token, VerseRecord, WitnessCounts, WitnessSpec};
use crate::error::{io_err, ContentError, Result};
use crate::usfm::parse_usfm_tokens;

/// Which eBible USFM witness is being imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsfmSource {
    Web,
    Brenton,
}

/// USFM code -> canonical work. Shared by both witnesses (OT, deuterocanon,
/// Brenton-or-WEB NT). Source-specific rows are appended in [`books`].
const SHARED_BOOKS: &[(&str, &str)] = &[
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
    ("JOB", "Job"),
    ("PSA", "Psalms"),
    ("PRO", "Proverbs"),
    ("ECC", "Ecclesiastes"),
    ("SNG", "SongofSolomon"),
    ("ISA", "Isaiah"),
    ("JER", "Jeremiah"),
    ("LAM", "Lamentations"),
    ("EZK", "Ezekiel"),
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
    ("WIS", "Wisdom"),
    ("SIR", "Sirach"),
    ("BAR", "Baruch"),
    ("1MA", "1Maccabees"),
    ("2MA", "2Maccabees"),
    ("1ES", "1Esdras"),
    ("3MA", "3Maccabees"),
    ("4MA", "4Maccabees"),
    ("MAN", "PrayerofManasseh"),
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

const WEB_ONLY: &[(&str, &str)] = &[
    ("EST", "Esther"),
    ("DAN", "Daniel"),
    ("PS2", "Psalm151"),
    ("2ES", "4Ezra"),
];

// DAG (Greek Daniel) and ESG (Greek Esther) are not keyed for WEB: they would
// duplicate the MT Daniel and Esther units. They are reported as unmapped.

const BRENTON_ONLY: &[(&str, &str)] = &[
    ("ESG", "Esther"),
    ("DAG", "Daniel"),
    ("SUS", "Susanna"),
    ("BEL", "Bel"),
    ("LJE", "LetterofJeremiah"),
];

impl UsfmSource {
    /// The witness row written for this source.
    pub fn spec(self) -> WitnessSpec {
        match self {
            UsfmSource::Web => WitnessSpec {
                id: "eng-web".to_string(),
                name: "World English Bible (WEB)".to_string(),
                language: "eng".to_string(),
                script: "Latn".to_string(),
                edition: "WEB, eBible eng-web_usfm".to_string(),
                source_url: "https://eBible.org/Scriptures/eng-web_usfm.zip".to_string(),
                license: "Public Domain".to_string(),
                attribution: "World English Bible, public domain (eBible.org copyright page). \
                    \"World English Bible\" is a trademark of eBible.org: changed text must not be called WEB."
                    .to_string(),
            },
            UsfmSource::Brenton => WitnessSpec {
                id: "eng-lxxe".to_string(),
                name: "Brenton's English Septuagint (LXXE)".to_string(),
                language: "eng".to_string(),
                script: "Latn".to_string(),
                edition: "Brenton 1851, eBible eng-Brenton_usfm".to_string(),
                source_url: "https://ebible.org/Scriptures/eng-Brenton_usfm.zip".to_string(),
                license: "Public Domain".to_string(),
                attribution: "Sir Lancelot C. L. Brenton, The Septuagint with Apocrypha: Greek and English \
                    (1851), public domain. Digital text from eBible.org."
                    .to_string(),
            },
        }
    }

    /// Code -> work table for this source.
    pub fn books(self) -> Vec<(&'static str, &'static str)> {
        let extra = match self {
            UsfmSource::Web => WEB_ONLY,
            UsfmSource::Brenton => BRENTON_ONLY,
        };
        SHARED_BOOKS.iter().chain(extra.iter()).copied().collect()
    }

    fn work_for_code(self, code: &str) -> Option<&'static str> {
        let extra = match self {
            UsfmSource::Web => WEB_ONLY,
            UsfmSource::Brenton => BRENTON_ONLY,
        };
        SHARED_BOOKS
            .iter()
            .chain(extra.iter())
            .find(|(c, _)| *c == code)
            .map(|(_, w)| *w)
    }
}

/// MT (WEB) Psalm chapter -> LXX (Brenton) chapter. `None` when the LXX
/// chapter cannot be decided chapter-wide (MT 9-10 -> LXX 9, MT 114-116 -> LXX
/// 113-114/115, MT 147 -> LXX 146-147).
pub fn mt_psalm_to_lxx(chapter: u32) -> Option<u32> {
    match chapter {
        1..=8 => Some(chapter),
        9 | 10 | 114 | 115 | 116 | 147 => None,
        11..=113 | 117..=146 => Some(chapter - 1),
        148..=150 => Some(chapter),
        _ => None,
    }
}

/// Outcome of one USFM witness import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsfmReport {
    pub counts: WitnessCounts,
    /// `(chapters, verses)` per canonical work, in key order.
    pub per_book: BTreeMap<String, (usize, usize)>,
    /// Files whose `\id` code is not mapped for this source.
    pub unmapped_files: Vec<String>,
    /// MT Psalm chapters skipped because their LXX chapter is ambiguous.
    pub skipped_psalms: Vec<u32>,
    /// Chapters dropped because another file carries the same text under its own key.
    pub skipped_duplicates: Vec<String>,
}

fn sorted_files(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Err(ContentError::NotADirectory(dir.display().to_string()));
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(io_err(dir))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    Ok(files)
}

/// Where one native chapter of a book lands in the canonical keys.
/// `None` = not keyed (ambiguous WEB Psalm chapter).
fn route(source: UsfmSource, work: &'static str, chapter: u32) -> Option<(&'static str, u32)> {
    if work == "Baruch" && source == UsfmSource::Web && chapter == 6 {
        // WEB puts the Letter of Jeremiah in Baruch 6; Brenton has it as its own book.
        return Some(("LetterofJeremiah", 1));
    }
    if work != "Psalms" {
        return Some((work, chapter));
    }
    match source {
        UsfmSource::Brenton if chapter == 151 => Some(("Psalm151", 1)),
        UsfmSource::Brenton => Some(("Psalms", chapter)),
        UsfmSource::Web => mt_psalm_to_lxx(chapter).map(|lxx| ("Psalms", lxx)),
    }
}

/// Native label for `native_ref`: the book as the witness numbers it.
fn native_label(native_work: &str) -> String {
    match canon::find_book(native_work) {
        Some(book) => book.display_name(),
        None => native_work.to_string(),
    }
}

/// Import every `*.usfm` file of `dir` as the `source` witness into the v2 DB at `db_path`.
pub fn import_usfm_dir(dir: &Path, db_path: &Path, source: UsfmSource) -> Result<UsfmReport> {
    let mut records: Vec<VerseRecord> = Vec::new();
    let mut chapters_by_work: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut verses_by_work: BTreeMap<String, usize> = BTreeMap::new();
    let mut unmapped_files = Vec::new();
    let mut skipped_psalms: BTreeSet<u32> = BTreeSet::new();
    let mut skipped_duplicates: BTreeSet<String> = BTreeSet::new();

    for path in sorted_files(dir)? {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if !name.to_lowercase().ends_with(".usfm") {
            continue;
        }
        let raw = std::fs::read(&path).map_err(io_err(&path))?;
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let code = match crate::re!(r"(?m)^\\id\s+([A-Za-z0-9]+)").captures(&raw) {
            Some(caps) => caps[1].to_uppercase(),
            None => {
                unmapped_files.push(name);
                continue;
            }
        };
        let Some(native_work) = source.work_for_code(&code) else {
            unmapped_files.push(name);
            continue;
        };
        let label = native_label(native_work);

        for chapter in parse_usfm_tokens(&raw) {
            // Brenton's EZR file is LXX 2 Esdras: chapters 11-23 are Nehemiah 1-13,
            // which the NEH file already carries.
            if source == UsfmSource::Brenton && code == "EZR" && chapter.chapter > 10 {
                skipped_duplicates
                    .insert("EZR 11-23 (Nehemiah 1-13, imported from NEH)".to_string());
                continue;
            }
            for verse in chapter.verses {
                let Some((work, key_chapter)) = route(source, native_work, chapter.chapter) else {
                    skipped_psalms.insert(chapter.chapter);
                    continue;
                };
                let tokens: Vec<Token> = verse
                    .tokens
                    .into_iter()
                    .map(|t| Token {
                        surface: t.surface,
                        lemma: None,
                        morph: None,
                        strongs: t.strongs,
                        gloss: None,
                    })
                    .collect();
                records.push(VerseRecord {
                    work: work.to_string(),
                    chapter: key_chapter,
                    verse: verse.verse,
                    native_ref: format!("{label} {}:{}", chapter.chapter, verse.verse),
                    text: verse.text,
                    tokens,
                });
                chapters_by_work
                    .entry(work.to_string())
                    .or_default()
                    .insert(key_chapter);
                *verses_by_work.entry(work.to_string()).or_insert(0) += 1;
            }
        }
    }

    let spec = source.spec();
    let mut conn = corpus::open_v2(db_path)?;
    let counts = corpus::replace_witness(&mut conn, &spec, &records)?;
    let per_book = chapters_by_work
        .into_iter()
        .map(|(work, chapters)| {
            let verses = verses_by_work.get(&work).copied().unwrap_or(0);
            (work, (chapters.len(), verses))
        })
        .collect();
    Ok(UsfmReport {
        counts,
        per_book,
        unmapped_files,
        skipped_psalms: skipped_psalms.into_iter().collect(),
        skipped_duplicates: skipped_duplicates.into_iter().collect(),
    })
}
