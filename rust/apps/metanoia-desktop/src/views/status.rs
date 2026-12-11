//! Professional full-width studio status bar docked across the bottom edge of the workspace
//! (inspired by the classic Zig Metanoia status bar): passage & selection on the left, live TTS
//! narrator telemetry, LAN cache indicator, and build version on the right.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Rect, RichText, Stroke, Ui};
use metanoia_qwen::cpu::{preflight_headroom, HeadroomTier, PreflightHeadroom};
use metanoia_state::{Job, State, TtsStatus};
use metanoia_ui::tokens::size;
use metanoia_ui::{current_palette, toast};

use super::busy;
use crate::format::{passage_title, witness_short};
use crate::glass::GlassPanels;

const DISCORD_GREEN: Color32 = Color32::from_rgb(0x23, 0xA5, 0x5A);
const GOLD_ACCENT: Color32 = Color32::from_rgb(0xD4, 0xAF, 0x37);
const AMBER_WARN: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);

fn cached_headroom() -> PreflightHeadroom {
    static CACHE: OnceLock<Mutex<(Instant, PreflightHeadroom)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new((Instant::now(), preflight_headroom())));
    if let Ok(mut guard) = lock.lock() {
        if guard.0.elapsed() >= Duration::from_secs(10) {
            *guard = (Instant::now(), preflight_headroom());
        }
        guard.1.clone()
    } else {
        preflight_headroom()
    }
}

pub fn show(
    ui: &mut Ui,
    rect: Rect,
    state: &State,
    last_error: Option<&str>,
    _sink: &mut GlassPanels<'_>,
) {
    let p = current_palette(ui.ctx());

    // Sleek dark-glass docked bar with crisp hairline border.
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(0x11, 0x14, 0x1F, 228),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 22)),
        egui::StrokeKind::Inside,
    );

    let inner = rect.shrink2(egui::vec2(12.0, 2.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.horizontal_centered(|ui| {
            // LEFT: Active passage, witness, verse count, selection & errors
            if busy(state) {
                ui.spinner();
            }
            let left_text = match &state.chapter {
                Job::Loading => format!("Loading {}", passage_title(&state.passage)),
                Job::Failed(err) => format!("Load error: {err}"),
                Job::Ready(verses) if verses.is_empty() => format!(
                    "{} · Not in {}",
                    passage_title(&state.passage),
                    witness_short(&state.passage.version)
                ),
                Job::Ready(verses) => {
                    let sel = state
                        .selection
                        .iter()
                        .next()
                        .map(|v| format!(" · v.{v}"))
                        .unwrap_or_default();
                    format!(
                        "{} · {} · {} verses{sel}",
                        passage_title(&state.passage),
                        witness_short(&state.passage.version),
                        verses.len(),
                    )
                }
                Job::Idle => passage_title(&state.passage),
            };
            ui.add(
                egui::Label::new(RichText::new(left_text).size(size::XS).color(p.fg_primary))
                    .truncate(),
            );

            let error = state.user_error.as_deref().or(last_error);
            if let Some(err) = error {
                ui.add_space(6.0);
                toast(ui, err, true);
            }

            // RIGHT: Version | LAN cache status | Active Narrator & TTS telemetry
            if rect.width() >= 520.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .size(size::XS)
                            .monospace()
                            .color(p.fg_muted),
                    );
                    bar_sep(ui);

                    // LAN cache indicator
                    if rect.width() >= 640.0 {
                        ui.label(
                            RichText::new("LAN :8788")
                                .size(size::XS)
                                .monospace()
                                .color(p.fg_muted),
                        );
                        status_dot(ui, DISCORD_GREEN);
                        bar_sep(ui);
                    }

                    // Adaptive Preflight Headroom indicator (morphs cleanly with window width)
                    let headroom = cached_headroom();
                    let (hr_dot, hr_text) = match headroom.tier {
                        HeadroomTier::Full => (
                            DISCORD_GREEN,
                            if rect.width() >= 760.0 {
                                format!("Full · {}T", headroom.recommended_threads)
                            } else {
                                format!("{}T", headroom.recommended_threads)
                            },
                        ),
                        HeadroomTier::Balanced => (
                            GOLD_ACCENT,
                            if rect.width() >= 760.0 {
                                format!("Balanced · {}T", headroom.recommended_threads)
                            } else {
                                format!("{}T", headroom.recommended_threads)
                            },
                        ),
                        HeadroomTier::Saver => (
                            AMBER_WARN,
                            if rect.width() >= 760.0 {
                                if headroom.low_power_mode {
                                    format!("Low Power · {}T", headroom.recommended_threads)
                                } else {
                                    format!("Saver · {}T", headroom.recommended_threads)
                                }
                            } else if headroom.low_power_mode {
                                "LP".to_owned()
                            } else {
                                format!("{}T", headroom.recommended_threads)
                            },
                        ),
                    };
                    let hr_resp =
                        ui.label(RichText::new(hr_text).size(size::XS).monospace().color(
                            if headroom.tier == HeadroomTier::Saver {
                                AMBER_WARN
                            } else {
                                p.fg_muted
                            },
                        ));
                    let hr_tip = format!(
                        "{} (cores: {}, threads: {}, prefetch cap: {} verse(s))",
                        headroom.advisory,
                        headroom.total_cores,
                        headroom.recommended_threads,
                        headroom.max_prefetch_verses
                    );
                    hr_resp.on_hover_text(hr_tip);
                    status_dot(ui, hr_dot);
                    bar_sep(ui);

                    // Live Voice / TTS telemetry
                    let (dot_color, tts_label) = match (state.tts.status, state.tts.current_verse) {
                        (TtsStatus::Playing, Some(v)) => (DISCORD_GREEN, format!("Speaking v.{v}")),
                        (TtsStatus::Playing, None) => (DISCORD_GREEN, "Speaking".to_owned()),
                        (TtsStatus::Synthesizing, Some(v)) => {
                            (GOLD_ACCENT, format!("Synthesizing v.{v}…"))
                        }
                        (TtsStatus::Synthesizing, None) => {
                            (GOLD_ACCENT, "Synthesizing…".to_owned())
                        }
                        (TtsStatus::Paused, Some(v)) => (GOLD_ACCENT, format!("Paused v.{v}")),
                        (TtsStatus::Paused, None) => (GOLD_ACCENT, "Paused".to_owned()),
                        (TtsStatus::Idle, _) => (p.fg_muted, "Ready".to_owned()),
                    };
                    let voice_tag = state.settings.selected_voice.trim();
                    let voice_display = if voice_tag.is_empty() {
                        "No voice".to_owned()
                    } else {
                        let mut chars = voice_tag.chars();
                        match chars.next() {
                            Some(c) => format!("{}{}", c.to_ascii_uppercase(), chars.as_str()),
                            None => voice_tag.to_owned(),
                        }
                    };
                    ui.label(
                        RichText::new(format!(
                            "{voice_display} · {:.2}x · {tts_label}",
                            state.settings.speech_speed
                        ))
                        .size(size::XS)
                        .color(
                            if state.tts.status == TtsStatus::Playing {
                                DISCORD_GREEN
                            } else {
                                p.fg_primary
                            },
                        ),
                    );
                    status_dot(ui, dot_color);
                });
            }
        });
    });
}

fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.2, color);
}

fn bar_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 38)),
    );
}
