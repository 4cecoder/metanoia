//! A round owns only indices into the bundled deck. Grading goes through the
//! regular card scheduler immediately, even when the user leaves mid-round.
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use egui::{Button, RichText, Role, Ui};
use metanoia_ui::{current_palette, tokens::size};

use super::{button, explain, set_label, visuals, Card, Deck, Grade, LETTERS};

const LENGTH: usize = 5;

#[derive(Clone)]
struct Question {
    target: usize,
    choices: [usize; 3],
}

#[derive(Clone)]
pub(super) struct Round {
    animals: bool,
    questions: Vec<Question>,
    position: usize,
    results: Vec<bool>,
}

fn meaning(card: &Card) -> &str {
    match card.id.as_str() {
        "G286" => "A lamb",
        "G4058" => "A dove or pigeon",
        "G3023" => "A lion",
        "G2486" => "A fish",
        "G4263" => "A sheep",
        _ => card.meaning.trim(),
    }
}

impl Question {
    fn new(cards: &[Card], target: usize, pool: &[usize], random: &RandomState) -> Self {
        let mut choices = [target; 3];
        let mut count = 1;
        let offset = random.hash_one(target) as usize % pool.len();
        for &other in pool[offset..].iter().chain(&pool[..offset]) {
            if choices[..count].iter().any(|&i| {
                cards[i].greek == cards[other].greek
                    || meaning(&cards[i]).eq_ignore_ascii_case(meaning(&cards[other]))
            }) || meaning(&cards[other]).contains(&cards[target].greek)
            {
                continue;
            }
            choices[count] = other;
            count += 1;
            if count == 3 {
                break;
            }
        }
        choices.sort_by_key(|&i| random.hash_one((target, i)));
        Self { target, choices }
    }
}

impl Deck {
    pub(super) fn start_round(&mut self, cards: &[Card], animals: bool, now: i64) {
        let random = RandomState::new();
        let mut pool: Vec<_> = (LETTERS..cards.len())
            .filter(|&i| !animals || visuals::ANIMALS.contains(&cards[i].id.as_str()))
            .collect();
        pool.sort_by_cached_key(|&i| {
            let priority = match self.progress.saved.get(&cards[i].id) {
                Some(s) if s.due <= now => 0,
                None => 1,
                Some(_) => 2,
            };
            (priority, random.hash_one(i))
        });
        let mut questions: Vec<Question> = Vec::with_capacity(LENGTH);
        for &target in &pool {
            if questions
                .iter()
                .any(|q| cards[q.target].greek == cards[target].greek)
            {
                continue;
            }
            questions.push(Question::new(cards, target, &pool, &random));
            if questions.len() == LENGTH {
                break;
            }
        }
        self.round = Some(Round {
            animals,
            questions,
            position: 0,
            results: Vec::new(),
        });
    }

    pub(super) fn show_round(&mut self, ui: &mut Ui, cards: &[Card], now: i64) {
        let Some(round) = &mut self.round else {
            return;
        };
        let palette = current_palette(ui.ctx());
        let score = round.results.iter().filter(|&&ok| ok).count();
        let Some(question) = round.questions.get(round.position) else {
            let animals = round.animals;
            ui.label(
                RichText::new(format!("{score} of {LENGTH} correct"))
                    .size(size::XXL)
                    .strong(),
            );
            ui.label(if score == LENGTH {
                "All five correct. Your next reviews are scheduled."
            } else {
                "Missed words return for review in ten minutes."
            });
            if button(ui, "Play again", true) {
                self.start_round(cards, animals, now);
            }
            return;
        };
        let card = &cards[question.target];
        let theme = if round.animals {
            "Animals"
        } else {
            "Vocabulary"
        };
        ui.label(format!(
            "{theme}   ·   Word {} of {LENGTH}",
            round.position + 1
        ));
        let width = (ui.available_width() - 16.0).clamp(20.0, 360.0) / LENGTH as f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for n in 0..LENGTH {
                let color = match round.results.get(n) {
                    Some(true) => palette.accent_teal,
                    Some(false) => palette.gold,
                    None if n == round.position => palette.accent,
                    _ => palette.glass_edge,
                };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(width, 5.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 3, color);
            }
        });
        ui.label(
            RichText::new(&card.greek)
                .size(size::XXL)
                .color(palette.fg_scripture),
        );
        if let Some(&correct) = round.results.get(round.position) {
            let (message, color) = if correct {
                ("Correct", palette.accent_teal)
            } else {
                ("Review in ten minutes", palette.gold)
            };
            ui.label(RichText::new(message).strong().color(color));
            explain(ui, card);
            let next = if round.position + 1 == LENGTH {
                "See score"
            } else {
                "Next word"
            };
            if button(ui, next, true) {
                round.position += 1;
            }
            return;
        }
        ui.label("Which meaning matches this word?");
        let mut answer = None;
        for i in question.choices {
            let label = meaning(&cards[i]);
            let response = ui.add(
                Button::new(label)
                    .wrap()
                    .min_size(egui::vec2(ui.available_width(), 46.0)),
            );
            set_label(&response, Role::Button, label);
            if response.clicked() {
                answer = Some(i == question.target);
            }
        }
        if let Some(correct) = answer {
            round.results.push(correct);
            self.grade(card, if correct { Grade::Good } else { Grade::Again }, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Mode, Schedule, CARDS, DAY};
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use std::collections::BTreeSet;

    #[test]
    fn full_deck_questions_have_one_answer_and_due_cards_come_first() {
        let Ok(cards) = CARDS.as_ref() else {
            unreachable!()
        };
        let pool: Vec<_> = (LETTERS..cards.len()).collect();
        let random = RandomState::new();
        for &target in &pool {
            let q = Question::new(cards, target, &pool, &random);
            assert!(q.choices.contains(&target));
            assert_eq!(
                q.choices
                    .map(|i| meaning(&cards[i]).to_lowercase())
                    .into_iter()
                    .collect::<BTreeSet<_>>()
                    .len(),
                3
            );
        }
        let mut deck = Deck::default();
        deck.edit()
            .saved
            .insert("G3056".into(), Schedule::default());
        deck.grade(&cards[LETTERS], Grade::Good, 100);
        deck.start_round(cards, false, 101);
        let Some(round) = &deck.round else {
            unreachable!()
        };
        assert_eq!(round.questions.len(), LENGTH);
        assert_eq!(cards[round.questions[0].target].id, "G3056");
        assert!(round.questions.iter().all(|q| q.target > LETTERS));
    }

    #[test]
    fn animal_round_hides_pictures_until_answer_and_grades_once() {
        let Ok(cards) = CARDS.as_ref() else {
            unreachable!()
        };
        let mut deck = Deck::default();
        deck.open(Mode::Animals);
        let mut h = Harness::builder()
            .with_size(egui::vec2(570.0, 790.0))
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .build_ui_state(|ui, deck: &mut Deck| deck.show(ui, Mode::Animals), deck);
        let click = |h: &mut Harness<'_, Deck>, label: &str| {
            h.get_by_role_and_label(Role::Button, label).click();
            h.run_steps(3);
        };
        click(&mut h, "Play 5 animals");
        let mut seen = BTreeSet::new();
        for step in 0..LENGTH {
            let Some(round) = &h.state().round else {
                unreachable!()
            };
            let q = &round.questions[step];
            let c = &cards[q.target];
            assert!(seen.insert(&c.id));
            assert!(h.query_by_label(&c.reading).is_none());
            assert!(h.query_by_role(Role::Image).is_none());
            let choice = if step == 0 {
                q.choices
                    .iter()
                    .copied()
                    .find(|&i| i != q.target)
                    .unwrap_or(q.target)
            } else {
                q.target
            };
            click(&mut h, meaning(&cards[choice]));
            h.get_by_label(&c.reading);
            h.get_by_role(Role::Image);
            assert_eq!(
                h.state().progress.saved[&c.id].interval,
                if step == 0 { 600 } else { 2 * DAY }
            );
            click(
                &mut h,
                if step + 1 == LENGTH {
                    "See score"
                } else {
                    "Next word"
                },
            );
        }
        h.get_by_label("4 of 5 correct");
        click(&mut h, "Play again");
        h.get_by_label("Animals   ·   Word 1 of 5");
    }
}
