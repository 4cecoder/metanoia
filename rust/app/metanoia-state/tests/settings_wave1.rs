#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod support;

use metanoia_state::*;
use support::*;

fn apply(state: &mut State, action: Action) -> Vec<Effect> {
    reduce(state, action, &TestCanon::new())
}

fn patch(state: &mut State, patch: SettingsPatch) -> Vec<Effect> {
    apply(state, Action::UpdateSettings { patch })
}

#[test]
fn wave1_defaults() {
    let s = Settings::default();
    assert!(!s.show_interlinear_default);
    assert_eq!(s.default_book, "");
    assert!(!s.daily_reminder_enabled);
    assert_eq!(s.daily_reminder_minutes, 20 * 60);
    assert_eq!(s.backup_dir, "");
    assert_eq!(s.backup_interval_days, 0);
    assert_eq!(s.last_backup_millis, 0);
    assert_eq!(s.llm_endpoint, "");
    assert_eq!(s.llm_model, "");
    assert!(s.serif_font);
    assert!(s.show_chapter_numbers);
    assert_eq!(s.line_spacing, 1.5);
    assert_eq!(s.window, None);
    assert_eq!(s.divider_fraction, 0.27);
}

#[test]
fn wave1_patch_clamps_ranges() {
    let mut s = Settings::default();
    s.apply(&SettingsPatch {
        daily_reminder_minutes: Some(5000),
        backup_interval_days: Some(400),
        line_spacing: Some(9.0),
        divider_fraction: Some(0.99),
        ..Default::default()
    });
    assert_eq!(s.daily_reminder_minutes, 1439);
    assert_eq!(s.backup_interval_days, 90);
    assert_eq!(s.line_spacing, 2.5);
    assert_eq!(s.divider_fraction, 0.8);
}

#[test]
fn wave1_window_geometry_is_patched_and_persisted() {
    let mut s = State::default();
    let geo = WindowGeometry {
        x: 40.0,
        y: 60.0,
        width: 1024.0,
        height: 700.0,
    };
    let effects = patch(
        &mut s,
        SettingsPatch {
            window: Some(geo),
            ..Default::default()
        },
    );
    assert_eq!(s.settings.window, Some(geo));
    assert!(matches!(effects.as_slice(), [Effect::PersistSettings(_)]));
}

#[test]
fn wave1_restore_defaults_keeps_device_state() {
    let mut s = State::default();
    let geo = WindowGeometry {
        x: 1.0,
        y: 2.0,
        width: 900.0,
        height: 600.0,
    };
    patch(
        &mut s,
        SettingsPatch {
            window: Some(geo),
            divider_fraction: Some(0.3),
            last_update_check_millis: Some(12345),
            dismissed_update_sha: Some("v9.9.9".into()),
            last_backup_millis: Some(777),
            theme_mode: Some("day".into()),
            english_font_size: Some(30),
            default_book: Some("John".into()),
            ..Default::default()
        },
    );
    let effects = apply(&mut s, Action::RestoreDefaultSettings);
    let d = Settings::default();
    assert_eq!(s.settings.theme_mode, d.theme_mode);
    assert_eq!(s.settings.english_font_size, d.english_font_size);
    assert_eq!(s.settings.default_book, d.default_book);
    assert_eq!(s.settings.window, Some(geo));
    assert_eq!(s.settings.divider_fraction, 0.3);
    assert_eq!(s.settings.last_update_check_millis, 12345);
    assert_eq!(s.settings.dismissed_update_sha, "v9.9.9");
    assert_eq!(s.settings.last_backup_millis, 777);
    assert!(matches!(effects.as_slice(), [Effect::PersistSettings(_)]));
}

#[test]
fn wave1_cancel_reverts_changes_since_settings_opened() {
    let mut s = State::default();
    patch(
        &mut s,
        SettingsPatch {
            theme_mode: Some("night".into()),
            ..Default::default()
        },
    );
    apply(&mut s, Action::SwitchTab { tab: Tab::Settings });
    patch(
        &mut s,
        SettingsPatch {
            theme_mode: Some("day".into()),
            show_apocrypha: Some(false),
            ..Default::default()
        },
    );
    assert_eq!(s.settings.theme_mode, "day");
    let effects = apply(&mut s, Action::CancelSettings);
    assert_eq!(s.settings.theme_mode, "night");
    assert!(s.settings.show_apocrypha);
    assert!(matches!(effects.as_slice(), [Effect::PersistSettings(_)]));
    assert!(s.settings_draft.is_none());
}

#[test]
fn wave1_save_clears_draft_so_cancel_is_noop() {
    let mut s = State::default();
    apply(&mut s, Action::SwitchTab { tab: Tab::Settings });
    patch(
        &mut s,
        SettingsPatch {
            theme_mode: Some("day".into()),
            ..Default::default()
        },
    );
    apply(&mut s, Action::SaveSettings);
    assert!(s.settings_draft.is_none());
    apply(&mut s, Action::CancelSettings);
    assert_eq!(s.settings.theme_mode, "day");
}

#[test]
fn wave1_settings_round_trip_json() {
    let s = Settings {
        default_book: "Romans".into(),
        llm_endpoint: "http://127.0.0.1:11434/v1".into(),
        window: Some(WindowGeometry {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
        }),
        ..Settings::default()
    };
    let json = serde_json::to_string(&s).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, s);
}
