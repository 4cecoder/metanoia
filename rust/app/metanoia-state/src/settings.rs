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
    /// Show interlinear words under the verse by default (desktop reader).
    pub show_interlinear_default: bool,
    /// Book opened on launch when the session has none. Empty = last opened.
    pub default_book: String,
    pub daily_reminder_enabled: bool,
    /// Minutes after midnight, local time (0..=1439).
    pub daily_reminder_minutes: u16,
    /// Folder that receives automatic copies of the user database.
    pub backup_dir: String,
    /// Days between automatic backups; 0 = off.
    pub backup_interval_days: u16,
    pub last_backup_millis: i64,
    /// OpenAI-compatible base URL, e.g. `http://127.0.0.1:11434/v1`. Empty = LLM features off.
    pub llm_endpoint: String,
    pub llm_model: String,
    /// Reader typography: serif verse text.
    pub serif_font: bool,
    pub show_chapter_numbers: bool,
    /// Reader line spacing multiplier (1.0..=2.5).
    pub line_spacing: f32,
    /// Last window geometry in logical points. `None` until the window has been moved or resized.
    pub window: Option<WindowGeometry>,
    /// Sidebar divider as a fraction of the content width (0.2..=0.8).
    pub divider_fraction: f32,
    /// Offload inference to a standalone `metanoia-server` over Tailscale MagicDNS or LAN.
    #[serde(default)]
    pub remote_server_enabled: bool,
    /// Base URL for remote `metanoia-server` (e.g. `http://home-gpu.tailnet.ts.net:8790`).
    #[serde(default)]
    pub remote_server_url: String,
}

/// Window position and size in logical points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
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
            show_interlinear_default: false,
            default_book: String::new(),
            daily_reminder_enabled: false,
            daily_reminder_minutes: 20 * 60,
            backup_dir: String::new(),
            backup_interval_days: 0,
            last_backup_millis: 0,
            llm_endpoint: String::new(),
            llm_model: String::new(),
            serif_font: true,
            show_chapter_numbers: true,
            line_spacing: 1.5,
            window: None,
            divider_fraction: 0.27,
            remote_server_enabled: false,
            remote_server_url: String::new(),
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
    pub show_interlinear_default: Option<bool>,
    pub default_book: Option<String>,
    pub daily_reminder_enabled: Option<bool>,
    pub daily_reminder_minutes: Option<u16>,
    pub backup_dir: Option<String>,
    pub backup_interval_days: Option<u16>,
    pub last_backup_millis: Option<i64>,
    pub llm_endpoint: Option<String>,
    pub llm_model: Option<String>,
    pub serif_font: Option<bool>,
    pub show_chapter_numbers: Option<bool>,
    pub line_spacing: Option<f32>,
    pub window: Option<WindowGeometry>,
    pub divider_fraction: Option<f32>,
    pub remote_server_enabled: Option<bool>,
    pub remote_server_url: Option<String>,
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
            show_interlinear_default,
            default_book,
            daily_reminder_enabled,
            daily_reminder_minutes,
            backup_dir,
            backup_interval_days,
            last_backup_millis,
            llm_endpoint,
            llm_model,
            serif_font,
            show_chapter_numbers,
            line_spacing,
            divider_fraction,
            remote_server_enabled,
            remote_server_url,
        );
        if let Some(geometry) = patch.window {
            self.window = Some(geometry);
        }
        self.speech_speed = self.speech_speed.clamp(0.5, 2.0);
        self.speech_temperature = self.speech_temperature.clamp(0.1, 1.0);
        self.speech_pitch = self.speech_pitch.clamp(0.5, 2.0);
        self.english_font_size = self.english_font_size.clamp(10, 48);
        self.ancient_font_size = self.ancient_font_size.clamp(10, 48);
        self.ui_scale = self.ui_scale.clamp(0.8, 1.6);
        self.daily_reminder_minutes = self.daily_reminder_minutes.min(1439);
        self.backup_interval_days = self.backup_interval_days.min(90);
        self.line_spacing = self.line_spacing.clamp(1.0, 2.5);
        self.divider_fraction = self.divider_fraction.clamp(0.2, 0.8);
    }

    /// Defaults for every setting the user can edit. Device state (window geometry, divider,
    /// update and backup timestamps, dismissed update) survives a restore.
    pub fn restored_defaults(&self) -> Self {
        Self {
            window: self.window,
            divider_fraction: self.divider_fraction,
            last_update_check_millis: self.last_update_check_millis,
            dismissed_update_sha: self.dismissed_update_sha.clone(),
            last_backup_millis: self.last_backup_millis,
            ..Self::default()
        }
    }
}
