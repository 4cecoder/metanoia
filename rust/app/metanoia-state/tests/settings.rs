#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use metanoia_state::Settings;

/// Literal values from mobile/.../settings/SettingsManager.kt (getter defaults).
#[test]
fn settings_defaults_match_kotlin_settings_manager() {
    let s = Settings::default();
    assert!(s.use_native_tts);
    assert_eq!(s.selected_voice, "qwen_tts_2b");
    assert_eq!(s.speech_speed, 1.0);
    assert_eq!(s.speech_temperature, 0.5);
    assert_eq!(s.custom_model_dir, "");
    assert_eq!(s.gateway_ip, "192.168.122.2");
    assert_eq!(s.gateway_port, "8000");
    assert!(s.use_gateway_bible);
    assert!(s.tpu_enabled);
    assert!(!s.speak_definitions_on_tap);
    assert_eq!(s.theme_mode, "system");
    assert_eq!(s.english_font_size, 20);
    assert_eq!(s.ancient_font_size, 22);
    assert!(s.haptic_feedback_enabled);
    assert!(s.show_ethiopian_canon);
    assert!(s.show_apocrypha);
    assert_eq!(s.ot_text_tradition, "septuagint");
    assert_eq!(s.bible_gateway_version, "NKJV");
    assert_eq!(
        s.scraper_user_agent,
        "Mozilla/5.0 (Linux; Android 15; Pixel 9 Pro)"
    );
    assert!(!s.nightly_updates_enabled);
    assert_eq!(s.last_update_check_millis, 0);
    assert_eq!(s.dismissed_update_sha, "");
}
