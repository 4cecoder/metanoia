//! Saved flashcards use stable A/G identifiers. Times are Unix seconds, daily
//! selections and reminder boundaries follow the reader's local calendar.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use egui::{RichText, Role, TextEdit, Ui};
use metanoia_ui::current_palette;
use metanoia_ui::tokens::size;
use serde::{Deserialize, Serialize};

use super::{button, set_label};

#[derive(Deserialize)]
struct Verse {
    reference: String,
    passage: String,
    translation: String,
}
static VERSES: LazyLock<Result<Vec<Verse>, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../../../data/greek_daily.json")));

const DAY: i64 = 86_400;
const LETTERS: usize = 24;

#[derive(Deserialize)]
struct Card {
    id: String,
    greek: String,
    reading: String,
    meaning: String,
    hint: String,
    #[serde(skip)]
    search: String,
}

// Search accepts either polytonic Greek or an unaccented keyboard spelling.
fn search_key(text: &str) -> String {
    metanoia_db::corpus::fold_greek(text)
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' => 'a',
            'é' | 'è' | 'ē' | 'ḕ' | 'ḗ' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'ḯ' => 'i',
            'ó' | 'ō' | 'ṑ' | 'ṓ' => 'o',
            'ú' | 'û' => 'u',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            _ => c,
        })
        .collect()
}

static CARDS: LazyLock<Result<Vec<Card>, serde_json::Error>> = LazyLock::new(|| {
    let mut cards: Vec<Card> =
        serde_json::from_str(include_str!("../../../../../../data/greek_cards.json"))?;
    for c in &mut cards {
        c.search = search_key(&format!("{} {} {} {}", c.id, c.greek, c.reading, c.meaning));
    }
    Ok(cards)
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    Alphabet,
    Vocabulary,
    Review,
    Saved,
    Daily,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Schedule {
    due: i64,
    interval: i64,
}

#[derive(Clone, Copy)]
enum Grade {
    Again,
    Hard,
    Good,
    Easy,
}

impl Schedule {
    fn grade(&mut self, grade: Grade, now: i64) {
        let previous = self.interval.clamp(0, 365 * DAY);
        self.interval = match grade {
            Grade::Again => 600,
            Grade::Hard => DAY.max(previous * 6 / 5),
            Grade::Good => (2 * DAY).max(previous * 2),
            Grade::Easy => (4 * DAY).max(previous * 3),
        }
        .min(365 * DAY);
        self.due = now + self.interval;
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Progress {
    saved: BTreeMap<String, Schedule>,
    remind: bool,
    last_day: Option<i64>,
}

#[derive(Default, Clone)]
pub(super) struct Deck {
    progress: Arc<Progress>,
    queue: Arc<Vec<usize>>,
    query: String,
    position: usize,
    revealed: bool,
    notice: bool,
    checked: i64,
    dirty: bool,
    failed: bool,
    confirmation: Option<String>,
}

fn review_date(due: i64) -> Option<String> {
    let time = jiff::Timestamp::from_second(due).ok()?;
    Some(
        time.to_zoned(jiff::tz::TimeZone::system())
            .strftime("%b %d, %H:%M")
            .to_string(),
    )
}

fn local_day() -> i64 {
    let now = jiff::Zoned::now();
    (now.timestamp().as_second() + i64::from(now.offset().seconds())).div_euclid(DAY)
}

impl Deck {
    pub(super) fn load(db: &Path) -> Self {
        let progress = std::fs::read(db.with_file_name("greek_review.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            progress: Arc::new(progress),
            ..Self::default()
        }
    }

    pub(super) fn persist(&mut self, db: &Path) {
        if !self.dirty {
            return;
        }
        self.failed = super::save_json(
            &db.with_file_name("greek_review.json"),
            self.progress.as_ref(),
        )
        .is_err();
        self.dirty = false;
    }

    fn edit(&mut self) -> &mut Progress {
        self.dirty = true;
        Arc::make_mut(&mut self.progress)
    }

    fn due(&self, now: i64) -> usize {
        self.progress
            .saved
            .values()
            .filter(|s| s.due <= now)
            .count()
    }

    pub(super) fn reminder(&mut self, ui: &mut Ui) -> bool {
        if !self.progress.remind {
            return false;
        }
        let now = jiff::Timestamp::now().as_second();
        if now >= self.checked + 60 {
            self.checked = now;
            let today = local_day();
            if self.progress.last_day != Some(today) && self.due(now) > 0 {
                self.notice = true;
                self.edit().last_day = Some(today);
            }
        }
        if self.notice {
            let mut start = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("Greek cards are due today.");
                start = button(ui, "Review now", true);
                if start || button(ui, "Dismiss", false) {
                    self.notice = false;
                }
            });
            return start;
        }
        false
    }

    pub(super) fn menu(&mut self, ui: &mut Ui) -> Option<Mode> {
        let mut next = None;
        let now = jiff::Timestamp::now().as_second();
        ui.horizontal_wrapped(|ui| {
            for (label, mode) in [
                ("Daily", Mode::Daily),
                ("Alphabet", Mode::Alphabet),
                ("Vocabulary", Mode::Vocabulary),
                ("Saved", Mode::Saved),
            ] {
                if button(ui, label, false) {
                    next = Some(mode);
                }
            }
            if button(ui, &format!("Review · {} due", self.due(now)), false) {
                next = Some(Mode::Review);
            }
        });
        next
    }

    pub(super) fn open(&mut self, mode: Mode) {
        self.query.clear();
        self.confirmation = None;
        self.notice = false;
        if let Ok(cards) = CARDS.as_ref() {
            self.filter(cards, mode, jiff::Timestamp::now().as_second());
        }
    }

    fn filter(&mut self, cards: &[Card], mode: Mode, now: i64) {
        self.position = 0;
        self.revealed = false;
        let q = search_key(self.query.trim());
        let mut queue = Vec::new();
        let day = local_day();
        for (i, c) in cards.iter().enumerate() {
            let saved = self.progress.saved.get(&c.id);
            let eligible = match mode {
                Mode::Alphabet => i < LETTERS,
                Mode::Vocabulary => i >= LETTERS,
                Mode::Review => saved.is_some_and(|s| s.due <= now),
                Mode::Saved => saved.is_some(),
                Mode::Daily => {
                    i == LETTERS + (day.rem_euclid((cards.len() - LETTERS) as i64) as usize)
                }
            };
            if eligible && (q.is_empty() || c.search.contains(&q)) {
                queue.push(i);
            }
        }
        self.queue = Arc::new(queue);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, mode: Mode) {
        let Ok(cards) = CARDS.as_ref() else {
            ui.label("Could not load the Greek cards.");
            return;
        };
        if self.failed {
            ui.label("Review changes could not be saved to this profile.");
        }
        let now = jiff::Timestamp::now().as_second();
        let title = match mode {
            Mode::Alphabet => "Alphabet",
            Mode::Vocabulary => "Vocabulary",
            Mode::Review => "Due for review",
            Mode::Saved => "Saved cards",
            Mode::Daily => "Word of the day",
        };
        ui.label(RichText::new(title).size(size::XL).strong());
        if mode == Mode::Review || mode == Mode::Saved {
            let mut enabled = self.progress.remind;
            if ui
                .checkbox(&mut enabled, "Daily reminder in Study when cards are due")
                .changed()
            {
                self.edit().remind = enabled;
                self.checked = 0;
            }
        }
        if matches!(mode, Mode::Alphabet | Mode::Vocabulary | Mode::Saved) {
            let search = ui.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("Greek, pronunciation, meaning or ID"),
            );
            set_label(&search, Role::TextInput, "Search Greek cards");
            if search.changed() {
                self.confirmation = None;
                self.filter(cards, mode, now);
            }
        }
        if let Some(message) = &self.confirmation {
            ui.small(message);
        }
        let Some(&index) = self.queue.get(self.position) else {
            ui.label(match mode {
                Mode::Review => "No more cards due. Grade a new word to schedule it.",
                Mode::Saved if self.query.is_empty() => {
                    "Save a card from Alphabet or Vocabulary to review it here."
                }
                _ => "No matches. Try another search.",
            });
            return;
        };
        let c = &cards[index];
        if mode != Mode::Daily {
            ui.small(format!(
                "{} of {}   ·   {}",
                self.position + 1,
                self.queue.len(),
                c.id
            ));
        }
        ui.label(
            RichText::new(&c.greek)
                .size(size::XXL)
                .color(current_palette(ui.ctx()).accent_teal),
        );
        if !self.revealed {
            if button(ui, "Reveal", true) {
                self.confirmation = None;
                self.revealed = true;
            }
        } else {
            ui.label(RichText::new(&c.reading).size(size::LG));
            ui.label(&c.meaning);
            if !c.hint.is_empty() {
                ui.label(&c.hint);
            }
            if ui.link("Listen in the web lab").clicked() {
                crate::integrations::open_url(&format!(
                    "https://4cecoder.github.io/metanoia/learn/grammar/#{}",
                    c.id
                ));
            }
            ui.horizontal_wrapped(|ui| {
                for (label, grade) in [
                    ("Again", Grade::Again),
                    ("Hard", Grade::Hard),
                    ("Good", Grade::Good),
                    ("Easy", Grade::Easy),
                ] {
                    if button(ui, label, false) {
                        let review = self.edit().saved.entry(c.id.clone()).or_default();
                        review.grade(grade, now);
                        self.confirmation = review_date(review.due)
                            .map(|date| format!("{} · Next review {date}", c.greek));
                        self.revealed = false;
                        if mode == Mode::Review {
                            self.filter(cards, mode, now);
                        } else if mode != Mode::Daily {
                            self.position = (self.position + 1) % self.queue.len();
                        }
                    }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if self.position > 0 && button(ui, "Previous", false) {
                self.position -= 1;
                self.revealed = false;
            }
            let saved = self.progress.saved.contains_key(&c.id);
            if button(
                ui,
                if saved {
                    "Remove from review"
                } else {
                    "Save for review"
                },
                false,
            ) {
                self.confirmation = None;
                if saved {
                    self.edit().saved.remove(&c.id);
                } else {
                    self.edit().saved.insert(c.id.clone(), Schedule::default());
                }
                if matches!(mode, Mode::Review | Mode::Saved) {
                    self.filter(cards, mode, now);
                }
            }
            if self.position + 1 < self.queue.len() && button(ui, "Next card", false) {
                self.position += 1;
                self.revealed = false;
            }
        });
        if let Some(s) = self.progress.saved.get(&c.id) {
            if s.due <= now {
                ui.small("Due now");
            } else if self.confirmation.is_none() {
                if let Some(date) = review_date(s.due) {
                    ui.small(format!("Next review · {date}"));
                }
            }
        }
        if index >= LETTERS && ui.link("Strong’s · Open Scriptures, CC BY-SA").clicked() {
            crate::integrations::open_url(
                "https://github.com/4cecoder/metanoia/blob/master/data/greek_cards.LICENSE.md",
            );
        }
        if mode == Mode::Daily {
            let Ok(verses) = VERSES.as_ref() else {
                return;
            };
            let l = &verses[local_day().rem_euclid(verses.len() as i64) as usize];
            ui.separator();
            ui.label(format!("Verse of the day · {}", l.reference));
            ui.label(RichText::new(&l.passage).size(size::LG));
            ui.label(&l.translation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades_set_due_times_and_grow_on_recall() {
        for (grade, interval) in [
            (Grade::Again, 600),
            (Grade::Hard, DAY),
            (Grade::Good, 2 * DAY),
            (Grade::Easy, 4 * DAY),
        ] {
            let mut card = Schedule::default();
            card.grade(grade, 100);
            assert_eq!(card.due, 100 + interval);
            card.grade(Grade::Good, card.due);
            assert!(card.interval > interval);
            card.grade(Grade::Again, card.due);
            assert_eq!(card.interval, 600);
        }
    }

    #[test]
    fn search_daily_rotation_and_due_queue_survive_restart() -> std::io::Result<()> {
        let Ok(cards) = CARDS.as_ref() else {
            unreachable!()
        };
        let Ok(verses) = VERSES.as_ref() else {
            unreachable!()
        };
        assert_eq!(verses.len(), 28);
        assert_eq!(cards.len(), LETTERS + 5523);
        let profile = tempfile::tempdir()?;
        let db = profile.path().join("user.db");
        let mut deck = Deck::load(&db);
        deck.open(Mode::Daily);
        assert_eq!(
            deck.queue.as_slice(),
            &[LETTERS + local_day().rem_euclid(5523) as usize]
        );
        deck.open(Mode::Alphabet);
        assert_eq!(deck.queue.len(), LETTERS);
        deck.query = "G3056".into();
        deck.filter(cards, Mode::Vocabulary, 100);
        assert_eq!(cards[deck.queue[0]].greek, "λόγος");
        assert!(cards[deck.queue[0]].search.contains("logos"));
        assert!(cards[deck.queue[0]].search.contains(&search_key("λογος")));
        deck.edit()
            .saved
            .entry("G3056".into())
            .or_default()
            .grade(Grade::Again, 100);
        deck.edit().remind = true;
        deck.persist(&db);
        let mut fresh = Deck::load(&db);
        assert!(fresh.progress.remind);
        fresh.filter(cards, Mode::Review, 699);
        assert!(fresh.queue.is_empty());
        fresh.filter(cards, Mode::Review, 700);
        assert_eq!(fresh.queue, deck.queue);
        Ok(())
    }
}
