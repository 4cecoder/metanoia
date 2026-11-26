//! Deep-link parsing for `/bible/<book>/<chapter>[/<verse>]`.
//! Port of mobile/app/src/main/java/com/bytecats/metanoia/bible/DeepLink.kt.
//!
//! Takes already-split URI parts (no `Uri` type), so it is pure and testable.
//! The platform layer (Kotlin/JNI) supplies scheme, host and path segments.
//! Malformed input yields `None`; it never panics.

use crate::canon::{book_for_abbreviation, books, BibleBook};
use crate::reference::{Reference, VerseRange};

/// Parse already-split URI parts. Returns `None` for anything malformed.
///
/// Accepted forms:
/// - `metanoia://bible/<book>/<chapter>[/<verse>]` (`bible` is the host)
/// - `http(s)://<any-host>/bible/<book>/<chapter>[/<verse>]` (`bible` is the first segment)
///
/// The host of an https link is deliberately not checked; Android App Link
/// verification handles that at install time.
pub fn parse_parts(
    scheme: Option<&str>,
    host: Option<&str>,
    path_segments: &[&str],
) -> Option<Reference> {
    let rest: &[&str] = match (scheme, host, path_segments.first()) {
        (Some(s), Some(h), _)
            if s.eq_ignore_ascii_case("metanoia") && h.eq_ignore_ascii_case("bible") =>
        {
            path_segments
        }
        (Some(s), _, Some(first))
            if (s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http"))
                && first.eq_ignore_ascii_case("bible") =>
        {
            &path_segments[1..]
        }
        _ => return None,
    };

    let book_segment = rest.first()?;
    let chapter_segment = rest.get(1)?;
    let verse_segment = rest.get(2);

    let book = resolve_book(book_segment)?;

    let chapter: u32 = chapter_segment.parse().ok()?;
    if chapter < 1 || chapter > book.chapters {
        return None;
    }

    let verse = match verse_segment {
        None => None,
        Some(v) => {
            let n: u32 = v.parse().ok()?;
            if n < 1 {
                return None;
            }
            Some(VerseRange { start: n, end: n })
        }
    };

    Some(Reference::new(book.name.clone(), chapter, verse))
}

/// Case-insensitive canonical-name match first, then abbreviation lookup.
fn resolve_book(segment: &str) -> Option<&'static BibleBook> {
    books()
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(segment))
        .or_else(|| {
            let canonical = book_for_abbreviation(segment)?;
            books().iter().find(|b| b.name == canonical)
        })
}
