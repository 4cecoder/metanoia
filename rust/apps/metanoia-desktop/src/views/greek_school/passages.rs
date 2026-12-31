//! Read an uninterrupted passage before exploring one possible division into thoughts.
use egui::{Button, RichText, Role, Ui};
use metanoia_ui::{current_palette, tokens::size};
use serde::Deserialize;
use std::sync::LazyLock;

use super::{button, cards::review_date, row, set_label, Page, Session};

#[derive(Deserialize)]
struct Passage {
    id: String,
    title: String,
    reference: String,
    summary: String,
    units: Vec<Unit>,
}

#[derive(Deserialize)]
struct Unit {
    reference: String,
    greek: String,
    english: String,
    idea: String,
    word: String,
    lemma: String,
    strong: String,
    parse: String,
    clue: String,
    question: String,
    correct: String,
    distractor: String,
    feedback: String,
}

static PASSAGES: LazyLock<Result<Vec<Passage>, serde_json::Error>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../../../data/greek_passages.json"))
});

impl Passage {
    fn key(&self, i: usize) -> String {
        format!("{}:{i}", self.id)
    }

    fn text(&self) -> String {
        self.units
            .iter()
            .map(|u| u.greek.trim())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub(super) fn valid_keys() -> std::collections::BTreeSet<String> {
    PASSAGES
        .iter()
        .flatten()
        .flat_map(|p| (0..p.units.len()).map(|i| p.key(i)))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Screen {
    List,
    Whole(usize),
    Unit(usize, usize, Step),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Step {
    Read,
    Translation,
    Form,
    Practice,
    Feedback(bool),
}

impl Screen {
    pub(super) fn back(self) -> (&'static str, Page) {
        match self {
            Self::List => ("Course", Page::Index),
            Self::Whole(_) => ("Passages", Page::Passages(Self::List)),
            Self::Unit(p, _, Step::Read) => ("Whole passage", Page::Passages(Self::Whole(p))),
            Self::Unit(p, i, step) => {
                let previous = match step {
                    Step::Translation => Step::Read,
                    Step::Form => Step::Translation,
                    _ => Step::Form,
                };
                ("Back", Page::Passages(Self::Unit(p, i, previous)))
            }
        }
    }
}

pub(super) fn review_button(ui: &mut Ui, session: &mut Session) {
    let Ok(passages) = PASSAGES.as_ref() else {
        return;
    };
    let now = jiff::Timestamp::now().as_second();
    let due = passages
        .iter()
        .enumerate()
        .flat_map(|(p, passage)| (0..passage.units.len()).map(move |i| (p, i, passage.key(i))))
        .filter_map(|(p, i, key)| {
            session
                .deck
                .unit_due(&key)
                .filter(|&due| due <= now)
                .map(|due| (due, p, i))
        })
        .min();
    if let Some((_, p, i)) = due {
        if button(ui, "Review a thought unit", true) {
            session.go(Page::Passages(Screen::Unit(p, i, Step::Practice)));
        }
    }
}

pub(super) fn show(ui: &mut Ui, session: &mut Session, screen: Screen) {
    let Ok(passages) = PASSAGES.as_ref() else {
        ui.label("Could not open the bundled Greek passages.");
        return;
    };
    match screen {
        Screen::List => {
            ui.label(RichText::new("Passage study").size(size::XL).strong());
            review_button(ui, session);
            for (p, passage) in passages.iter().enumerate() {
                let count = passage.units.len();
                let completed = (0..count)
                    .filter(|&i| session.deck.unit_completed(&passage.key(i)))
                    .count();
                let detail = format!("{} · {completed}/{count}", passage.reference);
                if row(ui, &passage.title, &detail) {
                    session.go(Page::Passages(Screen::Whole(p)));
                }
            }
        }
        Screen::Whole(p) => {
            let passage = &passages[p];
            ui.label(RichText::new(&passage.title).size(size::XL).strong());
            ui.label(
                RichText::new(passage.text())
                    .size(size::XL)
                    .color(current_palette(ui.ctx()).fg_scripture),
            );
            ui.small("Read straight through. The suggested thought boundaries are one interpretation of the passage.");
            let next =
                (0..passage.units.len()).find(|&i| !session.deck.unit_completed(&passage.key(i)));
            let label = match next {
                Some(0) => "Start with the first thought",
                Some(_) => "Resume passage",
                None => "Read again",
            };
            if next.is_none() {
                ui.label(&passage.summary);
            }
            ui.horizontal_wrapped(|ui| {
                if button(ui, label, true) {
                    session.go(Page::Passages(Screen::Unit(
                        p,
                        next.unwrap_or(0),
                        Step::Read,
                    )));
                }
                if next.is_some_and(|n| n > 0) && button(ui, "From the beginning", false) {
                    session.go(Page::Passages(Screen::Unit(p, 0, Step::Read)));
                }
            });
        }
        Screen::Unit(p, i, step) => {
            let passage = &passages[p];
            let u = &passage.units[i];
            let key = passage.key(i);
            let page = |step| Page::Passages(Screen::Unit(p, i, step));
            let palette = current_palette(ui.ctx());
            ui.small(format!(
                "{}   ·   Thought {} of {}",
                u.reference,
                i + 1,
                passage.units.len()
            ));
            ui.label(
                RichText::new(&u.greek)
                    .size(size::XL)
                    .color(palette.fg_scripture),
            );
            match step {
                Step::Read => {
                    if button(ui, "Reveal translation", true) {
                        session.go(page(Step::Translation));
                    }
                }
                Step::Translation => {
                    ui.label(RichText::new(&u.english).size(size::LG));
                    ui.label(&u.idea);
                    if button(ui, "Explore the grammar", true) {
                        session.go(page(Step::Form));
                    }
                }
                Step::Form => {
                    super::visuals::beside(ui, &u.strong, |ui| {
                        ui.label(
                            RichText::new(&u.word)
                                .size(size::XL)
                                .color(palette.accent_teal),
                        );
                        ui.label(format!("Dictionary form · {}   ·   {}", u.lemma, u.strong));
                        ui.label(RichText::new(&u.parse).strong());
                    });
                    ui.label(&u.clue);
                    if button(ui, "Practice", true) {
                        session.go(page(Step::Practice));
                    }
                }
                Step::Practice => {
                    ui.label(RichText::new(&u.question).size(size::LG).strong());
                    let mut options = [&u.correct, &u.distractor];
                    if (i + p) % 2 == 1 {
                        options.reverse();
                    }
                    for answer in options {
                        let response = ui.add(
                            Button::new(answer.as_str())
                                .wrap()
                                .min_size(egui::vec2(ui.available_width(), 44.0)),
                        );
                        set_label(&response, Role::Button, answer);
                        if response.clicked() {
                            let correct = answer == &u.correct;
                            session.deck.answer_unit(
                                &key,
                                correct,
                                jiff::Timestamp::now().as_second(),
                            );
                            session.go(page(Step::Feedback(correct)));
                        }
                    }
                }
                Step::Feedback(false) => {
                    ui.label(
                        RichText::new("Take another look")
                            .color(palette.gold)
                            .strong(),
                    );
                    ui.label(&u.clue);
                    if button(ui, "Try again", true) {
                        session.go(page(Step::Practice));
                    }
                }
                Step::Feedback(true) => {
                    ui.label(
                        RichText::new(format!("Correct · {}", u.correct))
                            .color(palette.accent_teal)
                            .strong(),
                    );
                    ui.label(&u.feedback);
                    if let Some(date) = session.deck.unit_due(&key).and_then(review_date) {
                        ui.small(format!("Next review · {date}"));
                    }
                    if i + 1 < passage.units.len() {
                        if button(ui, "Next thought", true) {
                            session.go(Page::Passages(Screen::Unit(p, i + 1, Step::Read)));
                        }
                    } else if button(ui, "Read the whole passage", true) {
                        session.go(Page::Passages(Screen::Whole(p)));
                    }
                    review_button(ui, session);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use std::collections::BTreeSet;

    #[test]
    fn units_have_distinct_progress_keys_and_practice() {
        let Ok(passages) = PASSAGES.as_ref() else {
            unreachable!()
        };
        assert!(!passages.is_empty());
        let mut keys = BTreeSet::new();
        for passage in passages {
            assert!(!passage.units.is_empty());
            for (i, unit) in passage.units.iter().enumerate() {
                assert!(keys.insert(passage.key(i)), "{}", passage.key(i));
                assert_ne!(unit.correct, unit.distractor);
                assert!(!unit.clue.is_empty());
                assert!(!unit.parse.is_empty());
            }
        }
    }

    #[test]
    fn reveal_one_thought_retry_and_restore() -> std::io::Result<()> {
        let Ok(passages) = PASSAGES.as_ref() else {
            unreachable!()
        };
        let p = &passages[0];
        let u = &p.units[0];
        let profile = tempfile::tempdir()?;
        let db = profile.path().join("user.db");
        let mut h = Harness::builder()
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .with_size(egui::vec2(620.0, 960.0))
            .build_ui(|ui| {
                if !super::super::show(ui, &db) {
                    super::super::entry(ui);
                }
            });
        let click = |h: &mut Harness<'_, ()>, label: &str| {
            h.get_by_role_and_label(Role::Button, label).click();
            h.run_steps(3);
        };
        click(&mut h, "Greek Grammar School");
        click(&mut h, "Passage study");
        click(&mut h, &p.title);
        h.get_by_label(&p.text());
        assert!(h.query_by_label(&p.reference).is_none());
        click(&mut h, "Start with the first thought");
        h.get_by_label(&u.greek);
        assert!(h.query_by_label(&u.english).is_none());
        click(&mut h, "Reveal translation");
        h.get_by_label(&u.english);
        click(&mut h, "Explore the grammar");
        h.get_by_label(&u.parse);
        click(&mut h, "Practice");
        click(&mut h, &u.distractor);
        click(&mut h, "Try again");
        click(&mut h, &u.correct);
        h.get_by_label(&u.feedback);
        click(&mut h, "Course");
        click(&mut h, "Daily report");
        h.get_by_label("Thought units understood · 1");
        let deck = super::super::Deck::load(&db);
        assert!(deck.unit_completed(&p.key(0)));
        assert!(deck.unit_due(&p.key(0)).is_some());
        Ok(())
    }
}
