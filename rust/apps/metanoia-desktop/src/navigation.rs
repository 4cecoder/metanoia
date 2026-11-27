//! Quick jump and chapter navigation logic, with no egui: the "Go to" box, the Books
//! popover's targets and the book order used by Cmd/Ctrl+Up and Down. Kept pure so the
//! rules are unit-tested directly.

use metanoia_core::reference::{parse_quick_jump, suggest_books, ReferenceError};
use metanoia_state::{Action, Passage, State};

/// Most suggestions the "Go to" list shows at once.
pub const MAX_SUGGESTIONS: usize = 8;

/// Actions that take the reader to a quick-jump target in the current witness. A verse
/// target also selects that verse. Errors carry the parser's message.
pub fn jump_actions(state: &State, input: &str) -> Result<Vec<Action>, ReferenceError> {
    let target = parse_quick_jump(input)?;
    let chapter = u16::try_from(target.chapter).unwrap_or(u16::MAX);
    let verse = target.verse.and_then(|v| u16::try_from(v).ok());
    let passage = Passage::new(&state.passage.version, &target.book, chapter, verse);
    Ok(match verse {
        Some(v) => vec![Action::OpenVerse { passage, verse: v }],
        None => vec![Action::Navigate { passage }],
    })
}

/// Navigation to chapter 1 of the best-matching book for `input`, or `None` when nothing
/// matches. Used when Enter is pressed on text that is not a complete reference.
pub fn best_book_actions(state: &State, input: &str) -> Option<Vec<Action>> {
    let best = suggest_books(input, 1).into_iter().next()?;
    Some(vec![Action::Navigate {
        passage: Passage::new(&state.passage.version, best.book, 1, None),
    }])
}

/// `input` with its book replaced by `book`, keeping a trailing chapter and verse when
/// `input` has one (`"gen 3:4"` + `"Exodus"` gives `"Exodus 3:4"`).
pub fn with_book(input: &str, book: &str) -> String {
    let location = input
        .split_whitespace()
        .last()
        .filter(|t| t.starts_with(|c: char| c.is_ascii_digit()));
    match location {
        Some(loc) => format!("{book} {loc}"),
        None => book.to_string(),
    }
}

/// The book `delta` places away from `book` in `order` (Orthodox order). `None` at either
/// end of the canon, or when `book` is not in `order`.
pub fn neighbour_book(order: &[String], book: &str, delta: i32) -> Option<String> {
    let i = order.iter().position(|b| b == book)?;
    let j = i.checked_add_signed(delta.signum() as isize)?;
    order.get(j).cloned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;

    fn order() -> Vec<String> {
        ["Malachi", "Matthew", "Mark"].map(String::from).to_vec()
    }

    #[test]
    fn neighbour_book_steps_and_stops_at_the_ends() {
        let o = order();
        assert_eq!(neighbour_book(&o, "Malachi", 1).as_deref(), Some("Matthew"));
        assert_eq!(
            neighbour_book(&o, "Matthew", -1).as_deref(),
            Some("Malachi")
        );
        assert_eq!(neighbour_book(&o, "Malachi", -1), None);
        assert_eq!(neighbour_book(&o, "Mark", 1), None);
        assert_eq!(neighbour_book(&o, "Nope", 1), None);
    }

    #[test]
    fn with_book_keeps_a_trailing_location() {
        assert_eq!(with_book("gen 3:4", "Exodus"), "Exodus 3:4");
        assert_eq!(with_book("Gen 3", "Exodus"), "Exodus 3");
        assert_eq!(with_book("Gen", "Exodus"), "Exodus");
    }
}
