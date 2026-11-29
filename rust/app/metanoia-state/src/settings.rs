use serde::{Deserialize, Serialize};

/// Mirrors `SettingsManager.kt`. Defaults are identical to the Kotlin getters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub use_native_tts: bool,
    pub selected_voice: String,
    pub speech_speed: f32,
    pub speech_temperature: f32,
    /// Narration pitch multiplier (0.5-2.0); applied by the audio sink.
    pub speech_pitch: f32,
    /// Scroll the reader to the verse being spoken.
    pub auto_scroll_during_tts: bool,
    pub custom_model_dir: String,
    pub gateway_ip: String,
    pub gateway_port: String,
    pub use_gateway_bible: bool,
    pub tpu_enabled: bool,
    pub speak_definitions_on_tap: bool,
    pub theme_mode: String,
    pub english_font_size: i32,
    pub ancient_font_size: i32,
    pub haptic_feedback_enabled: bool,
    pub show_ethiopian_canon: bool,
    pub show_apocrypha: bool,
    pub ot_text_tradition: String,
    pub scraper_user_agent: String,
    pub nightly_updates_enabled: bool,
    pub last_update_check_millis: i64,
    pub dismissed_update_sha: String,
    /// Accent colour as `#RRGGBB`.
    pub accent_color: String,
    /// UI scale factor, clamped to 0.8..=1.6.
    pub ui_scale: f32,
    pub reduce_motion: bool,
    pub glass_quality: GlassQuality,
    /// Canon the book list is filtered to: `orthodox` (default), `catholic`,
    /// `protestant`, `ethiopian` or `all`.
    pub canon: String,
    /// Witness the reader opens: `greek-bible` (default composite: Greek LXX for the
    /// OT, Robinson-Pierpont for the NT), `english-bible`, or a concrete witness id.
    pub primary_witness: String,
    /// Reading card shows a second witness beside the primary one.
    pub parallel: bool,
    /// The second pane's witness (`english-bible` by default: Brenton OT, WEB NT).
    pub parallel_witness: String,
    pub show_verse_numbers: bool,
}

/// How much the glass panels animate and blur.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlassQuality {
    Off,
    Static,
    #[default]
    Fluid,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            use_native_tts: true,
            selected_voice: "qwen_tts_2b".to_string(),
            speech_speed: 1.0,
            speech_temperature: 0.5,
            speech_pitch: 1.0,
            auto_scroll_during_tts: true,
            custom_model_dir: String::new(),
            gateway_ip: "192.168.122.2".to_string(),
            gateway_port: "8000".to_string(),
            use_gateway_bible: true,
            tpu_enabled: true,
            speak_definitions_on_tap: false,
            theme_mode: "system".to_string(),
            english_font_size: 20,
            ancient_font_size: 22,
            haptic_feedback_enabled: true,
            show_ethiopian_canon: true,
            show_apocrypha: true,
            ot_text_tradition: "septuagint".to_string(),
            scraper_user_agent: "Mozilla/5.0 (Linux; Android 15; Pixel 9 Pro)".to_string(),
            nightly_updates_enabled: false,
            last_update_check_millis: 0,
            dismissed_update_sha: String::new(),
            accent_color: "#22d3ee".to_string(),
            ui_scale: 1.0,
            reduce_motion: false,
            glass_quality: GlassQuality::default(),
            canon: "orthodox".to_string(),
            primary_witness: "greek-bible".to_string(),
            parallel: false,
            parallel_witness: "english-bible".to_string(),
            show_verse_numbers: true,
        }
    }
}

/// Partial update: `None` leaves a field untouched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsPatch {
    pub use_native_tts: Option<bool>,
    pub selected_voice: Option<String>,
    pub speech_speed: Option<f32>,
    pub speech_temperature: Option<f32>,
    pub speech_pitch: Option<f32>,
    pub auto_scroll_during_tts: Option<bool>,
    pub custom_model_dir: Option<String>,
    pub gateway_ip: Option<String>,
    pub gateway_port: Option<String>,
    pub use_gateway_bible: Option<bool>,
    pub tpu_enabled: Option<bool>,
    pub speak_definitions_on_tap: Option<bool>,
    pub theme_mode: Option<String>,
    pub english_font_size: Option<i32>,
    pub ancient_font_size: Option<i32>,
    pub haptic_feedback_enabled: Option<bool>,
    pub show_ethiopian_canon: Option<bool>,
    pub show_apocrypha: Option<bool>,
    pub ot_text_tradition: Option<String>,
    pub scraper_user_agent: Option<String>,
    pub nightly_updates_enabled: Option<bool>,
    pub last_update_check_millis: Option<i64>,
    pub dismissed_update_sha: Option<String>,
    pub accent_color: Option<String>,
    pub ui_scale: Option<f32>,
    pub reduce_motion: Option<bool>,
    pub glass_quality: Option<GlassQuality>,
    pub canon: Option<String>,
    pub primary_witness: Option<String>,
    pub parallel: Option<bool>,
    pub parallel_witness: Option<String>,
    pub show_verse_numbers: Option<bool>,
}

impl Settings {
    /// Applies a patch, clamping ranges exactly as the Kotlin setters do.
    pub fn apply(&mut self, patch: &SettingsPatch) {
        macro_rules! set {
            ($($f:ident),* $(,)?) => {
                $( if let Some(v) = &patch.$f { self.$f = v.clone(); } )*
            };
        }
        set!(
            use_native_tts,
            selected_voice,
            speech_speed,
            speech_temperature,
            speech_pitch,
            auto_scroll_during_tts,
            custom_model_dir,
            gateway_ip,
            gateway_port,
            use_gateway_bible,
            tpu_enabled,
            speak_definitions_on_tap,
            theme_mode,
            english_font_size,
            ancient_font_size,
            haptic_feedback_enabled,
            show_ethiopian_canon,
            show_apocrypha,
            ot_text_tradition,
            scraper_user_agent,
            nightly_updates_enabled,
            last_update_check_millis,
            dismissed_update_sha,
            accent_color,
            ui_scale,
            reduce_motion,
            glass_quality,
            canon,
            primary_witness,
            parallel,
            parallel_witness,
            show_verse_numbers,
        );
        self.speech_speed = self.speech_speed.clamp(0.5, 2.0);
        self.speech_temperature = self.speech_temperature.clamp(0.1, 1.0);
        self.speech_pitch = self.speech_pitch.clamp(0.5, 2.0);
        self.english_font_size = self.english_font_size.clamp(10, 48);
        self.ancient_font_size = self.ancient_font_size.clamp(10, 48);
        self.ui_scale = self.ui_scale.clamp(0.8, 1.6);
    }
}
