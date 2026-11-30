//! Pure label, ordering and clamp decisions. No egui, no IO.

use metanoia_core::canon;
use metanoia_state::Passage;

/// Accessible label for a verse row. The verse text is exposed separately as the node value.
pub fn verse_label(number: u16) -> String {
    format!("Verse {number}")
}

/// Display name for a canonical book name (`"SongofSolomon"` -> `"Song of Solomon"`).
/// Unknown names are shown as they are.
pub fn book_display_name(name: &str) -> String {
    canon::find_book(name).map_or_else(|| name.to_string(), |b| b.display_name())
}

/// Short witness name for titles: composites and shipped witnesses by name, other ids as
/// they are.
pub fn witness_short(id: &str) -> String {
    if let Some(label) = crate::catalog::composite_label(id) {
        return label.to_string();
    }
    match id {
        "eng-web" => "WEB",
        "eng-lxxe" => "Brenton",
        "grc-rp2018" => "Byzantine",
        "grc-swete" => "Swete",
        other => other,
    }
    .to_string()
}

/// `"John 3 (Greek Bible)"`, or `"John 3:16 (WEB)"` when a verse is selected.
pub fn passage_title(passage: &Passage) -> String {
    let book = book_display_name(&passage.book);
    let witness = witness_short(&passage.version);
    match passage.verse {
        Some(v) => format!("{book} {}:{v} ({witness})", passage.chapter),
        None => format!("{book} {} ({witness})", passage.chapter),
    }
}

/// Clamps a chapter number into `1..=count`. A book with no known count is treated as one chapter.
pub fn clamp_chapter(chapter: u16, count: Option<u16>) -> u16 {
    let max = count.unwrap_or(1).max(1);
    chapter.clamp(1, max)
}

/// Text shown after the chapter picker, e.g. `"of 21"`.
pub fn chapter_of_label(count: Option<u16>) -> String {
    match count {
        Some(n) => format!("of {n}"),
        None => String::new(),
    }
}

/// Sorts book names into canonical order. Names the core table does not know go last, by name.
pub fn book_order(names: &[String]) -> Vec<String> {
    let mut keyed: Vec<(u32, String)> = names
        .iter()
        .map(|name| {
            let key = canon::find_book(name).map_or(u32::MAX, |b| b.canonical_order());
            (key, name.clone())
        })
        .collect();
    keyed.sort();
    keyed.into_iter().map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verse_label_is_stable() {
        assert_eq!(verse_label(16), "Verse 16");
        assert_eq!(verse_label(1), "Verse 1");
    }

    #[test]
    fn clamp_chapter_bounds() {
        assert_eq!(clamp_chapter(0, Some(21)), 1);
        assert_eq!(clamp_chapter(3, Some(21)), 3);
        assert_eq!(clamp_chapter(99, Some(21)), 21);
        assert_eq!(clamp_chapter(5, None), 1);
        assert_eq!(clamp_chapter(5, Some(0)), 1);
    }

    #[test]
    fn chapter_of_label_shows_count() {
        assert_eq!(chapter_of_label(Some(21)), "of 21");
        assert_eq!(chapter_of_label(None), "");
    }

    #[test]
    fn book_order_follows_canon_and_puts_unknown_last() {
        let names = vec![
            "Revelation".to_string(),
            "Zzz Unknown".to_string(),
            "Genesis".to_string(),
            "John".to_string(),
        ];
        let ordered = book_order(&names);
        assert_eq!(ordered.first().map(String::as_str), Some("Genesis"));
        let john = ordered.iter().position(|n| n == "John");
        let rev = ordered.iter().position(|n| n == "Revelation");
        assert!(john < rev, "John comes before Revelation");
        assert_eq!(ordered.last().map(String::as_str), Some("Zzz Unknown"));
    }

    #[test]
    fn passage_title_with_and_without_verse() {
        let p = Passage::new("greek-bible", "John", 3, None);
        assert_eq!(passage_title(&p), "John 3 (Greek Bible)");
        let p = Passage::new("eng-web", "John", 3, Some(16));
        assert_eq!(passage_title(&p), "John 3:16 (WEB)");
        let p = Passage::new("grc-unknown", "John", 3, None);
        assert_eq!(passage_title(&p), "John 3 (grc-unknown)");
    }
}
