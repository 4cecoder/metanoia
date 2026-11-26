#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use metanoia_tts::chunk::{split_sentences, split_units, DEFAULT_MAX_CHARS};

#[test]
fn empty_and_blank_text_yield_no_units() {
    assert!(split_units("", 100).is_empty());
    assert!(split_units("   \n\t ", 100).is_empty());
}

#[test]
fn short_text_is_one_unit() {
    assert_eq!(
        split_units("In the beginning was the Word.", 100),
        vec!["In the beginning was the Word."]
    );
}

#[test]
fn whitespace_is_collapsed() {
    assert_eq!(
        split_units("  God  so\nloved\tthe world. ", 100),
        vec!["God so loved the world."]
    );
}

#[test]
fn sentences_split_on_terminal_punctuation() {
    assert_eq!(
        split_sentences("Look up. Why? Because it is dusty! Ok."),
        vec!["Look up.", "Why?", "Because it is dusty!", "Ok."]
    );
}

#[test]
fn closing_quotes_stay_with_their_sentence() {
    assert_eq!(
        split_sentences("He said \"I am the way.\" Then he left."),
        vec!["He said \"I am the way.\"", "Then he left."]
    );
}

#[test]
fn decimal_numbers_do_not_split() {
    assert_eq!(
        split_sentences("Pi is 3.14 roughly."),
        vec!["Pi is 3.14 roughly."]
    );
}

#[test]
fn sentences_pack_greedily_under_the_limit() {
    let units = split_units("One. Two. Three. Four.", 12);
    assert_eq!(units, vec!["One. Two.", "Three. Four."]);
}

#[test]
fn no_unit_exceeds_the_limit_and_nothing_is_lost() {
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor \
                incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud \
                exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat.";
    for max in [20usize, 40, 80] {
        let units = split_units(text, max);
        assert!(units.len() > 1);
        for u in &units {
            assert!(u.chars().count() <= max, "{u:?} longer than {max}");
        }
        let rejoined = units.join(" ");
        assert_eq!(
            rejoined.split_whitespace().collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
    }
}

#[test]
fn overlong_sentence_splits_on_word_boundaries() {
    let units = split_units("alpha beta gamma delta epsilon", 12);
    assert_eq!(units, vec!["alpha beta", "gamma delta", "epsilon"]);
}

#[test]
fn overlong_word_is_hard_split_on_char_boundaries() {
    let units = split_units("ααααααααα", 4);
    assert_eq!(units, vec!["αααα", "αααα", "α"]);
}

#[test]
fn default_limit_is_positive_and_used_by_helper() {
    let long = "word ".repeat(200);
    for u in split_units(&long, DEFAULT_MAX_CHARS) {
        assert!(u.chars().count() <= DEFAULT_MAX_CHARS);
    }
}

#[test]
fn zero_limit_is_treated_as_one() {
    let units = split_units("ab", 0);
    assert_eq!(units, vec!["a", "b"]);
}
