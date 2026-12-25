#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Settings sub-pages, cancel and restore, backup and reminder controls, and the AI study
//! panel, driven through the real `DesktopApp` over the fixture shards. No network.

use std::path::PathBuf;

use egui::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use metanoia_desktop::catalog::Catalog;
use metanoia_desktop::DesktopApp;
use metanoia_runtime::{Paths, Runtime};
use metanoia_state::{Action, Job, Settings, SettingsPatch, Tab};

fn build_app(data_dir: &std::path::Path) -> DesktopApp {
    let content: PathBuf = data_dir.join("content");
    metanoia_db::corpus::fixture::write_fixture(&content).unwrap();
    let paths = Paths {
        content_dir: content.clone(),
        content_db: None,
        user_db: data_dir.join("user.db"),
        settings_json: data_dir.join("settings.json"),
    };
    let runtime = Runtime::new(paths).expect("runtime opens");
    let catalog = Catalog::load(&content, "orthodox").expect("catalog loads");
    let mut app = DesktopApp::new(runtime, catalog, &egui::Context::default());
    app.set_voice_data_dir(data_dir);
    app
}

fn harness(data_dir: &std::path::Path) -> Harness<'static, DesktopApp> {
    let app = build_app(data_dir);
    let mut h = Harness::new_ui_state(
        |ui, app: &mut DesktopApp| {
            app.logic();
            app.show(ui);
        },
        app,
    );
    h.set_size(egui::vec2(1280.0, 900.0));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Tab, "Settings").click();
    h.run_steps(2);
    h
}

fn settings(h: &Harness<'_, DesktopApp>) -> Settings {
    h.state().state().settings.clone()
}

#[test]
fn summary_lists_groups_and_a_group_opens_its_sub_page_with_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_label("Appearance");
    h.get_by_label("Backup and reminders");
    // The summary is not the sub-page: its controls are not on it.
    assert!(h.query_by_label("Daily reminder").is_none());

    h.get_by_label("Backup and reminders").click();
    h.run_steps(2);
    h.get_by_label("Daily reminder");
    h.get_by_label("Back").click();
    h.run_steps(2);
    h.get_by_label("Appearance");
}

#[test]
fn daily_reminder_toggle_persists_and_shows_time_controls() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_label("Backup and reminders").click();
    h.run_steps(2);
    h.get_by_label("Daily reminder").click();
    h.run_steps(2);
    assert!(settings(&h).daily_reminder_enabled);
    h.get_by_label("Reminder hour");
    h.get_by_label("Reminder minute");
}

#[test]
fn cancel_discards_changes_made_since_settings_opened() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    // The harness opened the settings tab, which snapshots settings for Cancel.
    let before = settings(&h).theme_mode;
    h.get_by_label("Appearance").click();
    h.run_steps(2);
    h.get_by_label("Day").click();
    h.run_steps(2);
    assert_eq!(settings(&h).theme_mode, "day");

    h.get_by_label("Back").click();
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(settings(&h).theme_mode, before);
}

#[test]
fn restore_defaults_asks_first_then_restores() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.state_mut().dispatch(Action::UpdateSettings {
        patch: SettingsPatch {
            english_font_size: Some(28),
            ..Default::default()
        },
    });
    h.run_steps(2);
    h.get_by_label("Advanced").click();
    h.run_steps(2);
    h.get_by_label("Restore defaults").click();
    h.run_steps(2);
    // Not yet: the dialog asks first.
    assert_eq!(settings(&h).english_font_size, 28);
    h.get_by_label("Restore").click();
    h.run_steps(2);
    assert_eq!(
        settings(&h).english_font_size,
        Settings::default().english_font_size
    );
}

#[test]
fn ai_study_is_off_without_an_endpoint_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_role_and_label(Role::Tab, "Study").click();
    h.run_steps(2);
    h.get_by_label("Summarise chapter").click();
    h.run_steps(2);
    assert!(matches!(
        h.state().state().llm.job,
        Job::Failed(ref m) if m.contains("endpoint")
    ));
    assert_eq!(h.state().state().active_tab, Tab::Study);
}

#[test]
fn report_issue_needs_a_title_before_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_label("About").click();
    h.run_steps(2);
    h.get_by_label("Report an issue").click();
    h.run_steps(2);
    // No title yet: the button is disabled and cannot open anything.
    assert!(h
        .get_by_label("Open issue on GitHub")
        .accesskit_node()
        .is_disabled());
}

#[test]
fn settings_opens_release_packs_without_starting_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.get_by_role_and_label(Role::Button, "Download voice packs")
        .click();
    h.run_steps(3);
    assert_eq!(h.state().state().active_tab, Tab::Voice);
    h.get_by_role_and_label(Role::Tab, "Voice packs");
    for pack in ["Scholars & Icons", "Legends", "WWE"] {
        h.get_by_role_and_label(Role::Button, &format!("Install {pack}"));
    }
    h.get_by_role_and_label(Role::Tab, "Narrate").click();
    h.run_steps(2);
    assert!(h.query_by_label("Install Legends").is_none());
}

#[test]
fn small_screen_search_has_a_field_and_clear_action() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.set_size(egui::vec2(520.0, 360.0));
    h.state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Search });
    h.state_mut().dispatch(Action::SetSearchQuery {
        query: "love".into(),
    });
    h.run_steps(3);
    h.get_by_role_and_label(Role::SearchInput, "Search");
    h.get_by_role_and_label(Role::Button, "Clear search")
        .click();
    h.run_steps(2);
    assert!(h.state().state().search_query.is_empty());
}

#[test]
fn compact_search_shortcut_reuses_the_tab_field_and_leaves_no_popup() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.set_size(egui::vec2(520.0, 360.0));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    h.run_steps(3);
    assert_eq!(h.state().state().active_tab, Tab::Search);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run_steps(2);
    h.get_by_role_and_label(Role::SearchInput, "Search")
        .type_text("love");
    h.run_steps(2);
    assert_eq!(h.state().state().search_query, "love");
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(h.state().state().search_open);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num1);
    h.run_steps(3);
    assert_eq!(h.state().state().active_tab, Tab::Reader);
    assert!(h
        .query_by_role_and_label(Role::SearchInput, "Search")
        .is_none());
}

#[test]
fn search_find_opens_a_fixture_result_and_does_not_duplicate_the_top_bar_input() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(dir.path());
    h.state_mut().dispatch(Action::Navigate {
        passage: metanoia_state::Passage::new("eng-web", "Genesis", 1, None),
    });
    h.state_mut()
        .dispatch(Action::SwitchTab { tab: Tab::Search });
    h.run_steps(3);
    h.get_by_role_and_label(Role::SearchInput, "Search").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::SearchInput, "Search")
        .type_text("love");
    h.run_steps(2);
    assert_eq!(h.state().state().search_query, "love");
    h.get_by_role_and_label(Role::Button, "Find verses").click();
    for _ in 0..100 {
        h.run_steps(1);
        h.state_mut()
            .wait_idle(std::time::Duration::from_millis(50));
        if matches!(h.state().state().search, Job::Ready(_)) {
            break;
        }
    }
    h.run_steps(2);
    let Job::Ready(hits) = &h.state().state().search else {
        panic!("search did not load: {:?}", h.state().state().search);
    };
    let first = hits
        .first()
        .expect("love must have a fixture hit")
        .passage
        .clone();
    let title = metanoia_desktop::format::passage_title(&first);
    h.get_by_role_and_label(Role::ListItem, &title).click();
    h.run_steps(2);
    assert_eq!(h.state().state().active_tab, Tab::Reader);
    assert_eq!(h.state().state().passage, first);
}
