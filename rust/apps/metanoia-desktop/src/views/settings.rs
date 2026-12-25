//! Settings tab: a one-screen summary of groups. Each group opens a short sub-page.
//! Every control dispatches `UpdateSettings`; Done keeps the edits and Cancel discards the
//! ones made since the tab was opened.

use std::sync::{LazyLock, Mutex};

use egui::{Button, Checkbox, ComboBox, DragValue, RichText, Role, Slider, TextEdit, Ui};
use metanoia_db::corpus::{ENGLISH_BIBLE, GREEK_BIBLE};
use metanoia_media::{HttpClient, ReqwestHttpClient};
use metanoia_state::{Action, GlassQuality, SettingsPatch, State, Tab};
use metanoia_ui::dialog::{self, ConfirmText};
use metanoia_ui::section_header;
use metanoia_ui::tokens::{size, space};

use super::{segmented, set_label};

use crate::catalog::Catalog;
use crate::integrations::open_url;
use crate::theme::{accent_index, ACCENTS};

/// The summary and its sub-pages. Kept in egui memory, so it survives frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Summary,
    Appearance,
    Reading,
    Study,
    Backup,
    Updates,
    About,
    Changelog,
    Report,
    Labs,
    Advanced,
}

impl Page {
    /// Where the Back button goes.
    fn parent(self) -> Page {
        match self {
            Page::Changelog | Page::Report | Page::Labs => Page::About,
            _ => Page::Summary,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Page::Summary => "Settings",
            Page::Appearance => "Appearance",
            Page::Reading => "Reading",
            Page::Study => "Study and AI",
            Page::Backup => "Backup and reminders",
            Page::Updates => "Updates",
            Page::About => "About",
            Page::Changelog => "Changelog",
            Page::Report => "Report an issue",
            Page::Labs => "Labs",
            Page::Advanced => "Advanced",
        }
    }
}

fn page_id() -> egui::Id {
    egui::Id::unique("metanoia.settings.page")
}

fn restore_id() -> egui::Id {
    egui::Id::unique("metanoia.settings.restore_dialog")
}

fn current_page(ui: &Ui) -> Page {
    ui.ctx()
        .data(|d| d.get_temp::<Page>(page_id()))
        .unwrap_or(Page::Summary)
}

fn go(ui: &Ui, page: Page) {
    ui.ctx().data_mut(|d| d.insert_temp(page_id(), page));
}

/// Shown on the About sub-page.
const CHANGELOG: &[&str] = &[
    "Liquid glass panels, the reader window and the Study inspector",
    "Pure-Rust Whisper speech recognition engine (in progress)",
    "Voice capture from URL, file or microphone, with consent-gated clones",
    "Media grab library and adapter for direct audio import",
    "Pure-Rust Qwen3-TTS port: faster speaker encoder and talker decoding",
    "Offline content sync pipeline and migration tooling",
];

pub fn content(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    let page = current_page(ui);
    if page == Page::Summary {
        summary(ui, state, actions);
    } else {
        let back = ui.button("Back");
        set_label(&back, Role::Button, "Back");
        if back.clicked() {
            go(ui, page.parent());
        }
        ui.add_space(space::XS);
        section_header(ui, page.title());
        ui.add_space(space::SM);
        match page {
            Page::Appearance => appearance(ui, state, actions),
            Page::Reading => reading(ui, state, catalog, actions),
            Page::Study => study(ui, state, actions),
            Page::Backup => backup(ui, state, actions),
            Page::Updates => updates(ui, state, actions),
            Page::About => about(ui, actions),
            Page::Changelog => changelog(ui),
            Page::Report => report(ui),
            Page::Labs => labs(ui, actions),
            Page::Advanced => advanced(ui, state, actions),
            Page::Summary => {}
        }
    }
    let outcome = dialog::confirm(
        ui.ctx(),
        restore_id(),
        &ConfirmText {
            title: "Restore defaults?",
            message:
                "Every setting goes back to its default. Window size and update state are kept.",
            confirm: "Restore",
            cancel: "Keep my settings",
        },
        &mut |r, label| set_label(r, Role::Button, label),
    );
    if outcome == Some(true) {
        actions.push(Action::RestoreDefaultSettings);
    }
}

fn summary(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        section_header(ui, "Settings");
        let packs = metanoia_ui::pill_button(ui, "Download voice packs", false);
        set_label(&packs, Role::Button, "Download voice packs");
        if packs.clicked() {
            super::voice::open_subpage(ui.ctx(), super::voice::PACKS);
            actions.push(Action::SwitchTab { tab: Tab::Voice });
        }
    });
    ui.add_space(space::SM);
    let s = &state.settings;
    let cards: [(Page, &str, String); 7] = [
        (
            Page::Appearance,
            "Appearance",
            format!(
                "{} · {} · text {}",
                if crate::theme::mode(s) == metanoia_ui::Mode::Day {
                    "Day"
                } else {
                    "Night"
                },
                accent_index(s).map_or("custom", |i| ACCENTS[i].0),
                s.english_font_size
            ),
        ),
        (
            Page::Reading,
            "Reading",
            "Canon, typography, default book".to_string(),
        ),
        (
            Page::Study,
            "Study and AI",
            if s.llm_endpoint.trim().is_empty() {
                "AI off".to_string()
            } else {
                "AI on".to_string()
            },
        ),
        (
            Page::Backup,
            "Backup and reminders",
            format!(
                "Reminder {} · backup {}",
                on_off(s.daily_reminder_enabled),
                match s.backup_interval_days {
                    0 => "off".to_string(),
                    n => format!("every {n} day(s)"),
                }
            ),
        ),
        (
            Page::Updates,
            "Updates",
            if state.update_notice.is_some() {
                "New release available".to_string()
            } else {
                "Checked on launch".to_string()
            },
        ),
        (
            Page::About,
            "About",
            format!("Version {}", env!("CARGO_PKG_VERSION")),
        ),
        (
            Page::Advanced,
            "Advanced",
            "Model folder, remote GPU server, haptics, restore".to_string(),
        ),
    ];
    for (page, title, detail) in cards {
        let text = format!("{title}\n{detail}");
        let response = ui
            .add(Button::new(RichText::new(text)).min_size(egui::vec2(ui.available_width(), 44.0)));
        set_label(&response, Role::Button, title);
        if response.clicked() {
            go(ui, page);
        }
        ui.add_space(space::XS);
    }
    ui.add_space(space::SM);
    ui.horizontal(|ui| {
        let done = ui.button("Done");
        set_label(&done, Role::Button, "Done");
        if done.clicked() {
            actions.push(Action::SaveSettings);
        }
        let cancel = ui.button("Cancel");
        set_label(&cancel, Role::Button, "Cancel");
        if cancel.clicked() {
            actions.push(Action::CancelSettings);
        }
    });
}

fn appearance(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let s = &state.settings;
    let theme_index = usize::from(crate::theme::mode(s) == metanoia_ui::Mode::Day);
    if let Some(i) = segmented(ui, "Theme", &["Night", "Day"], theme_index) {
        let mode = if i == 1 { "day" } else { "night" };
        patch(
            actions,
            SettingsPatch {
                theme_mode: Some(mode.to_string()),
                ..Default::default()
            },
        );
    }
    ui.add_space(space::SM);
    if let Some(i) = segmented(
        ui,
        "Accent",
        &[ACCENTS[0].0, ACCENTS[1].0, ACCENTS[2].0],
        accent_index(s).unwrap_or(0),
    ) {
        patch(
            actions,
            SettingsPatch {
                accent_color: Some(ACCENTS[i].1.to_string()),
                ..Default::default()
            },
        );
    }
    ui.add_space(space::SM);

    let mut scripture = s.english_font_size as f32;
    ui.label("Scripture size");
    let slider = ui.add(Slider::new(&mut scripture, 14.0..=32.0).step_by(1.0));
    set_label(&slider, Role::Slider, "Scripture size");
    if slider.changed() {
        patch(
            actions,
            SettingsPatch {
                english_font_size: Some(scripture.round() as i32),
                ..Default::default()
            },
        );
    }

    let mut scale = s.ui_scale;
    ui.label("UI scale");
    let slider = ui.add(Slider::new(&mut scale, 0.8..=1.6).step_by(0.05));
    set_label(&slider, Role::Slider, "UI scale");
    if slider.changed() {
        patch(
            actions,
            SettingsPatch {
                ui_scale: Some(scale),
                ..Default::default()
            },
        );
    }

    let mut reduce = s.reduce_motion;
    let check = ui.add(Checkbox::new(&mut reduce, "Reduce motion"));
    set_label(&check, Role::CheckBox, "Reduce motion");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                reduce_motion: Some(reduce),
                ..Default::default()
            },
        );
    }

    let index = match s.glass_quality {
        GlassQuality::Off => 0,
        GlassQuality::Static => 1,
        GlassQuality::Fluid => 2,
    };
    if let Some(i) = segmented(ui, "Glass quality", &["Off", "Static", "Fluid"], index) {
        let quality = match i {
            0 => GlassQuality::Off,
            1 => GlassQuality::Static,
            _ => GlassQuality::Fluid,
        };
        patch(
            actions,
            SettingsPatch {
                glass_quality: Some(quality),
                ..Default::default()
            },
        );
    }
}

fn reading(ui: &mut Ui, state: &State, catalog: &Catalog, actions: &mut Vec<Action>) {
    let s = &state.settings;
    let mut witness = s.primary_witness.clone();
    let combo = ComboBox::from_id_salt("primary_witness")
        .selected_text(catalog.witness_label(&witness))
        .show_ui(ui, |ui| {
            for id in [GREEK_BIBLE, ENGLISH_BIBLE] {
                ui.selectable_value(&mut witness, id.to_string(), catalog.witness_label(id));
            }
            for w in catalog.witnesses() {
                ui.selectable_value(&mut witness, w.id.clone(), &w.name);
            }
        });
    set_label(&combo.response, Role::ComboBox, "Default witness");
    if witness != s.primary_witness {
        patch(
            actions,
            SettingsPatch {
                primary_witness: Some(witness),
                ..Default::default()
            },
        );
    }

    let mut numbers = s.show_verse_numbers;
    let check = ui.add(Checkbox::new(&mut numbers, "Verse numbers"));
    set_label(&check, Role::CheckBox, "Show verse numbers");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                show_verse_numbers: Some(numbers),
                ..Default::default()
            },
        );
    }

    let mut chapters = s.show_chapter_numbers;
    let check = ui.add(Checkbox::new(&mut chapters, "Chapter numbers"));
    set_label(&check, Role::CheckBox, "Show chapter numbers");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                show_chapter_numbers: Some(chapters),
                ..Default::default()
            },
        );
    }

    let mut serif = s.serif_font;
    let check = ui.add(Checkbox::new(&mut serif, "Serif font"));
    set_label(&check, Role::CheckBox, "Serif font");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                serif_font: Some(serif),
                ..Default::default()
            },
        );
    }

    let mut spacing = s.line_spacing;
    ui.label("Line spacing");
    let slider = ui.add(Slider::new(&mut spacing, 1.0..=2.5).step_by(0.1));
    set_label(&slider, Role::Slider, "Line spacing");
    if slider.changed() {
        patch(
            actions,
            SettingsPatch {
                line_spacing: Some(spacing),
                ..Default::default()
            },
        );
    }

    let mut ethiopian = s.show_ethiopian_canon;
    let check = ui.add(Checkbox::new(&mut ethiopian, "Ethiopian canon"));
    set_label(&check, Role::CheckBox, "Show Ethiopian canon");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                show_ethiopian_canon: Some(ethiopian),
                ..Default::default()
            },
        );
    }

    let mut anagignoskomena = s.show_apocrypha;
    let check = ui.add(Checkbox::new(
        &mut anagignoskomena,
        "Anagignoskomena (deuterocanonical books)",
    ));
    set_label(&check, Role::CheckBox, "Anagignoskomena");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                show_apocrypha: Some(anagignoskomena),
                ..Default::default()
            },
        );
    }

    let ot_index = usize::from(s.ot_text_tradition == "masoretic");
    if let Some(i) = segmented(
        ui,
        "OT text tradition",
        &["Septuagint", "Masoretic"],
        ot_index,
    ) {
        let tradition = if i == 1 { "masoretic" } else { "septuagint" };
        patch(
            actions,
            SettingsPatch {
                ot_text_tradition: Some(tradition.to_string()),
                ..Default::default()
            },
        );
    }

    let mut default_book = s.default_book.clone();
    let shown = if default_book.is_empty() {
        "Last opened".to_string()
    } else {
        default_book.clone()
    };
    let combo = ComboBox::from_id_salt("default_book")
        .selected_text(shown)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut default_book, String::new(), "Last opened");
            for name in catalog.book_names() {
                ui.selectable_value(&mut default_book, name.clone(), name.as_str());
            }
        });
    set_label(&combo.response, Role::ComboBox, "Default book");
    if default_book != s.default_book {
        patch(
            actions,
            SettingsPatch {
                default_book: Some(default_book),
                ..Default::default()
            },
        );
    }

    let mut interlinear = s.show_interlinear_default;
    let check = ui.add(Checkbox::new(
        &mut interlinear,
        "Show interlinear by default",
    ));
    set_label(&check, Role::CheckBox, "Show interlinear by default");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                show_interlinear_default: Some(interlinear),
                ..Default::default()
            },
        );
    }
}

fn study(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let s = &state.settings;
    ui.label("LLM endpoint");
    let mut endpoint = s.llm_endpoint.clone();
    let field = ui.add(
        TextEdit::singleline(&mut endpoint)
            .hint_text("Off when empty, e.g. http://127.0.0.1:11434/v1")
            .desired_width(f32::INFINITY),
    );
    set_label(&field, Role::TextInput, "LLM endpoint");
    if field.changed() {
        patch(
            actions,
            SettingsPatch {
                llm_endpoint: Some(endpoint),
                ..Default::default()
            },
        );
    }
    ui.add_space(space::SM);
    ui.label("Model");
    let mut model = s.llm_model.clone();
    let field = ui.add(
        TextEdit::singleline(&mut model)
            .hint_text("e.g. qwen2.5:3b")
            .desired_width(f32::INFINITY),
    );
    set_label(&field, Role::TextInput, "LLM model");
    if field.changed() {
        patch(
            actions,
            SettingsPatch {
                llm_model: Some(model),
                ..Default::default()
            },
        );
    }
    ui.add_space(space::SM);
    ui.label(
        RichText::new("Runs only when you ask. Text goes to the endpoint you set, nowhere else.")
            .size(size::XS),
    );
}

fn backup(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let s = &state.settings;
    let mut reminder = s.daily_reminder_enabled;
    let check = ui.add(Checkbox::new(&mut reminder, "Daily reading reminder"));
    set_label(&check, Role::CheckBox, "Daily reminder");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                daily_reminder_enabled: Some(reminder),
                ..Default::default()
            },
        );
    }
    if s.daily_reminder_enabled {
        let mut hour = i32::from(s.daily_reminder_minutes / 60);
        let mut minute = i32::from(s.daily_reminder_minutes % 60);
        ui.horizontal(|ui| {
            ui.label("Time");
            let h = ui.add(DragValue::new(&mut hour).range(0..=23));
            set_label(&h, Role::SpinButton, "Reminder hour");
            let m = ui.add(DragValue::new(&mut minute).range(0..=59));
            set_label(&m, Role::SpinButton, "Reminder minute");
            if h.changed() || m.changed() {
                patch(
                    actions,
                    SettingsPatch {
                        daily_reminder_minutes: Some((hour * 60 + minute) as u16),
                        ..Default::default()
                    },
                );
            }
        });
    }
    ui.add_space(space::SM);

    ui.label("Backup folder");
    let mut folder = s.backup_dir.clone();
    let field = ui.add(
        TextEdit::singleline(&mut folder)
            .hint_text("Copies of your notes and highlights go here")
            .desired_width(f32::INFINITY),
    );
    set_label(&field, Role::TextInput, "Backup folder");
    if field.changed() {
        patch(
            actions,
            SettingsPatch {
                backup_dir: Some(folder),
                ..Default::default()
            },
        );
    }
    let index = match s.backup_interval_days {
        0 => 0,
        1 => 1,
        7 => 2,
        _ => 3,
    };
    if let Some(i) = segmented(ui, "Back up every", &["Off", "Day", "Week", "Month"], index) {
        let days = [0, 1, 7, 30][i];
        patch(
            actions,
            SettingsPatch {
                backup_interval_days: Some(days),
                ..Default::default()
            },
        );
    }

    ui.horizontal(|ui| {
        let now = Button::new("Back up now");
        let response = ui.add_enabled(!state.backup_busy, now);
        set_label(&response, Role::Button, "Back up now");
        if response.clicked() {
            actions.push(Action::BackupNow {
                now_ms: crate::app::now_millis(),
            });
        }
        if state.backup_busy {
            ui.spinner();
        }
    });
    let last = if s.last_backup_millis == 0 {
        "Never".to_string()
    } else {
        format_time(s.last_backup_millis)
    };
    ui.label(RichText::new(format!("Last backup: {last}")).size(size::XS));
    if let Some(error) = &state.backup_error {
        let p = metanoia_ui::current_palette(ui.ctx());
        ui.label(RichText::new(error).size(size::XS).color(p.danger));
    }
}

fn updates(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    if let Some(view) = crate::updater_ui::view(ui.ctx()).filter(|v| v.managed) {
        ui.label(crate::updater_ui::status_line(&view));
        ui.add_space(space::SM);
        let mut auto = view.auto;
        let box_ = ui.add(Checkbox::new(&mut auto, "Update automatically"));
        set_label(&box_, Role::CheckBox, "Automatic updates");
        if box_.changed() {
            crate::updater_ui::request(ui.ctx(), crate::updater_ui::Request::SetAuto(auto));
        }
        let check = ui.button("Check now");
        set_label(&check, Role::Button, "Check now");
        if check.clicked() {
            crate::updater_ui::request(ui.ctx(), crate::updater_ui::Request::CheckNow);
        }
        return;
    }
    let s = &state.settings;
    match &state.update_notice {
        Some(notice) => {
            ui.label(format!("Version {} is available.", notice.tag));
            ui.horizontal(|ui| {
                let open = ui.button("Open release");
                set_label(&open, Role::Button, "Open release");
                if open.clicked() {
                    open_url(&notice.url);
                }
                let dismiss = ui.button("Dismiss");
                set_label(&dismiss, Role::Button, "Dismiss");
                if dismiss.clicked() {
                    actions.push(Action::DismissUpdate);
                }
            });
        }
        None if s.last_update_check_millis == 0 => {
            ui.label("Not checked yet.");
        }
        None => {
            ui.label(format!(
                "Up to date. Last checked {}.",
                format_time(s.last_update_check_millis)
            ));
        }
    }
    ui.add_space(space::SM);
    let check = ui.button("Check now");
    set_label(&check, Role::Button, "Check now");
    if check.clicked() {
        // A manual check ignores the once-a-day limit by clearing the last check time first.
        actions.push(Action::UpdateSettings {
            patch: SettingsPatch {
                last_update_check_millis: Some(0),
                ..Default::default()
            },
        });
        actions.push(Action::CheckForUpdate {
            now_ms: crate::app::now_millis(),
            current: env!("CARGO_PKG_VERSION").to_string(),
        });
    }
    ui.add_space(space::SM);
    let mut nightly = s.nightly_updates_enabled;
    let box_ = ui.add(Checkbox::new(&mut nightly, "Include nightly builds"));
    set_label(&box_, Role::CheckBox, "Nightly builds opt-in");
    if box_.changed() {
        patch(
            actions,
            SettingsPatch {
                nightly_updates_enabled: Some(nightly),
                ..Default::default()
            },
        );
    }
}

fn about(ui: &mut Ui, _actions: &mut Vec<Action>) {
    ui.label(format!("Metanoia {}", env!("CARGO_PKG_VERSION")));
    ui.add_space(space::SM);
    for (page, label) in [
        (Page::Changelog, "Changelog"),
        (Page::Report, "Report an issue"),
        (Page::Labs, "Labs"),
    ] {
        let response = ui.button(label);
        set_label(&response, Role::Button, label);
        if response.clicked() {
            go(ui, page);
        }
    }
}

fn changelog(ui: &mut Ui) {
    for line in CHANGELOG {
        ui.label(format!("\u{2022} {line}"));
    }
}

fn report(ui: &mut Ui) {
    let id = egui::Id::unique("metanoia.report.draft");
    let (mut title, mut body) = ui
        .data(|d| d.get_temp::<(String, String)>(id))
        .unwrap_or_default();
    ui.label("Title");
    let t = ui.add(TextEdit::singleline(&mut title).desired_width(f32::INFINITY));
    set_label(&t, Role::TextInput, "Issue title");
    ui.label("What happened?");
    let b = ui.add(
        TextEdit::multiline(&mut body)
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    set_label(&b, Role::TextInput, "Issue description");
    ui.label(
        RichText::new(format!(
            "Opens a new issue on GitHub. Your app version ({}) and platform are added; nothing else.",
            env!("CARGO_PKG_VERSION")
        ))
        .size(size::XS),
    );
    let ready = !title.trim().is_empty();
    let open = ui.add_enabled(ready, Button::new("Open issue on GitHub"));
    set_label(&open, Role::Button, "Open issue on GitHub");
    if open.clicked() {
        let url = metanoia_update::report_issue_url(
            title.trim(),
            body.trim(),
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
        );
        open_url(&url);
    }
    ui.data_mut(|d| d.insert_temp(id, (title, body)));
}

fn labs(ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.label("Experimental features. They may change or disappear.");
    ui.add_space(space::SM);
    let voice = ui.button("Voice Lab");
    set_label(&voice, Role::Button, "Voice Lab");
    if voice.clicked() {
        actions.push(Action::SwitchTab { tab: Tab::Voice });
    }
}

fn advanced(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let s = &state.settings;
    ui.label("Model folder");
    let mut dir = s.custom_model_dir.clone();
    let field = ui.add(
        TextEdit::singleline(&mut dir)
            .hint_text("Default: the app data folder")
            .desired_width(f32::INFINITY),
    );
    set_label(&field, Role::TextInput, "Custom model directory");
    if field.changed() {
        patch(
            actions,
            SettingsPatch {
                custom_model_dir: Some(dir),
                ..Default::default()
            },
        );
    }
    ui.add_space(space::SM);
    let mut haptics = s.haptic_feedback_enabled;
    let check = ui.add(Checkbox::new(&mut haptics, "Haptic feedback"));
    set_label(&check, Role::CheckBox, "Haptic feedback");
    if check.changed() {
        patch(
            actions,
            SettingsPatch {
                haptic_feedback_enabled: Some(haptics),
                ..Default::default()
            },
        );
    }
    ui.label(
        RichText::new("Vibration is used by the Android app. Desktop saves the setting only.")
            .size(size::XS),
    );
    ui.add_space(space::MD);
    ui.separator();
    ui.add_space(space::SM);
    remote_server_section(ui, state, actions);
    ui.add_space(space::MD);
    ui.separator();
    ui.add_space(space::SM);
    let restore = ui.button("Restore defaults");
    set_label(&restore, Role::Button, "Restore defaults");
    if restore.clicked() {
        dialog::open(ui.ctx(), restore_id());
    }
}

#[derive(Debug, Clone, Default)]
enum RemoteHealthStatus {
    #[default]
    Idle,
    Testing,
    Online(String),
    Offline(String),
}

static REMOTE_HEALTH: LazyLock<Mutex<RemoteHealthStatus>> =
    LazyLock::new(|| Mutex::new(RemoteHealthStatus::Idle));

fn remote_health_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter a server URL first");
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("URL must start with http:// or https://");
    }
    Ok(format!("{trimmed}/health"))
}

fn trigger_remote_health_check(ctx: egui::Context, raw_url: String) {
    let health_url = match remote_health_url(&raw_url) {
        Ok(url) => url,
        Err(msg) => {
            if let Ok(mut guard) = REMOTE_HEALTH.lock() {
                *guard = RemoteHealthStatus::Offline(msg.to_string());
            }
            return;
        }
    };
    if let Ok(mut guard) = REMOTE_HEALTH.lock() {
        *guard = RemoteHealthStatus::Testing;
    }
    let _ = std::thread::Builder::new()
        .name("metanoia-remote-health".to_string())
        .spawn(move || {
            let next = match ReqwestHttpClient::new(5) {
                Ok(http) => match http.get(&health_url, &[]) {
                    Ok(resp) if (200..300).contains(&resp.status) => {
                        RemoteHealthStatus::Online(format!("Online (HTTP {})", resp.status))
                    }
                    Ok(resp) => {
                        RemoteHealthStatus::Offline(format!("Offline (HTTP {})", resp.status))
                    }
                    Err(err) => RemoteHealthStatus::Offline(format!("Offline ({err})")),
                },
                Err(err) => RemoteHealthStatus::Offline(format!("Offline ({err})")),
            };
            if let Ok(mut guard) = REMOTE_HEALTH.lock() {
                *guard = next;
            }
            ctx.request_repaint();
        });
}

fn remote_server_section(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let s = &state.settings;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Remote Home GPU / Tailnet Server").strong());
        ui.add_space(space::XS);
        ui.label(
            RichText::new(
                "Connect to a standalone `metanoia-server` binary running on a home GPU machine \
                 over Tailscale MagicDNS (e.g. `http://home-gpu.tailnet.ts.net:8790`) or local \
                 LAN IP (`http://192.168.1.42:8790`).",
            )
            .size(size::XS),
        );
        ui.add_space(space::SM);

        let mut enabled = s.remote_server_enabled;
        let check = ui.add(Checkbox::new(&mut enabled, "Enable remote server"));
        set_label(&check, Role::CheckBox, "Enable remote server");
        if check.changed() {
            actions.push(Action::SetRemoteServer {
                enabled,
                url: s.remote_server_url.clone(),
            });
        }

        ui.add_space(space::XS);
        ui.label("Server URL");
        let mut url = s.remote_server_url.clone();
        let field = ui.add(
            TextEdit::singleline(&mut url)
                .hint_text("http://home-gpu.tailnet.ts.net:8790")
                .desired_width(f32::INFINITY),
        );
        set_label(&field, Role::TextInput, "Remote server URL");
        if field.changed() {
            actions.push(Action::SetRemoteServer {
                enabled: s.remote_server_enabled,
                url: url.clone(),
            });
        }

        ui.add_space(space::SM);
        let status = REMOTE_HEALTH.lock().map(|g| g.clone()).unwrap_or_default();
        let is_testing = matches!(status, RemoteHealthStatus::Testing);
        ui.horizontal(|ui| {
            let can_test = !is_testing && !url.trim().is_empty();
            let btn = ui.add_enabled(can_test, Button::new("Test Connection"));
            set_label(&btn, Role::Button, "Test Connection");
            if btn.clicked() {
                trigger_remote_health_check(ui.ctx().clone(), url.clone());
            }
            match &status {
                RemoteHealthStatus::Idle => {}
                RemoteHealthStatus::Testing => {
                    ui.spinner();
                    ui.label(RichText::new("Checking /health...").size(size::XS));
                }
                RemoteHealthStatus::Online(msg) => {
                    let p = metanoia_ui::current_palette(ui.ctx());
                    ui.label(RichText::new(msg).size(size::XS).color(p.accent));
                }
                RemoteHealthStatus::Offline(msg) => {
                    let p = metanoia_ui::current_palette(ui.ctx());
                    ui.label(RichText::new(msg).size(size::XS).color(p.danger));
                }
            }
        });
    });
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// Local date and time for a settings timestamp (epoch milliseconds).
fn format_time(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d %b %Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "unknown".to_string())
}

fn patch(actions: &mut Vec<Action>, patch: SettingsPatch) {
    actions.push(Action::UpdateSettings { patch });
}

#[cfg(test)]
mod tests {
    use super::*;
    use metanoia_state::Settings;

    #[test]
    fn sub_pages_return_to_their_parent() {
        assert_eq!(Page::Changelog.parent(), Page::About);
        assert_eq!(Page::Report.parent(), Page::About);
        assert_eq!(Page::Labs.parent(), Page::About);
        assert_eq!(Page::Backup.parent(), Page::Summary);
    }

    #[test]
    fn times_format_in_local_time() {
        // Epoch in local time: 1970, or late 1969 west of Greenwich.
        let epoch = format_time(0);
        assert!(epoch.contains("1970") || epoch.contains("1969"), "{epoch}");
        assert_eq!(format_time(i64::MAX), "unknown");
    }

    #[test]
    fn defaults_leave_study_ai_off() {
        assert!(Settings::default().llm_endpoint.is_empty());
        assert!(!Settings::default().remote_server_enabled);
        assert!(Settings::default().remote_server_url.is_empty());
    }

    #[test]
    fn remote_health_url_normalizes_and_validates() {
        assert_eq!(
            remote_health_url("http://home-gpu.tailnet.ts.net:8790/"),
            Ok("http://home-gpu.tailnet.ts.net:8790/health".to_string())
        );
        assert!(remote_health_url("").is_err());
        assert!(remote_health_url("home-gpu.tailnet.ts.net:8790").is_err());
    }
}
