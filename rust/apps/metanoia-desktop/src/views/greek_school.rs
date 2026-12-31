//! Self-contained lessons under Study. No corpus, tutor or speech model is needed.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use egui::text::{LayoutJob, TextFormat};
use egui::{Button, FontId, Frame, Id, RichText, Role, ScrollArea, Stroke, Ui};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, glass_button, pill_button, Icon};
use serde::Deserialize;

use super::set_label;

#[path = "greek_school/cards.rs"]
mod cards;
#[path = "greek_school/passages.rs"]
mod passages;
#[path = "greek_school/toolkit.rs"]
mod toolkit;
#[path = "greek_school/visuals.rs"]
mod visuals;
use cards::{Deck, Mode};

#[derive(Deserialize)]
struct Lesson {
    id: String,
    title: String,
    reference: String,
    corpus: String,
    passage: String,
    word: String,
    translation: String,
    meaning: String,
    explanation: String,
    term: String,
    question: String,
    correct: String,
    distractor: String,
    feedback: String,
}

static LESSONS: LazyLock<Result<Vec<Lesson>, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../../data/greek_school.json")));

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    Study,
    Index,
    Stage(usize),
    Toolkit(toolkit::Screen),
    Cards(Mode),
    Passages(passages::Screen),
    Report,
    Transfer,
    Lesson(usize, Step),
}

const STAGE_SIZE: usize = 4;
const STAGES: [&str; 11] = [
    "First letters",
    "Read a word",
    "Sentence roles",
    "How verbs work",
    "Time and commands",
    "More verb forms",
    "Reading practice",
    "Reading the structure",
    "Particles and connections",
    "Conjugating verbs",
    "Translate into English",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Step {
    Word,
    Explain,
    Quiz,
    Feedback(bool),
}

#[derive(Clone, Default)]
struct Session {
    page: Page,
    completed: BTreeSet<String>,
    loaded: bool,
    save_failed: bool,
    deck: Deck,
}

impl Session {
    fn go(&mut self, page: Page) {
        self.page = page;
    }
}

fn save_json(path: &Path, data: &impl serde::Serialize) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, serde_json::to_vec(data)?)?;
    std::fs::rename(temp, path)
}

fn session_id() -> Id {
    Id::unique("metanoia.study.greek_school")
}

fn button(ui: &mut Ui, label: &str, primary: bool) -> bool {
    let response = pill_button(ui, label, primary);
    set_label(&response, Role::Button, label);
    response.clicked()
}

fn tool(ui: &mut Ui, icon: Icon, label: &str) -> bool {
    let response = glass_button(ui, Some(icon), label, label, false);
    set_label(&response, Role::Button, label);
    response.clicked()
}

pub(super) fn entry(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        if tool(ui, Icon::GraduationCap, "Greek Grammar School") {
            ui.data_mut(|d| {
                d.get_temp_mut_or_default::<Session>(session_id())
                    .go(Page::Index)
            });
        }
        ui.label(RichText::new("Short lessons and practice · offline").size(size::SM));
    });
}

fn load(ui: &mut Ui, user_db: &Path) -> Session {
    let mut session = ui
        .data(|d| d.get_temp::<Session>(session_id()))
        .unwrap_or_default();
    // Persist by lesson ID so edits to the course order preserve progress.
    if !session.loaded {
        let progress = user_db.with_file_name("greek_school_progress.json");
        if let Ok(bytes) = std::fs::read(&progress) {
            session.completed = serde_json::from_slice(&bytes).unwrap_or_default();
            if let Ok(lessons) = LESSONS.as_ref() {
                session
                    .completed
                    .retain(|id| lessons.iter().any(|lesson| &lesson.id == id));
            }
        }
        session.deck = Deck::load(user_db);
        session.loaded = true;
    }
    session
}

pub(super) fn stats(ui: &mut Ui, user_db: &Path) {
    let session = load(ui, user_db);
    metanoia_ui::section_header(ui, "Greek study today");
    session.deck.report(ui);
    ui.data_mut(|d| d.insert_temp(session_id(), session));
}

/// Return true while the school owns the Study panel.
pub(super) fn show(ui: &mut Ui, user_db: &Path) -> bool {
    let mut session = load(ui, user_db);
    let page = session.page;
    if page == Page::Study {
        if session.deck.reminder(ui) {
            session.go(Page::Report);
        }
        session.deck.persist(user_db);
        ui.data_mut(|d| d.insert_temp(session_id(), session));
        return false;
    }
    let before = session.completed.len();
    ui.horizontal_wrapped(|ui| {
        let (label, parent) = match page {
            Page::Study | Page::Index => ("Back to Study", Page::Study),
            Page::Stage(_)
            | Page::Transfer
            | Page::Report
            | Page::Passages(passages::Screen::List)
            | Page::Cards(_) => ("Course", Page::Index),
            Page::Passages(screen) => screen.back(),
            Page::Toolkit(screen) => screen.back(),
            Page::Lesson(i, Step::Word) => ("Stage lessons", Page::Stage(i / STAGE_SIZE)),
            Page::Lesson(i, Step::Explain) => ("Back", Page::Lesson(i, Step::Word)),
            Page::Lesson(i, _) => ("Review", Page::Lesson(i, Step::Explain)),
        };
        if button(ui, label, false) {
            session.go(parent);
        }
        if matches!(
            page,
            Page::Lesson(..)
                | Page::Passages(passages::Screen::Unit(..))
                | Page::Passages(passages::Screen::Whole(_))
        ) && button(ui, "Course", false)
        {
            session.go(Page::Index);
        }
    });
    ui.add_space(space::SM);
    ScrollArea::vertical()
        .id_salt(("greek_school", page))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(720.0));
            ui.spacing_mut().item_spacing.y = space::MD;
            let Ok(lessons) = LESSONS.as_ref() else {
                ui.label("Could not load the bundled Greek lessons.");
                return;
            };
            if session.save_failed || session.deck.failed {
                ui.label("Could not save progress. Check that your profile folder is writable.");
            }
            match page {
                Page::Passages(screen) => passages::show(ui, &mut session, screen),
                Page::Toolkit(screen) => toolkit::show(ui, &mut session, screen),
                Page::Transfer => session.deck.transfer(ui, &mut session.completed, user_db),
                Page::Report => {
                    ui.label(RichText::new("Greek study today").size(size::XL).strong());
                    session.deck.report(ui);
                    session.deck.recent(ui);
                    passages::review_button(ui, &mut session);
                    if button(ui, "Review cards", false) {
                        session.deck.open(Mode::Review);
                        session.go(Page::Cards(Mode::Review));
                    }
                }
                Page::Cards(mode) => session.deck.show(ui, mode),
                Page::Index => index(ui, &mut session, lessons),
                Page::Stage(n) => stage(ui, &mut session, lessons, n),
                Page::Lesson(i, step) => lesson(ui, &mut session, lessons, i, step),
                Page::Study => {}
            }
        });
    if session.completed.len() != before {
        session.save_failed = save_json(
            &user_db.with_file_name("greek_school_progress.json"),
            &session.completed,
        )
        .is_err();
    }
    session.deck.persist(user_db);
    if session.page != page {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(session_id(), session));
    true
}

fn row(ui: &mut Ui, title: &str, subtitle: &str) -> bool {
    let p = current_palette(ui.ctx());
    let response = ui.add(
        Button::new(RichText::new(format!("{title}   ·   {subtitle}")).size(size::MD))
            .wrap()
            .min_size(egui::vec2(ui.available_width(), 44.0))
            .corner_radius(10)
            .fill(p.card_top)
            .stroke(Stroke::new(1.0, p.glass_edge)),
    );
    set_label(&response, Role::Button, title);
    response.clicked()
}

fn index(ui: &mut Ui, session: &mut Session, lessons: &[Lesson]) {
    ui.label(
        RichText::new("Greek Grammar School")
            .size(size::XL)
            .strong(),
    );
    ui.horizontal_wrapped(|ui| {
        if let Some(i) = lessons
            .iter()
            .position(|l| !session.completed.contains(&l.id))
        {
            let action = if session.completed.is_empty() {
                "Start"
            } else {
                "Continue"
            };
            if button(ui, action, true) {
                session.go(Page::Lesson(i, Step::Word));
            }
            ui.label(format!(
                "{} of {} lessons complete",
                session.completed.len(),
                lessons.len()
            ));
        } else {
            ui.label("Course complete · Review any lesson");
        }
    });
    ui.horizontal_wrapped(|ui| {
        if tool(ui, Icon::Highlighter, "Grammar toolkit") {
            session.go(Page::Toolkit(toolkit::Screen::Home));
        }
        if tool(ui, Icon::BookOpen, "Passage study") {
            session.go(Page::Passages(passages::Screen::List));
        }
        if tool(ui, Icon::Copy, "Transfer progress") {
            session.go(Page::Transfer);
        }
        if tool(ui, Icon::ChartColumn, "Daily report") {
            session.go(Page::Report);
        }
    });
    if let Some(mode) = session.deck.menu(ui) {
        session.deck.open(mode);
        session.go(Page::Cards(mode));
    }
    for (n, group) in lessons.chunks(STAGE_SIZE).enumerate() {
        let done = group
            .iter()
            .filter(|l| session.completed.contains(&l.id))
            .count();
        if row(ui, STAGES[n], &format!("{done}/{}", group.len())) {
            session.go(Page::Stage(n));
        }
    }
}

fn stage(ui: &mut Ui, session: &mut Session, lessons: &[Lesson], n: usize) {
    ui.label(RichText::new(STAGES[n]).size(size::XL).strong());
    let start = n * STAGE_SIZE;
    for (k, l) in lessons[start..].iter().take(STAGE_SIZE).enumerate() {
        let status = if session.completed.contains(&l.id) {
            "Complete"
        } else {
            &l.reference
        };
        if row(ui, &l.title, status) {
            session.go(Page::Lesson(start + k, Step::Word));
        }
    }
}

fn phrase(ui: &mut Ui, l: &Lesson) {
    let p = current_palette(ui.ctx());
    let mut passage = LayoutJob::default();
    let normal = TextFormat::simple(FontId::proportional(size::XL), p.fg_scripture);
    if let Some((before, after)) = l.passage.split_once(&l.word) {
        passage.append(before, 0.0, normal.clone());
        passage.append(
            &l.word,
            0.0,
            TextFormat {
                color: p.accent_teal,
                underline: Stroke::new(1.0, p.accent_teal),
                ..normal.clone()
            },
        );
        passage.append(after, 0.0, normal);
    } else {
        passage.append(&l.passage, 0.0, normal);
    }
    ui.label(passage);
}

fn lesson(ui: &mut Ui, session: &mut Session, lessons: &[Lesson], i: usize, step: Step) {
    let l = &lessons[i];
    let p = current_palette(ui.ctx());
    let stage = i / STAGE_SIZE;
    ui.label(
        RichText::new(format!(
            "{}   ·   Lesson {} of {}",
            STAGES[stage],
            i % STAGE_SIZE + 1,
            STAGE_SIZE
        ))
        .color(p.accent),
    );
    match step {
        Step::Word => {
            ui.label(RichText::new(&l.title).size(size::XL).strong());
            Frame::new()
                .fill(p.card_top)
                .corner_radius(12)
                .inner_margin(space::LG)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    visuals::beside(ui, &l.word, |ui| {
                        ui.label(RichText::new(&l.word).size(size::XXL).color(p.accent_teal));
                        ui.label(RichText::new(&l.meaning).size(size::LG));
                    });
                });
            if button(ui, "See in context", true) {
                session.go(Page::Lesson(i, Step::Explain));
            }
        }
        Step::Explain => {
            ui.label(RichText::new(&l.term).size(size::LG).strong());
            phrase(ui, l);
            ui.label(RichText::new(&l.translation).italics());
            ui.small(format!("{} · {}", l.corpus, l.reference));
            ui.label(&l.explanation);
            if button(ui, "Practice", true) {
                session.go(Page::Lesson(i, Step::Quiz));
            }
        }
        Step::Quiz => {
            phrase(ui, l);
            ui.label(RichText::new(&l.question).size(size::LG).strong());
            let mut options = [&l.correct, &l.distractor];
            if i % 2 == 1 {
                options.reverse();
            }
            for option in options {
                let choice = ui.add(
                    Button::new(option.as_str())
                        .wrap()
                        .min_size(egui::vec2(ui.available_width(), 44.0)),
                );
                set_label(&choice, Role::Button, option);
                if choice.clicked() {
                    let correct = option == &l.correct;
                    if correct {
                        session.completed.insert(l.id.clone());
                        session.deck.finish_lesson(&l.id);
                    }
                    session.go(Page::Lesson(i, Step::Feedback(correct)));
                }
            }
        }
        Step::Feedback(false) => {
            ui.label(
                RichText::new("Take another look")
                    .size(size::LG)
                    .strong()
                    .color(p.gold),
            );
            ui.label(&l.explanation);
            if button(ui, "Try again", true) {
                session.go(Page::Lesson(i, Step::Quiz));
            }
        }
        Step::Feedback(true) => {
            ui.label(
                RichText::new(format!("Correct · {}", l.correct))
                    .size(size::LG)
                    .strong()
                    .color(p.accent_teal),
            );
            ui.label(&l.feedback);
            if i + 1 < lessons.len() {
                let action = if (i + 1).is_multiple_of(STAGE_SIZE) {
                    "Next stage"
                } else {
                    "Next lesson"
                };
                if button(ui, action, true) {
                    session.go(Page::Lesson(i + 1, Step::Word));
                }
            } else if button(ui, "Finish", true) {
                session.go(Page::Index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;

    #[test]
    fn bundled_lessons_are_distinct_and_answerable() {
        let Ok(lessons) = LESSONS.as_ref() else {
            unreachable!("Invalid bundled grammar lessons")
        };
        let mut ids = BTreeSet::new();
        assert_eq!(lessons.len(), STAGES.len() * STAGE_SIZE);
        for lesson in lessons {
            assert!(ids.insert(&lesson.id));
            assert!(lesson.passage.contains(&lesson.word));
            assert_ne!(lesson.correct, lesson.distractor);
            assert!(!lesson.feedback.trim().is_empty());
        }
    }

    #[test]
    fn navigate_practice_retry_and_return_to_study() -> std::io::Result<()> {
        let Ok(lessons) = LESSONS.as_ref() else {
            unreachable!()
        };
        let first = &lessons[0];
        let profile = tempfile::tempdir()?;
        let db = profile.path().join("user.db");
        let mut h = Harness::builder()
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .with_size(egui::vec2(460.0, 820.0))
            .build_ui(|ui| {
                if !show(ui, &db) {
                    entry(ui);
                }
            });
        let click = |h: &mut Harness<'_, ()>, label: &str| {
            h.get_by_role_and_label(Role::Button, label).click();
            h.run_steps(3);
        };
        click(&mut h, "Greek Grammar School");
        click(&mut h, "Alphabet");
        h.get_by_label("Α α");
        click(&mut h, "Save for review");
        click(&mut h, "Course");
        click(&mut h, "Review · 1 due");
        click(&mut h, "Reveal");
        h.get_by_label("Alpha");
        click(&mut h, "Good");
        h.get_by_label("No more cards due. Grade a new word to schedule it.");
        click(&mut h, "Course");
        click(&mut h, STAGES[0]);
        click(&mut h, &first.title);
        h.get_by_label(&first.word);
        assert!(h.query_by_label(&first.explanation).is_none());
        click(&mut h, "See in context");
        h.get_by_label(&first.translation);
        assert!(h.query_by_label(&first.question).is_none());
        click(&mut h, "Practice");
        click(&mut h, &first.distractor);
        h.get_by_label("Take another look");
        assert!(h.query_by_label(&first.question).is_none());
        click(&mut h, "Try again");
        click(&mut h, &first.correct);
        h.get_by_label(&first.feedback);
        click(&mut h, "Next lesson");
        h.get_by_label(&lessons[1].title);
        h.set_size(egui::vec2(840.0, 740.0));
        click(&mut h, "Course");
        h.get_by_label(&format!("1 of {} lessons complete", lessons.len()));
        click(&mut h, "Daily report");
        h.get_by_label("Lessons completed · 1");
        h.get_by_label("Cards graded · 1");
        click(&mut h, "Course");
        click(&mut h, "Continue");
        h.get_by_label(&lessons[1].title);
        click(&mut h, "Course");
        click(&mut h, "Back to Study");
        h.get_by_role_and_label(Role::Button, "Greek Grammar School");
        drop(h);
        let mut fresh = Harness::builder()
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .build_ui(|ui| {
                if !show(ui, &db) {
                    entry(ui);
                }
            });
        click(&mut fresh, "Greek Grammar School");
        fresh.get_by_label(&format!("1 of {} lessons complete", lessons.len()));
        Ok(())
    }
}
