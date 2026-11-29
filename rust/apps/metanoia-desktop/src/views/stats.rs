//! Stats tab: reading totals, a last-7-days chart, habits, most-read chapters, library counts
//! and a confirmed reset of reading history.

use egui::{Button, Id, RichText, Sense, Ui, Vec2};
use metanoia_state::{Action, Job, Passage, State, StatsSummary};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{confirm_dialog, section_header, Confirmation};

use super::{set_label, stat_tile};

use crate::format::book_display_name;

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Id of the reset confirm dialog's open flag in egui memory.
fn reset_confirm_id() -> Id {
    Id::unique("metanoia.stats.reset_confirm")
}

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Stats");
    ui.add_space(space::SM);
    match &state.stats {
        Job::Idle | Job::Loading => {
            ui.label("Loading stats...");
        }
        Job::Failed(err) => {
            let p = metanoia_ui::current_palette(ui.ctx());
            ui.label(RichText::new(format!("Could not load stats: {err}")).color(p.danger));
        }
        Job::Ready(s) => {
            // The app's central panel already scrolls the Stats tab, so no inner scroll area here.
            totals(ui, s);
            ui.add_space(space::LG);
            section_header(ui, "Last 7 days");
            daily_chart(ui, s);
            ui.add_space(space::LG);
            section_header(ui, "Habits");
            habits(ui, s);
            ui.add_space(space::LG);
            section_header(ui, "Most read");
            most_read(ui, s);
            section_header(ui, "Most-read chapters");
            hot_chapters(ui, state, s, actions);
            ui.add_space(space::LG);
            section_header(ui, "Library");
            library(ui, s);
            ui.add_space(space::LG);
            reset_history(ui, actions);
        }
    }
}

fn totals(ui: &mut Ui, s: &StatsSummary) {
    ui.horizontal_wrapped(|ui| {
        stat_tile(ui, "Chapter reads", &s.total_reads.to_string(), "all time");
        stat_tile(
            ui,
            "Chapters read",
            &s.chapters_read.to_string(),
            "distinct",
        );
        stat_tile(ui, "Books read", &s.books_read.to_string(), "distinct");
        stat_tile(
            ui,
            "Current streak",
            &format!("{} d", s.current_streak_days),
            "days in a row",
        );
        stat_tile(
            ui,
            "Longest streak",
            &format!("{} d", s.longest_streak_days),
            "days in a row",
        );
        stat_tile(
            ui,
            "Last 30 days",
            &s.reads_last_30_days.to_string(),
            "reads",
        );
    });
}

/// Seven columns, oldest left, today right. Heights are relative to the busiest day.
fn daily_chart(ui: &mut Ui, s: &StatsSummary) {
    let p = metanoia_ui::current_palette(ui.ctx());
    let total: i64 = s.week_reads.iter().sum();
    let summary = format!("{total} reads in the last 7 days");
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().min(420.0), 96.0),
        Sense::hover(),
    );
    let peak = s.week_reads.iter().copied().max().unwrap_or(0).max(1);
    let slot = rect.width() / 7.0;
    let labels = ["6d", "5d", "4d", "3d", "2d", "1d", "Today"];
    for (i, count) in s.week_reads.iter().enumerate() {
        let x = rect.left() + slot * i as f32;
        let bar_h = (rect.height() - 18.0) * (*count as f32 / peak as f32);
        let bar = egui::Rect::from_min_max(
            egui::pos2(x + slot * 0.2, rect.bottom() - 18.0 - bar_h),
            egui::pos2(x + slot * 0.8, rect.bottom() - 18.0),
        );
        ui.painter().rect_filled(bar, 4.0, p.accent);
        ui.painter().text(
            egui::pos2(x + slot / 2.0, rect.bottom()),
            egui::Align2::CENTER_BOTTOM,
            labels[i],
            egui::FontId::proportional(size::XS),
            p.fg_muted,
        );
    }
    set_label(
        &response,
        egui::Role::Image,
        &format!("Last 7 days chart, {summary}"),
    );
}

fn habits(ui: &mut Ui, s: &StatsSummary) {
    let habits = &s.habits;
    if habits.weekday_reads.iter().all(|c| *c == 0) {
        ui.label("Read a chapter to see when you read.");
        return;
    }
    let (weekday, _) = best(&habits.weekday_reads);
    let (hour, _) = best(&habits.hour_reads);
    ui.label(format!(
        "Most active on {}s, around {hour:02}:00 UTC.",
        WEEKDAYS[weekday]
    ));
}

/// Index and count of the largest bucket (the first one on ties).
fn best<const N: usize>(counts: &[i64; N]) -> (usize, i64) {
    counts.iter().copied().enumerate().fold(
        (0, i64::MIN),
        |acc, (i, c)| if c > acc.1 { (i, c) } else { acc },
    )
}

fn most_read(ui: &mut Ui, s: &StatsSummary) {
    if s.most_read_books.is_empty() {
        ui.label("Read a chapter to start your history.");
    }
    for b in s.most_read_books.iter().take(8) {
        ui.label(
            RichText::new(format!("{}  {}", book_display_name(&b.book), b.count)).size(size::MD),
        );
    }
}

fn hot_chapters(ui: &mut Ui, state: &State, s: &StatsSummary, actions: &mut Vec<Action>) {
    if s.hot_chapters.is_empty() {
        ui.label("No chapters read yet.");
    }
    for c in &s.hot_chapters {
        let title = format!("{} {}", book_display_name(&c.book), c.chapter);
        let row = ui.button(format!("{title}  ({} reads)", c.count));
        set_label(&row, egui::Role::Button, &format!("Open {title}"));
        if row.clicked() {
            actions.push(Action::Navigate {
                passage: Passage::new(&state.passage.version, &c.book, c.chapter, None),
            });
        }
    }
}

fn library(ui: &mut Ui, s: &StatsSummary) {
    let l = &s.library;
    ui.horizontal_wrapped(|ui| {
        stat_tile(ui, "Bookmarks", &l.bookmarks.to_string(), "saved");
        stat_tile(ui, "Highlights", &l.highlights.to_string(), "verses");
        stat_tile(ui, "Notes", &l.notes.to_string(), "written");
        stat_tile(ui, "Favorites", &l.favorites.to_string(), "lexicon");
        stat_tile(ui, "Vocabulary", &l.vocab.to_string(), "words");
    });
}

fn reset_history(ui: &mut Ui, actions: &mut Vec<Action>) {
    let p = metanoia_ui::current_palette(ui.ctx());
    let open_button = ui.add(Button::new(RichText::new("Reset history").color(p.danger)));
    set_label(&open_button, egui::Role::Button, "Reset history");
    let mut open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(reset_confirm_id()))
        .unwrap_or(false);
    if open_button.clicked() {
        open = true;
    }
    let ctx = ui.ctx().clone();
    let answer = confirm_dialog(
        &ctx,
        reset_confirm_id(),
        "Reset reading history?",
        "This clears all chapter reads and reading streaks. Bookmarks and notes are kept.",
        "Reset",
        &mut open,
        |response, role, label| crate::ui_registry::record(response, role, label, None),
    );
    ui.ctx()
        .data_mut(|d| d.insert_temp(reset_confirm_id(), open));
    if answer == Some(Confirmation::Confirmed) {
        actions.push(Action::ResetHistory);
    }
}
