//! Desktop Chibi Narrator Avatar loader, texture cache, and Discord-style speaking glow ring.
//!
//! Loads custom user avatars from `~/Library/Application Support/Metanoia/voices/<key>.png`
//! first, falling back to our 9 embedded 256x256 chibi PNG badges (`assets/voice_icons/*.png`),
//! or a warm gold-rimmed monogram circle if no PNG exists yet.

use std::path::PathBuf;
use std::time::Duration;

use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Rect, Response, Sense, Stroke,
    TextureHandle, TextureOptions, Ui, Vec2,
};

const INK_BG: Color32 = Color32::from_rgb(0x18, 0x1A, 0x24);
const GOLD_RIM: Color32 = Color32::from_rgb(0xD4, 0xAF, 0x37);
const DISCORD_GREEN: Color32 = Color32::from_rgb(0x23, 0xA5, 0x5A);

fn normalized_key(voice_id: &str) -> String {
    voice_id
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

fn bundled_chibi_bytes(key: &str) -> Option<&'static [u8]> {
    match key {
        "dawkins" => Some(include_bytes!(
            "../../../../../assets/voice_icons/dawkins.png"
        )),
        "jordan" => Some(include_bytes!(
            "../../../../../assets/voice_icons/jordan.png"
        )),
        "lennox" => Some(include_bytes!(
            "../../../../../assets/voice_icons/lennox.png"
        )),
        "mari" => Some(include_bytes!("../../../../../assets/voice_icons/mari.png")),
        "roumie" => Some(include_bytes!(
            "../../../../../assets/voice_icons/roumie.png"
        )),
        "scourby" => Some(include_bytes!(
            "../../../../../assets/voice_icons/scourby.png"
        )),
        "shamoun" => Some(include_bytes!(
            "../../../../../assets/voice_icons/shamoun.png"
        )),
        "shapiro" => Some(include_bytes!(
            "../../../../../assets/voice_icons/shapiro.png"
        )),
        "tovia" => Some(include_bytes!(
            "../../../../../assets/voice_icons/tovia.png"
        )),
        _ => None,
    }
}

/// Friendly subtitle / display name for packaged narrators.
pub fn friendly_subtitle(voice_id: &str) -> &'static str {
    match normalized_key(voice_id).as_str() {
        "dawkins" => "Richard Dawkins",
        "jordan" => "Jordan Peterson",
        "lennox" => "Prof. John Lennox",
        "mari" => "Mar Mari Emmanuel",
        "roumie" => "Jonathan Roumie",
        "scourby" => "Alexander Scourby",
        "shamoun" => "Sam Shamoun",
        "shapiro" => "Ben Shapiro",
        "tovia" => "Rabbi Tovia Singer",
        _ => "Custom Clone",
    }
}

pub fn voices_data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(home).join("Library/Application Support/Metanoia/voices")
    }
    #[cfg(not(target_os = "macos"))]
    {
        PathBuf::from(home).join(".local/share/metanoia/voices")
    }
}

fn custom_avatar_path(key: &str) -> Option<PathBuf> {
    let p = voices_data_dir().join(format!("{key}.png"));
    p.is_file().then_some(p)
}

/// Returns the on-disk chibi PNG path for a voice (materializing a bundled chibi into
/// `voices_data_dir()` if needed so LAN sharing always includes the chibi avatar).
pub fn resolve_avatar_for_export(voice_id: &str) -> Option<PathBuf> {
    let key = normalized_key(voice_id);
    if key.is_empty() {
        return None;
    }
    if let Some(p) = custom_avatar_path(&key) {
        return Some(p);
    }
    if let Some(bytes) = bundled_chibi_bytes(&key) {
        let dir = voices_data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(format!("{key}.png"));
        if std::fs::write(&dest, bytes).is_ok() {
            return Some(dest);
        }
    }
    None
}

/// Clears the cached texture for `voice_id` so newly received LAN avatars appear immediately.
pub fn invalidate_avatar_cache(ctx: &egui::Context, voice_id: &str) {
    let key = normalized_key(voice_id);
    if key.is_empty() {
        return;
    }
    let cache_id = egui::Id::NULL.with(("metanoia.chibi_tex", key));
    ctx.data_mut(|d| d.remove::<Option<TextureHandle>>(cache_id));
}

fn load_texture(ctx: &egui::Context, voice_id: &str) -> Option<TextureHandle> {
    let key = normalized_key(voice_id);
    if key.is_empty() {
        return None;
    }
    let cache_id = egui::Id::NULL.with(("metanoia.chibi_tex", key.clone()));
    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(cache_id)) {
        return cached;
    }

    let png_bytes: Option<Vec<u8>> = custom_avatar_path(&key)
        .and_then(|p| std::fs::read(p).ok())
        .or_else(|| bundled_chibi_bytes(&key).map(|b| b.to_vec()));

    let tex = png_bytes.and_then(|bytes| {
        let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        let color_img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
        Some(ctx.load_texture(format!("chibi_{key}"), color_img, TextureOptions::LINEAR))
    });

    ctx.data_mut(|d| d.insert_temp(cache_id, tex.clone()));
    tex
}

/// Renders a circular Chibi Narrator Avatar with optional Discord-style pulsing green speaking
/// glow ring (when `speaking`) or soft warm gold ring (when `thinking` / `selected`).
pub fn draw_chibi_avatar(
    ui: &mut Ui,
    voice_id: &str,
    diameter: f32,
    speaking: bool,
    thinking: bool,
    selected: bool,
) -> Response {
    let pad = if speaking { 6.0 } else { 3.0 };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::splat(diameter + pad * 2.0), Sense::hover());
    let center = rect.center();
    let radius = diameter * 0.5;

    if speaking {
        let t = ui.input(|i| i.time) as f32;
        let pulse = 0.5 + 0.5 * (t * 4.5).sin();
        ui.painter().circle_filled(
            center,
            radius + 2.0 + 4.5 * pulse,
            Color32::from_rgba_unmultiplied(0x23, 0xA5, 0x5A, (65.0 + 95.0 * pulse) as u8),
        );
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    } else if thinking {
        let t = ui.input(|i| i.time) as f32;
        let pulse = 0.5 + 0.5 * (t * 3.0).sin();
        ui.painter().circle_filled(
            center,
            radius + 1.5 + 3.0 * pulse,
            Color32::from_rgba_unmultiplied(0xD4, 0xAF, 0x37, (45.0 + 60.0 * pulse) as u8),
        );
        ui.ctx().request_repaint_after(Duration::from_millis(80));
    }

    let img_rect = Rect::from_center_size(center, Vec2::splat(diameter));
    ui.painter().circle_filled(center, radius, INK_BG);

    if let Some(tex) = load_texture(ui.ctx(), voice_id) {
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(tex.id(), img_rect, uv, Color32::WHITE);
        // Clip corners subtly with a dark-ink rounded border ring so the badge reads cleanly circular.
        let ring_color = if speaking {
            DISCORD_GREEN
        } else if thinking || selected {
            GOLD_RIM
        } else {
            Color32::from_rgba_unmultiplied(0xD4, 0xAF, 0x37, 130)
        };
        let stroke_w = if speaking {
            3.0
        } else if selected {
            2.4
        } else {
            1.4
        };
        ui.painter().rect_stroke(
            img_rect,
            CornerRadius::same((radius as u8).saturating_add(1)),
            Stroke::new(stroke_w, ring_color),
            egui::StrokeKind::Inside,
        );
    } else {
        let initial = voice_id
            .trim()
            .chars()
            .next()
            .unwrap_or('M')
            .to_ascii_uppercase()
            .to_string();
        let ring_color = if speaking { DISCORD_GREEN } else { GOLD_RIM };
        ui.painter()
            .circle_stroke(center, radius, Stroke::new(2.2, ring_color));
        ui.painter().text(
            center,
            Align2::CENTER_CENTER,
            initial,
            FontId::proportional(diameter * 0.42),
            GOLD_RIM,
        );
    }

    response
}
