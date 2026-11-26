//! Reads from `user.db` for the worker pool. Most reads go through `UserDb`;
//! the queries it does not expose (all notes, all highlights, reading days) use
//! a plain read-only connection.

use std::collections::BTreeMap;

use metanoia_core::stats::{current_streak, longest_streak, month_cutoff, week_cutoff, DAY_MILLIS};
use metanoia_db::user::UserDb;
use metanoia_state::{
    BookCount, BookmarkEntry, ChapterAnnotations, ChapterCount, HighlightEntry, LibraryData,
    NoteSummary, Passage, StatsSummary,
};
use rusqlite::{params, Connection, Row};

use crate::index::to_u16;

/// How many rows the "most read" lists on the stats tab show.
const TOP_N: usize = 5;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Highlights, notes and bookmarks for the chapter of `passage`.
pub(crate) fn chapter_annotations(
    user: &UserDb,
    raw: &Connection,
    passage: &Passage,
) -> Result<ChapterAnnotations, String> {
    let book = passage.book.as_str();
    let chapter = u32::from(passage.chapter);
    let highlights = user
        .highlights(book, chapter)
        .map_err(err)?
        .into_iter()
        .map(|(verse, color)| (to_u16(verse), color))
        .collect();

    let mut notes: BTreeMap<u16, Vec<NoteSummary>> = BTreeMap::new();
    let mut stmt = raw
        .prepare(&format!(
            "{NOTE_SELECT} WHERE book = ?1 AND chapter = ?2 ORDER BY created_at DESC, id DESC"
        ))
        .map_err(err)?;
    let rows = stmt
        .query_map(params![book, i64::from(chapter)], note_row)
        .map_err(err)?;
    for note in rows {
        let note = note.map_err(err)?;
        notes.entry(note.verse).or_default().push(note);
    }

    let mut bookmarks = BTreeMap::new();
    for b in user.bookmarks().map_err(err)? {
        if b.book == book && b.chapter == chapter {
            bookmarks.entry(to_u16(b.verse)).or_insert(b.id);
        }
    }
    Ok(ChapterAnnotations {
        highlights,
        notes,
        bookmarks,
    })
}

const NOTE_SELECT: &str = "SELECT id, book, chapter, verse, content, created_at FROM notes";

fn note_row(r: &Row<'_>) -> rusqlite::Result<NoteSummary> {
    Ok(NoteSummary {
        id: r.get(0)?,
        book: r.get(1)?,
        chapter: to_u16(r.get::<_, i64>(2)?),
        verse: to_u16(r.get::<_, i64>(3)?),
        content: r.get(4)?,
        created_at: r.get(5)?,
    })
}

/// Every note in the Bible, newest first.
pub(crate) fn all_notes(raw: &Connection) -> Result<Vec<NoteSummary>, String> {
    let mut stmt = raw
        .prepare(&format!("{NOTE_SELECT} ORDER BY created_at DESC, id DESC"))
        .map_err(err)?;
    let rows = stmt.query_map([], note_row).map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// Bookmarks (oldest first, as stored) and highlights (most recently changed first).
pub(crate) fn library(user: &UserDb, raw: &Connection) -> Result<LibraryData, String> {
    let bookmarks = user
        .bookmarks()
        .map_err(err)?
        .into_iter()
        .map(|b| BookmarkEntry {
            id: b.id,
            book: b.book,
            chapter: to_u16(b.chapter),
            verse: to_u16(b.verse),
            note: b.note,
            created_at: b.created_at,
        })
        .collect();

    let mut stmt = raw
        .prepare("SELECT book, chapter, verse, color FROM highlights ORDER BY rowid DESC")
        .map_err(err)?;
    let highlights = stmt
        .query_map([], |r| {
            Ok(HighlightEntry {
                book: r.get(0)?,
                chapter: to_u16(r.get::<_, i64>(1)?),
                verse: to_u16(r.get::<_, i64>(2)?),
                color: r.get(3)?,
            })
        })
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    Ok(LibraryData {
        bookmarks,
        highlights,
    })
}

/// Reading totals, streaks (from distinct reading days) and top lists.
pub(crate) fn stats(user: &UserDb, raw: &Connection, now_ms: i64) -> Result<StatsSummary, String> {
    let per_book = user.read_chapter_counts().map_err(err)?;
    let chapters_read: u32 = per_book.values().sum();
    let days = reading_days_desc(raw)?;
    let today = now_ms.div_euclid(DAY_MILLIS);

    Ok(StatsSummary {
        total_reads: user.reading_event_count_since(i64::MIN).map_err(err)?,
        chapters_read,
        books_read: u32::try_from(per_book.len()).unwrap_or(u32::MAX),
        current_streak_days: current_streak(&days, today),
        longest_streak_days: longest_streak(&days),
        reads_last_7_days: user
            .reading_event_count_since(week_cutoff(now_ms))
            .map_err(err)?,
        reads_last_30_days: user
            .reading_event_count_since(month_cutoff(now_ms))
            .map_err(err)?,
        most_read_books: user
            .most_read_books(TOP_N)
            .map_err(err)?
            .into_iter()
            .map(|(book, count)| BookCount { book, count })
            .collect(),
        hot_chapters: user
            .hot_chapters(TOP_N)
            .map_err(err)?
            .into_iter()
            .map(|h| ChapterCount {
                book: h.book,
                chapter: to_u16(h.chapter),
                count: h.count,
            })
            .collect(),
        first_read_ms: user.first_read_timestamp().map_err(err)?,
    })
}

/// Distinct epoch days with a reading event, newest first.
fn reading_days_desc(raw: &Connection) -> Result<Vec<i64>, String> {
    let mut stmt = raw
        .prepare(
            "SELECT DISTINCT timestamp / 86400000 AS day FROM reading_events \
             ORDER BY day DESC",
        )
        .map_err(err)?;
    let rows = stmt.query_map([], |r| r.get::<_, i64>(0)).map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}
