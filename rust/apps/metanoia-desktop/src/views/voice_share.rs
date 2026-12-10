//! Dedicated Desktop "Share (LAN)" page for bidirectional voice transfer via QR codes.
//!
//! - **Send (Show QR):** Serves a local cloned voice (WAV + transcript + 256x256 chibi PNG)
//!   over LAN HTTP and displays a scannable QR code (`metanoia://voice-pull?...`).
//! - **Receive (Show QR & Wait):** Opens an ephemeral LAN HTTP inbox and displays a scannable
//!   QR code (`metanoia://voice-push?...`) so a phone or peer can push a voice straight here.
//! - **Connect Peer Link:** Paste a link from another device to either pull from a sender or
//!   push a local voice to a waiting receiver.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use egui::{Color32, CornerRadius, Rect, RichText, Role, Sense, Stroke, TextEdit, Ui, Vec2};
use metanoia_media::voice_share::{
    pack_voice_bundle, parse_share_payload, pull_voice_from_url, push_voice_to_url,
    start_receive_session, start_send_session, QrGrid, ReceivedVoice, SessionStatus, ShareAction,
    VoiceShareSession,
};
use metanoia_state::{Action, SettingsPatch, State};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header};

use crate::tts::VoiceCatalog;

const DISCORD_GREEN: Color32 = Color32::from_rgb(0x23, 0xA5, 0x5A);
const GOLD_ACCENT: Color32 = Color32::from_rgb(0xD4, 0xAF, 0x37);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShareTab {
    Send,
    Receive,
    Connect,
}

#[derive(Debug)]
enum PeerTransferOutcome {
    Pulled(ReceivedVoice),
    Pushed(String),
    Error(String),
}

struct DesktopShareState {
    tab: ShareTab,
    selected_send_voice: String,
    session: Option<VoiceShareSession>,
    last_registered_transfer: u32,
    last_received: Option<ReceivedVoice>,
    peer_link_input: String,
    peer_busy: bool,
    peer_status: Option<(bool, String)>,
    peer_outcome: std::sync::Arc<Mutex<Option<PeerTransferOutcome>>>,
    error_banner: Option<String>,
}

impl Default for DesktopShareState {
    fn default() -> Self {
        Self {
            tab: ShareTab::Send,
            selected_send_voice: String::new(),
            session: None,
            last_registered_transfer: 0,
            last_received: None,
            peer_link_input: String::new(),
            peer_busy: false,
            peer_status: None,
            peer_outcome: std::sync::Arc::new(Mutex::new(None)),
            error_banner: None,
        }
    }
}

fn share_state() -> &'static Mutex<DesktopShareState> {
    static STATE: OnceLock<Mutex<DesktopShareState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(DesktopShareState::default()))
}

/// Switches the Share (LAN) page to Send mode with `voice_id` pre-selected (used by right-click menus).
pub fn select_voice_and_prepare_send(voice_id: &str) {
    if let Ok(mut st) = share_state().lock() {
        if let Some(old) = st.session.take() {
            old.stop();
        }
        st.tab = ShareTab::Send;
        st.selected_send_voice = voice_id.to_ascii_lowercase();
        st.error_banner = None;
    }
}

/// Renders the dedicated Share (LAN) page inside the Voice hub.
pub fn show(ui: &mut Ui, state: &State, voices: &mut VoiceCatalog, actions: &mut Vec<Action>) {
    let p = current_palette(ui.ctx());
    let clones: Vec<_> = voices.clones().into_iter().cloned().collect();

    let Ok(mut st) = share_state().lock() else {
        ui.label("LAN share state unavailable.");
        return;
    };

    // Default selected voice to the active voice (or first available clone).
    if st.selected_send_voice.is_empty() || !clones.iter().any(|c| c.id == st.selected_send_voice) {
        if clones.iter().any(|c| c.id == state.settings.selected_voice) {
            st.selected_send_voice = state.settings.selected_voice.clone();
        } else if let Some(first) = clones.first() {
            st.selected_send_voice = first.id.clone();
        }
    }

    // Poll background Receive session for newly arrived voices and auto-register them.
    if let Some(sess) = &st.session {
        match sess.status() {
            SessionStatus::Waiting => {
                ui.ctx().request_repaint_after(Duration::from_millis(350));
            }
            SessionStatus::Completed {
                received: Some(rec),
                transfers,
                ..
            } if transfers > st.last_registered_transfer => {
                st.last_registered_transfer = transfers;
                let tx = (!rec.transcript.is_empty()).then_some(rec.transcript.clone());
                if voices
                    .register_clone(&rec.name, rec.wav_path.clone(), tx)
                    .is_ok()
                {
                    super::avatar::invalidate_avatar_cache(ui.ctx(), &rec.slug);
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            selected_voice: Some(rec.slug.clone()),
                            ..SettingsPatch::default()
                        },
                    });
                }
                st.last_received = Some(rec);
                ui.ctx().request_repaint_after(Duration::from_millis(350));
            }
            SessionStatus::Completed { .. } => {
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            _ => {}
        }
    }

    // Poll background peer Pull/Push thread outcome.
    let finished = st
        .peer_outcome
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    if let Some(outcome) = finished {
        st.peer_busy = false;
        match outcome {
            PeerTransferOutcome::Pulled(rec) => {
                let tx = (!rec.transcript.is_empty()).then_some(rec.transcript.clone());
                let reg_res = voices.register_clone(&rec.name, rec.wav_path.clone(), tx);
                super::avatar::invalidate_avatar_cache(ui.ctx(), &rec.slug);
                match reg_res {
                    Ok(_) => {
                        actions.push(Action::UpdateSettings {
                            patch: SettingsPatch {
                                selected_voice: Some(rec.slug.clone()),
                                ..SettingsPatch::default()
                            },
                        });
                        st.peer_status =
                            Some((true, format!("Installed '{}' and selected it!", rec.name)));
                        st.last_received = Some(rec);
                    }
                    Err(e) => {
                        st.peer_status = Some((false, format!("Pulled but register failed: {e}")));
                    }
                }
            }
            PeerTransferOutcome::Pushed(name) => {
                st.peer_status = Some((true, format!("Sent '{name}' to peer device!")));
            }
            PeerTransferOutcome::Error(err) => {
                st.peer_status = Some((false, err));
            }
        }
    } else if st.peer_busy {
        ui.ctx().request_repaint_after(Duration::from_millis(120));
    }

    // Header + Mode Switcher
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(14))
        .corner_radius(CornerRadius::same(12))
        .show(ui, |ui| {
            section_header(ui, "LAN Voice Share (QR Code)");
            ui.add_space(space::XS);
            ui.label(
                RichText::new(
                    "Transfer cloned voices (24 kHz WAV + transcript + chibi avatar) directly over Wi-Fi between Mac, PC, and Android. Zero cloud.",
                )
                .size(size::SM)
                .color(p.fg_muted),
            );
            ui.add_space(space::SM);

            ui.horizontal_wrapped(|ui| {
                for (tab, label) in [
                    (ShareTab::Send, "Send a Voice (Show QR)"),
                    (ShareTab::Receive, "Receive a Voice (Show QR)"),
                    (ShareTab::Connect, "Connect Peer Link"),
                ] {
                    let btn = pill_button(ui, label, st.tab == tab);
                    super::set_label(&btn, Role::Tab, label);
                    if btn.clicked() && st.tab != tab {
                        if let Some(old) = st.session.take() {
                            old.stop();
                        }
                        st.last_registered_transfer = 0;
                        st.error_banner = None;
                        st.tab = tab;
                    }
                }
            });
        });

    ui.add_space(space::SM);

    if let Some(err) = &st.error_banner {
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(0xE0, 0x48, 0x48, 28))
            .stroke(Stroke::new(1.0, Color32::from_rgb(0xE0, 0x48, 0x48)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.label(RichText::new(err).size(size::SM).color(p.fg_primary));
            });
        ui.add_space(space::SM);
    }

    match st.tab {
        ShareTab::Send => render_send_tab(ui, &mut st, &clones),
        ShareTab::Receive => render_receive_tab(ui, &mut st),
        ShareTab::Connect => render_connect_tab(ui, &mut st, &clones),
    }
}

fn render_send_tab(ui: &mut Ui, st: &mut DesktopShareState, clones: &[crate::tts::VoiceEntry]) {
    let p = current_palette(ui.ctx());
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(14))
        .corner_radius(CornerRadius::same(12))
        .show(ui, |ui| {
            section_header(ui, "1. Pick a Voice to Send");
            ui.add_space(space::XS);
            if clones.is_empty() {
                ui.label(
                    RichText::new("No cloned voices available yet. Clone one in Voice Studio first.")
                        .size(size::SM)
                        .color(p.fg_muted),
                );
                return;
            }

            let avail = ui.available_width().max(150.0);
            let gap = 8.0_f32;
            let min_chip_w = 148.0_f32;
            let cols = ((avail + gap) / (min_chip_w + gap)).floor().max(1.0) as usize;
            let chip_inner_w =
                (((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32) - 16.0)
                    .clamp(112.0, 180.0);
            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
            for row in clones.chunks(cols) {
                ui.horizontal(|ui| {
                    for entry in row {
                        let selected = st.selected_send_voice == entry.id;
                        let fill = if selected {
                            Color32::from_rgba_unmultiplied(0xD4, 0xAF, 0x37, 28)
                        } else {
                            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 8)
                        };
                        let stroke = if selected {
                            Stroke::new(1.5, GOLD_ACCENT)
                        } else {
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 20))
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                ui.set_width(chip_inner_w);
                                ui.horizontal(|ui| {
                                    super::avatar::draw_chibi_avatar(
                                        ui,
                                        &entry.id,
                                        32.0,
                                        false,
                                        false,
                                        selected,
                                    );
                                    let btn = pill_button(ui, &entry.label, selected);
                                    if btn.clicked() {
                                        st.selected_send_voice = entry.id.clone();
                                        if let Some(old) = st.session.take() {
                                            old.stop();
                                        }
                                        st.error_banner = None;
                                    }
                                });
                            });
                    }
                });
            }

            ui.add_space(space::SM);
            let is_active = st.session.is_some();
            ui.horizontal(|ui| {
                let start_label = if is_active {
                    "Regenerate Send QR"
                } else {
                    "Generate Send QR Code"
                };
                let start_btn = pill_button(ui, start_label, true);
                super::set_label(&start_btn, Role::Button, start_label);
                if start_btn.clicked() {
                    if let Some(old) = st.session.take() {
                        old.stop();
                    }
                    st.error_banner = None;
                    if let Some(entry) = clones.iter().find(|c| c.id == st.selected_send_voice) {
                        if let Some(wav) = &entry.reference_audio {
                            let avatar_path = super::avatar::resolve_avatar_for_export(&entry.id);
                            let tx = entry.reference_text.as_deref().unwrap_or("");
                            match start_send_session(
                                &entry.label,
                                tx,
                                wav,
                                avatar_path.as_deref(),
                            ) {
                                Ok(sess) => st.session = Some(sess),
                                Err(e) => st.error_banner = Some(e),
                            }
                        } else {
                            st.error_banner =
                                Some("Selected voice has no reference WAV file.".to_string());
                        }
                    }
                }
                if is_active {
                    let stop_btn = pill_button(ui, "Stop Sharing", false);
                    if stop_btn.clicked() {
                        if let Some(old) = st.session.take() {
                            old.stop();
                        }
                    }
                }
            });

            if let Some(sess) = &st.session {
                ui.add_space(space::MD);
                render_active_qr_card(
                    ui,
                    sess,
                    "Scan this QR on your phone (or paste the link on another computer) to pull & auto-install this voice.",
                );
            }
        });
}

fn render_receive_tab(ui: &mut Ui, st: &mut DesktopShareState) {
    let p = current_palette(ui.ctx());
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(14))
        .corner_radius(CornerRadius::same(12))
        .show(ui, |ui| {
            section_header(ui, "Receive a Voice from Phone or PC");
            ui.add_space(space::XS);
            ui.label(
                RichText::new(
                    "Generate a receiver QR code and wait. When a phone or computer scans it and sends a voice, it installs automatically here.",
                )
                .size(size::SM)
                .color(p.fg_muted),
            );
            ui.add_space(space::SM);

            let is_active = st.session.is_some();
            ui.horizontal(|ui| {
                let btn_label = if is_active {
                    "New Receiver QR"
                } else {
                    "Start Receiving (Show QR)"
                };
                let start_btn = pill_button(ui, btn_label, true);
                super::set_label(&start_btn, Role::Button, btn_label);
                if start_btn.clicked() {
                    if let Some(old) = st.session.take() {
                        old.stop();
                    }
                    st.last_registered_transfer = 0;
                    st.error_banner = None;
                    let voices_dir = super::avatar::voices_data_dir();
                    match start_receive_session(voices_dir) {
                        Ok(sess) => st.session = Some(sess),
                        Err(e) => st.error_banner = Some(e),
                    }
                }
                if is_active {
                    let stop_btn = pill_button(ui, "Stop Listening", false);
                    if stop_btn.clicked() {
                        if let Some(old) = st.session.take() {
                            old.stop();
                        }
                    }
                }
            });

            if let Some(sess) = &st.session {
                ui.add_space(space::MD);
                render_active_qr_card(
                    ui,
                    sess,
                    "Scan this QR from a phone or paste the link on a sender PC to push a voice directly into this computer.",
                );
            }

            if let Some(rec) = &st.last_received {
                ui.add_space(space::MD);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(0x23, 0xA5, 0x5A, 24))
                    .stroke(Stroke::new(1.0, DISCORD_GREEN))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            super::avatar::draw_chibi_avatar(
                                ui,
                                &rec.slug,
                                52.0,
                                true,
                                false,
                                true,
                            );
                            ui.add_space(space::SM);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(format!("Received '{}'!", rec.name))
                                        .size(size::MD)
                                        .strong()
                                        .color(DISCORD_GREEN),
                                );
                                ui.label(
                                    RichText::new(
                                        "Saved WAV + transcript + avatar and selected as active narrator.",
                                    )
                                    .size(size::SM)
                                    .color(p.fg_muted),
                                );
                            });
                        });
                    });
            }
        });
}

fn render_connect_tab(ui: &mut Ui, st: &mut DesktopShareState, clones: &[crate::tts::VoiceEntry]) {
    let p = current_palette(ui.ctx());
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(14))
        .corner_radius(CornerRadius::same(12))
        .show(ui, |ui| {
            section_header(ui, "Connect to Another Device");
            ui.add_space(space::XS);
            ui.label(
                RichText::new(
                    "Paste a Metanoia share link (metanoia://voice-pull?... or metanoia://voice-push?...) from a phone or PC on your Wi-Fi.",
                )
                .size(size::SM)
                .color(p.fg_muted),
            );
            ui.add_space(space::SM);

            ui.add(
                TextEdit::singleline(&mut st.peer_link_input)
                    .desired_width(f32::INFINITY)
                    .hint_text("metanoia://voice-pull?url=http://192.168.x.x:..."),
            );
            ui.add_space(space::SM);

            let parsed = parse_share_payload(&st.peer_link_input);
            match &parsed {
                Ok(ShareAction::Pull { url, name }) => {
                    let label = match name {
                        Some(n) if !n.is_empty() => format!("Pull & Install '{n}'"),
                        _ => "Pull & Install Voice".to_string(),
                    };
                    let btn = pill_button(ui, &label, true);
                    if btn.clicked() && !st.peer_busy {
                        st.peer_busy = true;
                        st.peer_status = Some((true, "Pulling voice over LAN...".to_string()));
                        let url = url.clone();
                        let voices_dir = super::avatar::voices_data_dir();
                        let out = std::sync::Arc::clone(&st.peer_outcome);
                        std::thread::spawn(move || {
                            let res = match pull_voice_from_url(&url, &voices_dir) {
                                Ok(rec) => PeerTransferOutcome::Pulled(rec),
                                Err(e) => PeerTransferOutcome::Error(e),
                            };
                            if let Ok(mut guard) = out.lock() {
                                *guard = Some(res);
                            }
                        });
                    }
                }
                Ok(ShareAction::Push { url }) => {
                    ui.label(
                        RichText::new("Detected Receiver Inbox! Choose which local voice to push:")
                            .size(size::SM)
                            .color(GOLD_ACCENT),
                    );
                    ui.add_space(space::XS);
                    ui.horizontal_wrapped(|ui| {
                        for entry in clones {
                            let sel = st.selected_send_voice == entry.id;
                            if pill_button(ui, &entry.label, sel).clicked() {
                                st.selected_send_voice = entry.id.clone();
                            }
                        }
                    });
                    ui.add_space(space::SM);
                    let push_btn = pill_button(ui, "Push Selected Voice to Peer", true);
                    if push_btn.clicked() && !st.peer_busy {
                        if let Some(entry) = clones.iter().find(|c| c.id == st.selected_send_voice) {
                            if let Some(wav) = &entry.reference_audio {
                                let avatar_path =
                                    super::avatar::resolve_avatar_for_export(&entry.id);
                                let tx = entry.reference_text.clone().unwrap_or_default();
                                let label = entry.label.clone();
                                let wav = wav.clone();
                                let url = url.clone();
                                let out = std::sync::Arc::clone(&st.peer_outcome);
                                st.peer_busy = true;
                                st.peer_status =
                                    Some((true, format!("Pushing '{label}' over LAN...")));
                                std::thread::spawn(move || {
                                    let res = match pack_voice_bundle(
                                        &label,
                                        &tx,
                                        &wav,
                                        avatar_path.as_deref(),
                                    )
                                    .and_then(|bytes| push_voice_to_url(&url, &bytes))
                                    {
                                        Ok(name) => PeerTransferOutcome::Pushed(name),
                                        Err(e) => PeerTransferOutcome::Error(e),
                                    };
                                    if let Ok(mut guard) = out.lock() {
                                        *guard = Some(res);
                                    }
                                });
                            }
                        }
                    }
                }
                Err(_) if !st.peer_link_input.trim().is_empty() => {
                    ui.label(
                        RichText::new(
                            "Paste a valid metanoia://voice-pull, metanoia://voice-push, or http:// LAN URL.",
                        )
                        .size(size::SM)
                        .color(p.fg_muted),
                    );
                }
                _ => {}
            }

            if let Some((ok, msg)) = &st.peer_status {
                ui.add_space(space::SM);
                ui.label(
                    RichText::new(msg)
                        .size(size::SM)
                        .color(if *ok { DISCORD_GREEN } else { Color32::from_rgb(0xE0, 0x55, 0x55) }),
                );
            }
        });
}

fn render_active_qr_card(ui: &mut Ui, sess: &VoiceShareSession, instruction: &str) {
    let p = current_palette(ui.ctx());
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 8))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 24),
        ))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            let narrow = ui.available_width() < 500.0;
            let render_details = |ui: &mut Ui| {
                if let Some(name) = sess.voice_name() {
                    ui.label(
                        RichText::new(format!("Sharing: {name}"))
                            .size(size::MD)
                            .strong()
                            .color(p.fg_primary),
                    );
                } else {
                    ui.label(
                        RichText::new("Waiting for Incoming Voice")
                            .size(size::MD)
                            .strong()
                            .color(p.fg_primary),
                    );
                }
                ui.add_space(space::XS);
                ui.label(RichText::new(instruction).size(size::SM).color(p.fg_muted));
                ui.add_space(space::SM);

                let (status_color, status_text) = match sess.status() {
                    SessionStatus::Waiting => (
                        GOLD_ACCENT,
                        format!("Listening on {}:{}...", sess.lan_ip(), sess.port()),
                    ),
                    SessionStatus::Completed {
                        voice_name,
                        transferred_bytes,
                        transfers,
                        ..
                    } => (
                        DISCORD_GREEN,
                        format!(
                            "Transfer complete! '{voice_name}' ({} KB, {transfers}x)",
                            (transferred_bytes / 1024).max(1)
                        ),
                    ),
                    SessionStatus::Error { message } => (
                        Color32::from_rgb(0xE0, 0x55, 0x55),
                        format!("Error: {message}"),
                    ),
                    SessionStatus::Stopped => (p.fg_muted, "Session stopped.".to_string()),
                };
                ui.label(
                    RichText::new(status_text)
                        .size(size::SM)
                        .strong()
                        .color(status_color),
                );
                ui.add_space(space::SM);

                ui.label(
                    RichText::new(sess.qr_payload())
                        .size(size::XS)
                        .monospace()
                        .color(p.fg_muted),
                );
                ui.add_space(space::XS);
                if pill_button(ui, "Copy Share Link", false).clicked() {
                    ui.ctx().copy_text(sess.qr_payload().to_string());
                }
            };
            if narrow {
                ui.vertical(|ui| {
                    draw_qr_code(ui, sess.qr_grid(), 196.0);
                    ui.add_space(space::SM);
                    render_details(ui);
                });
            } else {
                ui.horizontal(|ui| {
                    draw_qr_code(ui, sess.qr_grid(), 210.0);
                    ui.add_space(space::MD);
                    ui.vertical(render_details);
                });
            }
        });
}

/// Paints a crisp, scannable QR code with a white 4-module quiet zone.
fn draw_qr_code(ui: &mut Ui, grid: &QrGrid, pixel_size: f32) {
    let quiet = 4usize;
    let total_modules = grid.width + quiet * 2;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(pixel_size), Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, CornerRadius::same(10), Color32::WHITE);
    if total_modules == 0 {
        return;
    }

    let cell = (pixel_size / total_modules as f32).floor().max(1.0);
    let actual_size = cell * total_modules as f32;
    let origin = rect.min + Vec2::splat((pixel_size - actual_size) * 0.5);

    for row in 0..grid.width {
        for col in 0..grid.width {
            if grid.modules[row * grid.width + col] {
                let x = origin.x + (col + quiet) as f32 * cell;
                let y = origin.y + (row + quiet) as f32 * cell;
                let cell_rect = Rect::from_min_size(egui::pos2(x, y), Vec2::splat(cell + 0.25));
                painter.rect_filled(cell_rect, 0.0, Color32::BLACK);
            }
        }
    }
}
