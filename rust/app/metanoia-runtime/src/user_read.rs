//! Reads from `user.db` for the worker pool. Most reads go through `UserDb`;
//! the queries it does not expose (all notes, all highlights, reading days) use
//! a plain read-only connection.

use std::collections::BTreeMap;

use metanoia_core::stats::{current_streak, longest_streak, month_cutoff, week_cutoff, DAY_MILLIS};
use metanoia_db::user::UserDb;
use metanoia_state::{
    BookCount, BookmarkEntry, ChapterAnnotations, ChapterCount, HighlightEntry, LibraryCounts,
    LibraryData, NoteSummary, Passage, ReadingHabits, StatsSummary,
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
        week_reads: week_buckets(
            &user
                .reads_per_day(today.saturating_sub(6).saturating_mul(DAY_MILLIS))
                .map_err(err)?,
            today,
        ),
        habits: {
            let slots = user.reads_by_weekday_hour().map_err(err)?;
            ReadingHabits {
                weekday_reads: habit_totals(&slots, |(weekday, _, _)| *weekday),
                hour_reads: habit_totals(&slots, |(_, hour, _)| *hour),
            }
        },
        library: LibraryCounts {
            bookmarks: user.table_row_count("bookmarks").map_err(err)?,
            highlights: user.table_row_count("highlights").map_err(err)?,
            notes: user.table_row_count("notes").map_err(err)?,
            favorites: user.table_row_count("lexical_favorites").map_err(err)?,
            vocab: user.table_row_count("vocab_list").map_err(err)?,
        },
    })
}

/// Reads per day for the seven days ending at `today` (an epoch day), oldest first.
/// `per_day` holds `(epoch day, count)` pairs; days outside the window are ignored.
pub(crate) fn week_buckets(per_day: &[(i64, i64)], today: i64) -> [i64; 7] {
    let mut out = [0; 7];
    for &(day, count) in per_day {
        let offset = today - day;
        if (0..7).contains(&offset) {
            out[(6 - offset) as usize] = count;
        }
    }
    out
}

/// Sums `(weekday, hour, count)` rows into `N` buckets chosen by `key`. Out-of-range keys are dropped.
fn habit_totals<const N: usize>(
    rows: &[(i64, i64, i64)],
    key: impl Fn(&(i64, i64, i64)) -> i64,
) -> [i64; N] {
    let mut out = [0; N];
    for row in rows {
        if let Ok(index) = usize::try_from(key(row)) {
            if let Some(slot) = out.get_mut(index) {
                *slot += row.2;
            }
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::{habit_totals, week_buckets};

    #[test]
    fn week_buckets_place_today_last_and_drop_old_days() {
        let per_day = [(10, 4), (16, 2), (17, 9), (3, 5)];
        // Window is days 10..=16 with 16 as today: day 10 lands first, day 16 last.
        assert_eq!(week_buckets(&per_day, 16), [4, 0, 0, 0, 0, 0, 2]);
        assert_eq!(week_buckets(&[], 16), [0; 7]);
    }

    #[test]
    fn habit_totals_sum_by_weekday_and_by_hour() {
        let rows = [(4, 0, 1), (5, 13, 2), (5, 9, 3)];
        assert_eq!(habit_totals::<7>(&rows, |r| r.0), [0, 0, 0, 0, 1, 5, 0]);
        let by_hour = habit_totals::<24>(&rows, |r| r.1);
        assert_eq!(by_hour[0], 1);
        assert_eq!(by_hour[9], 3);
        assert_eq!(by_hour[13], 2);
    }
}
