//! Small, offline grammar exercises. Every screen is a separate scroll target
//! so changing exercises starts at the prompt, even in a narrow reader.
use egui::{Button, RichText, Role, Sense, Stroke, StrokeKind, Ui};
use metanoia_ui::{current_palette, tokens::size};
use serde::Deserialize;
use std::sync::LazyLock;

use super::{button, row, set_label, Page, Session};

#[derive(Deserialize)]
struct Toolkit {
    articles: Vec<Article>,
    space: Vec<Relation>,
    parse: Vec<Sentence>,
    frequency: Vec<Corpus>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Article {
    case_name: String,
    hint: String,
    singular: [String; 3],
    plural: [String; 3],
    noun_singular: String,
    noun_plural: String,
    example: String,
    english: String,
}

#[derive(Deserialize)]
struct Relation {
    id: String,
    greek: String,
    meaning: String,
    phrase: String,
    english: String,
    hint: String,
}

#[derive(Deserialize)]
struct Sentence {
    title: String,
    greek: String,
    english: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    word: String,
    question: String,
    choices: [String; 3],
    correct: usize,
    why: String,
}

#[derive(Deserialize)]
struct Corpus {
    id: String,
    title: String,
    total: usize,
    tagged: usize,
    note: String,
    words: Vec<Word>,
}

#[derive(Deserialize)]
struct Word {
    id: String,
    greek: String,
    meaning: String,
    count: usize,
    forms: Vec<String>,
}

static DATA: LazyLock<Result<Toolkit, serde_json::Error>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../../../data/greek_toolkit.json"))
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Screen {
    Home,
    Article(bool, usize, usize),
    Space(usize),
    Declension(usize),
    Kai(bool),
    Sentences,
    Parse(usize, usize, Option<usize>),
    Frequency(usize, usize),
    Word(usize, usize),
    Recall(usize, usize, Option<usize>),
}

impl Screen {
    pub(super) fn back(self) -> (&'static str, Page) {
        match self {
            Self::Home => ("Course", Page::Index),
            Self::Parse(..) => ("Sentences", Page::Toolkit(Self::Sentences)),
            Self::Word(c, i) | Self::Recall(c, i, _) => (
                "Word chart",
                Page::Toolkit(Self::Frequency(c, i / PAGE_SIZE)),
            ),
            _ => ("Toolkit", Page::Toolkit(Self::Home)),
        }
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(size::XL).strong());
}

pub(super) fn show(ui: &mut Ui, session: &mut Session, screen: Screen) {
    let Ok(data) = DATA.as_ref() else {
        ui.label("Could not load the bundled grammar toolkit.");
        return;
    };
    use Screen::*;
    match screen {
        Home => {
            heading(ui, "Grammar toolkit");
            for (title, detail, target) in [
                (
                    "Articles",
                    "Match case, gender and number",
                    Article(false, 0, 0),
                ),
                ("Declensions", "See how noun endings change", Declension(0)),
                ("The word καί", "See how words connect", Kai(false)),
                ("Prepositions", "Picture place and movement", Space(0)),
                ("Guided parsing", "Follow καί and word endings", Sentences),
                (
                    "Common words",
                    "Compare frequencies and practice",
                    Frequency(0, 0),
                ),
            ] {
                if row(ui, title, detail) {
                    session.go(Page::Toolkit(target));
                }
            }
        }
        Article(plural, r, g) => articles(ui, session, &data.articles, plural, r, g),
        Declension(i) => declension(ui, session, &data.articles, i),
        Kai(also) => kai(ui, session, also),
        Space(i) => space(ui, session, &data.space, i),
        Sentences => {
            heading(ui, "Guided parsing");
            for (i, s) in data.parse.iter().enumerate() {
                if row(ui, &s.title, &format!("{} steps", s.steps.len())) {
                    session.go(Page::Toolkit(Parse(i, 0, None)));
                }
            }
        }
        Parse(i, k, answer) => parse(ui, session, &data.parse[i], i, k, answer),
        Frequency(c, page) => frequency(ui, session, &data.frequency, c, page),
        Word(c, i) => {
            let w = &data.frequency[c].words[i];
            heading(ui, &w.greek);
            ui.label(RichText::new(&w.meaning).size(size::LG));
            ui.small(format!(
                "{} · {} occurrences in {}",
                w.id, w.count, data.frequency[c].title
            ));
            ui.label("Forms in the text");
            ui.label(
                RichText::new(w.forms.join("   ·   "))
                    .size(size::LG)
                    .color(current_palette(ui.ctx()).accent_teal),
            );
            if button(ui, "Practice this word", true) {
                session.go(Page::Toolkit(Recall(c, i, None)));
            }
        }
        Recall(c, i, answer) => recall(ui, session, &data.frequency[c], c, i, answer),
    }
}

const GENDERS: [&str; 3] = ["Masculine", "Feminine", "Neuter"];

fn articles(
    ui: &mut Ui,
    session: &mut Session,
    rows: &[Article],
    plural: bool,
    case: usize,
    gender: usize,
) {
    heading(ui, "The definite article");
    ui.label("Choose a form of “the” to see what it tells you.");
    ui.horizontal_wrapped(|ui| {
        for (n, title) in ["Singular", "Plural"].iter().enumerate() {
            if button(ui, title, plural == (n == 1)) {
                session.go(Page::Toolkit(Screen::Article(n == 1, case, gender)));
            }
        }
    });
    let palette = current_palette(ui.ctx());
    let width = ((ui.available_width() - 103.0) / 3.0).clamp(42.0, 125.0);
    let narrow = width < 90.0;
    egui::ScrollArea::horizontal()
        .id_salt("articles")
        .show(ui, |ui| {
            egui::Grid::new("article_table")
                .spacing([5.0, 5.0])
                .show(ui, |ui| {
                    ui.small("Case");
                    for (g, name) in GENDERS.iter().enumerate() {
                        ui.add_sized(
                            [width, 18.0],
                            egui::Label::new(if narrow { ["M", "F", "N"][g] } else { *name }),
                        );
                    }
                    ui.end_row();
                    for (r, a) in rows.iter().enumerate() {
                        ui.label(&a.case_name);
                        let forms = if plural { &a.plural } else { &a.singular };
                        for (g, form) in forms.iter().enumerate() {
                            let active = (r, g) == (case, gender);
                            let response = ui.add_sized(
                                [width, 34.0],
                                Button::new(RichText::new(form).size(size::LG)).selected(active),
                            );
                            set_label(
                                &response,
                                Role::Button,
                                &format!("{} · {} · {}", a.case_name, GENDERS[g], form),
                            );
                            if response.clicked() {
                                session.go(Page::Toolkit(Screen::Article(plural, r, g)));
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    let a = &rows[case];
    let form = if plural {
        &a.plural[gender]
    } else {
        &a.singular[gender]
    };
    ui.label(
        RichText::new(format!(
            "{form}   ·   {} {}",
            a.case_name,
            GENDERS[gender].to_lowercase()
        ))
        .size(size::LG)
        .color(palette.accent_teal),
    );
    ui.label(&a.hint);
    ui.small("Compare the masculine noun in both numbers");
    ui.label(RichText::new(format!("{}   →   {}", a.noun_singular, a.noun_plural)).size(size::LG));
    ui.collapsing("Example", |ui| {
        ui.label(&a.example);
        ui.label(&a.english);
    });
}

fn declension(ui: &mut Ui, session: &mut Session, rows: &[Article], selected: usize) {
    heading(ui, "Declensions");
    ui.label("A declension is a pattern of endings. Follow λόγος (“word”) as its case and number change.");
    ui.horizontal_wrapped(|ui| {
        for (i, a) in rows.iter().enumerate() {
            if button(ui, &a.case_name, i == selected) {
                session.go(Page::Toolkit(Screen::Declension(i)));
            }
        }
    });
    let a = &rows[selected];
    let p = current_palette(ui.ctx());
    ui.columns(2, |cols| {
        for (col, (number, form)) in cols
            .iter_mut()
            .zip([("Singular", &a.noun_singular), ("Plural", &a.noun_plural)])
        {
            col.small(number);
            let mut label = egui::text::LayoutJob::default();
            let base =
                egui::TextFormat::simple(egui::FontId::proportional(size::XL), p.fg_scripture);
            if let Some((prefix, suffix)) = form.split_once("λόγ") {
                label.append(&format!("{prefix}λόγ"), 0.0, base.clone());
                label.append(
                    suffix,
                    0.0,
                    egui::TextFormat {
                        color: p.accent_teal,
                        underline: Stroke::new(1.0, p.accent_teal),
                        ..base
                    },
                );
            } else {
                label.append(form, 0.0, base);
            }
            col.label(label);
        }
    });
    ui.label(&a.hint);
    ui.separator();
    ui.label(RichText::new(&a.example).size(size::LG));
    ui.label(&a.english);
    if button(ui, "Compare articles", false) {
        session.go(Page::Toolkit(Screen::Article(false, selected, 0)));
    }
}

fn kai(ui: &mut Ui, session: &mut Session, also: bool) {
    heading(ui, "The word καί");
    ui.horizontal_wrapped(|ui| {
        for (label, mode) in [("And", false), ("Also", true)] {
            if button(ui, label, also == mode) {
                session.go(Page::Toolkit(Screen::Kai(mode)));
            }
        }
    });
    let p = current_palette(ui.ctx());
    let left = if also {
        "ὁ πατὴρ ἀγαπᾷ"
    } else {
        "ὁ πατήρ"
    };
    let right = if also {
        "τὸν υἱόν"
    } else {
        "ὁ υἱός"
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(left).size(size::XL));
        ui.label(
            RichText::new("καὶ")
                .strong()
                .size(size::XL)
                .color(p.accent_teal),
        );
        ui.label(RichText::new(right).size(size::XL));
    });
    if also {
        ui.label("The father loves the son too.");
        ui.label("Imagine someone else has already been mentioned. Here καί brings the son into the same thought.");
    } else {
        ui.label("The father and the son.");
        ui.label("Look on both sides of καί. It joins two noun phrases doing the same job.");
    }
    ui.small("The accent on καί usually changes to καὶ before another word.");
}

fn space(ui: &mut Ui, session: &mut Session, items: &[Relation], selected: usize) {
    heading(ui, "Prepositions");
    ui.horizontal_wrapped(|ui| {
        for (i, r) in items.iter().enumerate() {
            if button(ui, &r.id, i == selected) {
                session.go(Page::Toolkit(Screen::Space(i)));
            }
        }
    });
    let item = &items[selected];
    let p = current_palette(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 142.0), Sense::hover());
    set_label(
        &response,
        Role::Image,
        &format!("{} · {}", item.greek, item.meaning),
    );
    let paint = ui.painter();
    paint.rect_filled(rect, 12, p.card_top);
    let center = rect.center();
    let scale = (rect.width() / 220.0).min(1.0);
    let at = |x, y| center + egui::vec2(x, y) * scale;
    let landmark = egui::Rect::from_center_size(center, egui::vec2(82.0, 62.0) * scale);
    paint.rect(
        landmark,
        8,
        p.selection,
        Stroke::new(2.0, p.accent),
        StrokeKind::Inside,
    );
    let dot = |point| {
        paint.circle_filled(point, 8.0 * scale, p.gold);
    };
    let arrow = |from, to| {
        dot(from);
        paint.arrow(from, to - from, Stroke::new(3.0, p.gold));
    };
    match item.id.as_str() {
        "over" => dot(at(0.0, -50.0)),
        "under" => dot(at(0.0, 50.0)),
        "beside" => dot(at(65.0, 0.0)),
        "in" => dot(center),
        "into" => arrow(at(-83.0, 0.0), center),
        "out" => arrow(center, at(83.0, 0.0)),
        "through" => arrow(at(-83.0, 0.0), at(83.0, 0.0)),
        "around" => {
            for i in 0..16 {
                let angle = i as f32 * std::f32::consts::TAU / 16.0;
                paint.circle_filled(
                    at(angle.cos() * 73.0, angle.sin() * 52.0),
                    4.0 * scale,
                    p.gold,
                );
            }
        }
        _ => {}
    }
    ui.label(
        RichText::new(format!("{}   ·   {}", item.greek, item.meaning))
            .size(size::LG)
            .strong(),
    );
    ui.label(&item.hint);
    ui.label(
        RichText::new(&item.phrase)
            .size(size::XL)
            .color(p.accent_teal),
    );
    ui.label(&item.english);
}

fn option(ui: &mut Ui, text: &str) -> bool {
    let response = ui.add(
        Button::new(text)
            .wrap()
            .min_size(egui::vec2(ui.available_width(), 40.0)),
    );
    set_label(&response, Role::Button, text);
    response.clicked()
}

fn parse(
    ui: &mut Ui,
    session: &mut Session,
    s: &Sentence,
    i: usize,
    k: usize,
    answer: Option<usize>,
) {
    let p = current_palette(ui.ctx());
    let step = &s.steps[k];
    ui.small(format!(
        "{}   ·   Step {} of {}",
        s.title,
        k + 1,
        s.steps.len()
    ));
    heading(ui, &s.greek);
    ui.label(
        RichText::new(&step.word)
            .color(p.accent_teal)
            .size(size::LG),
    );
    let page = |index, selection| Page::Toolkit(Screen::Parse(i, index, selection));
    if let Some(pick) = answer {
        let correct = pick == step.correct;
        ui.label(
            RichText::new(if correct { "Correct" } else { "Look again" })
                .color(if correct { p.accent_teal } else { p.gold })
                .strong(),
        );
        ui.label(&step.why);
        if !correct {
            if button(ui, "Try again", true) {
                session.go(page(k, None));
            }
        } else if k + 1 < s.steps.len() {
            if button(ui, "Next step", true) {
                session.go(page(k + 1, None));
            }
        } else {
            ui.label(RichText::new(&s.english).size(size::LG).italics());
            if button(ui, "Choose another sentence", true) {
                session.go(Page::Toolkit(Screen::Sentences));
            }
        }
    } else {
        ui.label(&step.question);
        for (n, choice) in step.choices.iter().enumerate() {
            if option(ui, choice) {
                session.go(page(k, Some(n)));
            }
        }
    }
}

const PAGE_SIZE: usize = 5;

fn coverage(c: &Corpus, n: usize) -> f64 {
    100.0 * c.words.iter().take(n).map(|w| w.count).sum::<usize>() as f64 / c.total as f64
}

fn frequency(ui: &mut Ui, session: &mut Session, corpora: &[Corpus], c: usize, page: usize) {
    let p = current_palette(ui.ctx());
    let corpus = &corpora[c];
    heading(ui, "Common words");
    ui.horizontal_wrapped(|ui| {
        for (idx, source) in corpora.iter().enumerate() {
            if button(ui, &source.id.to_uppercase(), idx == c) {
                session.go(Page::Toolkit(Screen::Frequency(idx, 0)));
            }
        }
    });
    ui.label(&corpus.title);
    ui.columns(3, |cols| {
        for (col, n) in cols.iter_mut().zip([10, 25, 50]) {
            col.small(format!("Top {n}"));
            col.label(
                RichText::new(format!("{:.1}%", coverage(corpus, n)))
                    .size(size::XL)
                    .color(p.accent_teal),
            );
        }
    });
    ui.small("Each percentage counts occurrences across the text. It does not measure reading comprehension.");
    ui.collapsing("How words were counted", |ui| {
        ui.label(format!(
            "{} tagged out of {} total word occurrences.",
            corpus.tagged, corpus.total
        ));
        ui.label(&corpus.note);
    });
    let start = page * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(corpus.words.len());
    // Keep a common zero and maximum on every page within this corpus.
    let max = corpus.words[0].count as f32;
    ui.label(format!(
        "Ranks {}–{} of {} · Choose a word to see its forms",
        start + 1,
        end,
        corpus.words.len()
    ));
    for (i, w) in corpus.words.iter().enumerate().take(end).skip(start) {
        ui.horizontal(|ui| {
            let response = ui.add_sized(
                [100.0, 32.0],
                Button::new(RichText::new(&w.greek).size(size::LG)).wrap(),
            );
            set_label(&response, Role::Button, &w.greek);
            if response.clicked() {
                session.go(Page::Toolkit(Screen::Word(c, i)));
            }
            let width = (ui.available_width() - 64.0).max(6.0);
            let (track, response) = ui.allocate_exact_size(egui::vec2(width, 10.0), Sense::hover());
            let mut bar = track;
            bar.set_width(width * w.count as f32 / max);
            ui.painter().rect_filled(track, 4, p.glass_edge);
            ui.painter().rect_filled(bar, 4, p.accent_teal);
            set_label(
                &response,
                Role::Image,
                &format!("{} · {} occurrences", w.greek, w.count),
            );
            ui.label(w.count.to_string());
        });
    }
    ui.horizontal_wrapped(|ui| {
        if page > 0 && button(ui, "Previous 5", false) {
            session.go(Page::Toolkit(Screen::Frequency(c, page - 1)));
        }
        if end < corpus.words.len() && button(ui, "Next 5", false) {
            session.go(Page::Toolkit(Screen::Frequency(c, page + 1)));
        }
        if button(ui, "Practice this group", true) {
            session.go(Page::Toolkit(Screen::Recall(c, start, None)));
        }
    });
}

fn options(words: &[Word], i: usize) -> Vec<usize> {
    let mut indices = vec![i];
    for n in 1..words.len() {
        let j = (i + n) % words.len();
        if !indices
            .iter()
            .any(|&k| words[k].meaning == words[j].meaning || words[k].greek == words[j].greek)
        {
            indices.push(j);
        }
        if indices.len() == 3 {
            break;
        }
    }
    let count = indices.len();
    indices.rotate_right(i % count);
    indices
}

fn recall(
    ui: &mut Ui,
    session: &mut Session,
    corpus: &Corpus,
    c: usize,
    i: usize,
    answer: Option<usize>,
) {
    let w = &corpus.words[i];
    let p = current_palette(ui.ctx());
    ui.small(format!("{} · Rank {}", corpus.id.to_uppercase(), i + 1));
    heading(ui, &w.greek);
    if let Some(choice) = answer {
        let (message, color) = if choice == i {
            ("Correct", p.accent_teal)
        } else {
            ("Review this word", p.gold)
        };
        ui.label(RichText::new(message).strong().color(color));
        ui.label(RichText::new(&w.meaning).size(size::LG));
        ui.label(w.forms.join("   ·   "));
        if (i + 1).is_multiple_of(PAGE_SIZE) || i + 1 == corpus.words.len() {
            if button(ui, "Finish practice", true) {
                session.go(Page::Toolkit(Screen::Frequency(c, i / PAGE_SIZE)));
            }
        } else if button(ui, "Next word", true) {
            session.go(Page::Toolkit(Screen::Recall(c, i + 1, None)));
        }
    } else {
        ui.label("Choose the closest meaning.");
        for j in options(&corpus.words, i) {
            if option(ui, &corpus.words[j].meaning) {
                session.deck.grade_word(&w.id, j == i);
                session.go(Page::Toolkit(Screen::Recall(c, i, Some(j))));
            }
        }
        ui.small("Answers update your scheduled vocabulary reviews.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn bundled_questions_and_frequency_choices_are_answerable() -> Result<(), &'static str> {
        let data = DATA.as_ref().map_err(|_| "Invalid toolkit")?;
        assert_eq!(data.articles.len(), 4);
        assert_eq!(data.space.len(), 8);
        for sentence in &data.parse {
            assert!(!sentence.steps.is_empty());
            for s in &sentence.steps {
                assert!(s.correct < s.choices.len());
                assert_eq!(
                    s.choices
                        .iter()
                        .collect::<std::collections::HashSet<_>>()
                        .len(),
                    3
                );
            }
        }
        assert_eq!(data.frequency.len(), 2);
        for c in &data.frequency {
            assert_eq!(c.words.len(), 50);
            assert!(
                coverage(c, 10) < coverage(c, 25)
                    && coverage(c, 25) < coverage(c, 50)
                    && coverage(c, 50) <= 100.
            );
            for i in 0..c.words.len() {
                let choices = options(&c.words, i);
                assert_eq!(choices.len(), 3);
                assert!(choices.contains(&i));
            }
        }
        Ok(())
    }

    #[test]
    fn explore_toolkit_and_schedule_a_review() -> std::io::Result<()> {
        let profile = tempfile::tempdir()?;
        let db = profile.path().join("user.db");
        let mut h = Harness::builder()
            .with_context_setup(|ctx| metanoia_ui::Theme::apply(ctx, metanoia_ui::Mode::Night, 1.0))
            .with_size(egui::vec2(480.0, 910.0))
            .build_ui(|ui| {
                if !super::super::show(ui, &db) {
                    super::super::entry(ui);
                }
            });
        let mut click = |label: &str| {
            h.get_by_role_and_label(Role::Button, label).click();
            h.run_steps(3);
        };
        let data = DATA.as_ref().map_err(std::io::Error::other)?;
        for label in [
            "Greek Grammar School",
            "Grammar toolkit",
            "Articles",
            "Plural",
            "Toolkit",
            "Declensions",
            "Dative",
            "Compare articles",
            "Toolkit",
            "The word καί",
            "Also",
            "Toolkit",
            "Prepositions",
        ] {
            click(label);
        }
        for item in &data.space {
            click(&item.id);
        }
        click("Toolkit");
        click("Guided parsing");
        let sentence = &data.parse[0];
        click(&sentence.title);
        let s = &sentence.steps[0];
        click(&s.choices[(s.correct + 1) % 3]);
        click("Try again");
        click(&s.choices[s.correct]);
        for label in [
            "Sentences",
            "Toolkit",
            "Common words",
            "LXX",
            "Next 5",
            "Previous 5",
            "GNT",
            "Practice this group",
        ] {
            click(label);
        }
        let word = &data.frequency[0].words[0];
        click(&word.meaning);
        click("Next word");
        assert!(
            std::fs::read_to_string(db.with_file_name("greek_review.json"))?.contains(&word.id)
        );
        Ok(())
    }
}
