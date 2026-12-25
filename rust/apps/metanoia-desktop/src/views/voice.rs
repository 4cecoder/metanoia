//! Voice tab: desktop narration controls (Play/Pause/Stop), speech speed,
//! narrator library, and the entry to the "Clone a voice" wizard (see `voice_wizard`).

use egui::{RichText, Role, ScrollArea, Slider, TextEdit, Ui};
use metanoia_asr::verify::Verdict;
use metanoia_state::{Action, SettingsPatch, State, TtsStatus};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header, toast};

use metanoia_telemetry::Telemetry;

use crate::format::passage_title;
use crate::telemetry_log;
use crate::tts::{DesktopAudioSink, VoiceCatalog};
use crate::ui_registry::record;
use crate::voice_capture::VoiceCaptureState;

const VOICE_SUBPAGE_KEY: &str = "metanoia.voice.subpage";

pub(super) const PACKS: u8 = 5;

/// Switches the Voice Hub to a specific subpage (0=Narrate, 1=Narrators, 2=Studio, 3=Share LAN, 4=Models, 5=Packs).
pub fn open_subpage(ctx: &egui::Context, idx: u8) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(VOICE_SUBPAGE_KEY), idx));
}

/// Opens the Voice Hub directly on the Share (LAN) QR page.
pub fn open_share_subpage(ctx: &egui::Context) {
    open_subpage(ctx, 3);
}

pub fn content(
    ui: &mut Ui,
    state: &State,
    voices: &mut VoiceCatalog,
    capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
    telemetry: Option<&Telemetry>,
    actions: &mut Vec<Action>,
) {
    if capture.wizard.open {
        super::voice_wizard::show(ui, voices, capture, audio_sink, actions);
        return;
    }
    let p = current_palette(ui.ctx());
    let model_dir = resolve_qwen_model_dir(&state.settings.custom_model_dir);
    metanoia_media::start_lan_cache_server(model_dir.clone());
    let subpage_id = egui::Id::unique(VOICE_SUBPAGE_KEY);
    let mut subpage: u8 = ui.data(|d| d.get_temp::<u8>(subpage_id).unwrap_or(0));

    // Keep downloads visible even when the tab strip wraps.
    ui.horizontal_wrapped(|ui| {
        for (idx, label) in [
            (0u8, "Narrate"),
            (1u8, "Narrators"),
            (PACKS, "Voice packs"),
            (2u8, "Voice Studio"),
            (3u8, "Share (LAN)"),
            (4u8, "Models & LAN"),
        ] {
            let btn = pill_button(ui, label, subpage == idx);
            super::set_label(&btn, Role::Tab, label);
            if btn.clicked() {
                subpage = idx;
            }
        }
        ui.add_space(space::SM);
        let open = pill_button(ui, "Clone a voice", true);
        super::set_label(&open, Role::Button, "Clone a voice");
        if open.clicked() {
            capture.open_wizard();
        }
    });
    ui.data_mut(|d| d.insert_temp(subpage_id, subpage));
    ui.add_space(space::SM);

    // Keep progress in view while browsing a long list on a small display.
    let active = download_status(ui, voices, audio_sink);
    if matches!(subpage, 0 | 2 | PACKS | 4) {
        let files = missing_speech_models(&model_dir);
        if !files.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Local narration and voice cloning need speech models.");
                let mb = files
                    .iter()
                    .map(|f| f.size)
                    .sum::<u64>()
                    .div_ceil(1_000_000);
                ui.add_enabled_ui(active.is_none(), |ui| {
                    let setup = pill_button(ui, &format!("Install speech models ({mb} MB)"), true);
                    super::set_label(&setup, Role::Button, "Install speech models");
                    if setup.clicked() {
                        start_desktop_model_download(files, model_dir.clone(), ui.ctx().clone());
                    }
                });
            });
        }
    }
    ScrollArea::vertical()
        .id_salt(("metanoia.voice.scroll", subpage))
        .auto_shrink([false, false])
        .show(ui, |ui| match subpage {
            0 => {
                // Page 0: Focused Narration Controls + Delivery + Quick Voice Lab
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        section_header(ui, "Voice Narration");
                        ui.add_space(space::XS);

                        let status_text = match (state.tts.status, state.tts.current_verse) {
                            (TtsStatus::Idle, _) => "Ready".to_string(),
                            (TtsStatus::Synthesizing, Some(v)) => format!("Synthesizing verse {v}..."),
                            (TtsStatus::Synthesizing, None) => "Synthesizing...".to_string(),
                            (TtsStatus::Playing, Some(v)) => format!("Playing verse {v}"),
                            (TtsStatus::Playing, None) => "Playing".to_string(),
                            (TtsStatus::Paused, Some(v)) => format!("Paused at verse {v}"),
                            (TtsStatus::Paused, None) => "Paused".to_string(),
                        };
                        let is_speaking = state.tts.status == TtsStatus::Playing;
                        let is_thinking = state.tts.status == TtsStatus::Synthesizing;
                        ui.horizontal(|ui| {
                            super::avatar::draw_chibi_avatar(
                                ui,
                                &state.settings.selected_voice,
                                68.0,
                                is_speaking,
                                is_thinking,
                                true,
                            );
                            ui.add_space(space::SM);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(passage_title(&state.passage))
                                            .size(size::MD)
                                            .strong()
                                            .color(p.fg_primary),
                                    );
                                    ui.label(
                                        RichText::new(format!("· {status_text}"))
                                            .size(size::MD)
                                            .color(if is_speaking {
                                                egui::Color32::from_rgb(0x23, 0xA5, 0x5A)
                                            } else {
                                                p.fg_muted
                                            }),
                                    );
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {}",
                                        voices.label_for(&state.settings.selected_voice),
                                        super::avatar::friendly_subtitle(&state.settings.selected_voice),
                                    ))
                                    .size(size::SM)
                                    .color(p.fg_muted),
                                );
                            });
                        });
                        ui.add_space(space::SM);

                        // Transport controls: Play / Pause / Stop / Test voice.
                        ui.horizontal(|ui| {
                            let is_playing = state.tts.status == TtsStatus::Playing;
                            let is_paused = state.tts.status == TtsStatus::Paused;
                            let is_busy = state.tts.status == TtsStatus::Synthesizing;

                            let play_label = if is_paused { "Resume" } else { "Play" };
                            let play = pill_button(ui, play_label, is_playing || is_busy);
                            record(&play, Role::Button, "Play narration", None);
                            if play.clicked() {
                                actions.push(Action::TtsPlay);
                            }

                            let pause = pill_button(ui, "Pause", is_paused);
                            record(&pause, Role::Button, "Pause narration", None);
                            if pause.clicked() {
                                actions.push(Action::TtsPause);
                            }

                            let stop = pill_button(ui, "Stop", false);
                            record(&stop, Role::Button, "Stop narration", None);
                            if stop.clicked() {
                                actions.push(Action::TtsStop);
                            }

                            let test = pill_button(ui, "Test voice", false);
                            record(&test, Role::Button, "Test voice", None);
                            if test.clicked() {
                                actions.push(Action::TtsTestVoice);
                            }
                        });

                        // Verse actions act on the lowest selected verse of the loaded chapter.
                        let selected = state.selection.iter().next().copied();
                        ui.add_space(space::XS);
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(selected.is_some(), |ui| {
                                let from = pill_button(ui, "Play from verse", false);
                                record(&from, Role::Button, "Play from verse", None);
                                if from.clicked() {
                                    if let Some(verse) = selected {
                                        actions.push(Action::TtsPlayFrom { verse });
                                    }
                                }

                                let speak = pill_button(ui, "Speak verse", false);
                                record(&speak, Role::Button, "Speak verse", None);
                                if speak.clicked() {
                                    if let Some(number) = selected {
                                        actions.push(Action::TtsSpeakVerse { number });
                                    }
                                }

                                let rerender = pill_button(ui, "Re-render verse", false);
                                record(&rerender, Role::Button, "Re-render verse", None);
                                if rerender.clicked() {
                                    if let Some(number) = selected {
                                        actions.push(Action::TtsRerenderVerse { number });
                                    }
                                }
                            });
                        });

                        if let Some(err) = audio_sink.and_then(DesktopAudioSink::last_error) {
                            ui.add_space(space::SM);
                            toast(ui, &err, true);
                        }
                    });

                ui.add_space(space::SM);

                // Delivery & Reader Sync card
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        section_header(ui, "Delivery & Reader Sync");
                        ui.add_space(space::XS);
                        let mut speed = state.settings.speech_speed;
                        ui.horizontal(|ui| {
                            let lbl = ui.label(RichText::new("Speech speed").color(p.fg_muted));
                            let slider = ui.add(
                                Slider::new(&mut speed, 0.5..=2.0)
                                    .step_by(0.05)
                                    .suffix("x")
                                    .show_value(false),
                            );
                            let slider = slider.labelled_by(lbl.id);
                            super::set_label(&slider, Role::Slider, "Speech speed");
                            ui.label(RichText::new(format!("{speed:.2}x")).color(p.fg_muted));
                            if slider.changed() {
                                actions.push(Action::UpdateSettings {
                                    patch: SettingsPatch {
                                        speech_speed: Some(speed),
                                        ..SettingsPatch::default()
                                    },
                                });
                            }
                        });

                        let mut pitch = state.settings.speech_pitch;
                        ui.horizontal(|ui| {
                            let lbl = ui.label(RichText::new("Speech pitch").color(p.fg_muted));
                            let slider = ui.add(
                                Slider::new(&mut pitch, 0.5..=2.0)
                                    .step_by(0.05)
                                    .suffix("x")
                                    .show_value(false),
                            );
                            let slider = slider.labelled_by(lbl.id);
                            super::set_label(&slider, Role::Slider, "Speech pitch");
                            ui.label(RichText::new(format!("{pitch:.2}x")).color(p.fg_muted));
                            if slider.changed() {
                                actions.push(Action::UpdateSettings {
                                    patch: SettingsPatch {
                                        speech_pitch: Some(pitch),
                                        ..SettingsPatch::default()
                                    },
                                });
                            }
                        });

                        ui.horizontal(|ui| {
                            let mut auto_scroll = state.settings.auto_scroll_during_tts;
                            let auto_label = "Auto-scroll during narration";
                            let auto = ui.checkbox(&mut auto_scroll, auto_label);
                            super::set_label(&auto, Role::CheckBox, auto_label);
                            if auto.changed() {
                                actions.push(Action::UpdateSettings {
                                    patch: SettingsPatch {
                                        auto_scroll_during_tts: Some(auto_scroll),
                                        ..SettingsPatch::default()
                                    },
                                });
                            }

                            let mut speak_defs = state.settings.speak_definitions_on_tap;
                            let defs_label = "Speak definitions on tap";
                            let defs = ui.checkbox(&mut speak_defs, defs_label);
                            super::set_label(&defs, Role::CheckBox, defs_label);
                            if defs.changed() {
                                actions.push(Action::UpdateSettings {
                                    patch: SettingsPatch {
                                        speak_definitions_on_tap: Some(speak_defs),
                                        ..SettingsPatch::default()
                                    },
                                });
                            }
                        });
                    });

                ui.add_space(space::SM);

                // Quick Voice Lab card (keeps kittest & rapid auditioning right at hand)
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        voice_lab_section(ui, state, actions);
                    });
            }
            1 => {
                // Page 1: Cloned Narrators ONLY (no Qwen3 default narrators) + Whisper verifier
                let ctx = ui.ctx().clone();
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        section_header(ui, "Cloned Narrators");
                        ui.add_space(space::XS);
                        let active_id = state.settings.selected_voice.to_ascii_lowercase();
                        let clones = voices.clones();
                        if clones.is_empty() {
                            ui.label(
                                RichText::new("No narrators yet. Download a pack or record a voice in Voice Studio.")
                                    .size(size::SM)
                                    .color(p.fg_muted),
                            );
                            let packs = pill_button(ui, "Download voice packs", true);
                            super::set_label(&packs, Role::Button, "Download voice packs");
                            if packs.clicked() {
                                open_subpage(ui.ctx(), PACKS);
                            }
                        } else {
                            let is_speaking = state.tts.status == TtsStatus::Playing;
                            let is_thinking = state.tts.status == TtsStatus::Synthesizing;
                            let avail = ui.available_width().max(140.0);
                            let gap = 10.0_f32;
                            let min_card_w = 138.0_f32;
                            let cols = ((avail + gap) / (min_card_w + gap))
                                .floor()
                                .max(1.0) as usize;
                            let card_outer_w = ((avail - gap * (cols.saturating_sub(1) as f32))
                                / cols as f32)
                                .clamp(116.0, 176.0);
                            let card_inner_w = (card_outer_w - 20.0).max(96.0);
                            ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                            for row in clones.chunks(cols) {
                                ui.horizontal(|ui| {
                                    for entry in row {
                                        let selected = active_id == entry.id;
                                        let card_fill = if selected {
                                            egui::Color32::from_rgba_unmultiplied(0xD4, 0xAF, 0x37, 26)
                                        } else {
                                            egui::Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 8)
                                        };
                                        let card_stroke = if selected {
                                            egui::Stroke::new(
                                                1.5,
                                                egui::Color32::from_rgb(0xD4, 0xAF, 0x37),
                                            )
                                        } else {
                                            egui::Stroke::new(
                                                1.0,
                                                egui::Color32::from_rgba_unmultiplied(
                                                    0xFF, 0xFF, 0xFF, 22,
                                                ),
                                            )
                                        };
                                        let mut picked = false;
                                        egui::Frame::new()
                                            .fill(card_fill)
                                            .stroke(card_stroke)
                                            .corner_radius(egui::CornerRadius::same(14))
                                            .inner_margin(egui::Margin::symmetric(10, 10))
                                            .show(ui, |ui| {
                                                ui.set_width(card_inner_w);
                                                ui.vertical_centered(|ui| {
                                                    let av = super::avatar::draw_chibi_avatar(
                                                        ui,
                                                        &entry.id,
                                                        64.0,
                                                        selected && is_speaking,
                                                        selected && is_thinking,
                                                        selected,
                                                    );
                                                    let av_click =
                                                        av.interact(egui::Sense::click());
                                                    super::context_menu::attach_voice_card_menu(
                                                        &av_click,
                                                        &entry.id,
                                                        &entry.label,
                                                        selected,
                                                        actions,
                                                    );
                                                    if av_click.clicked() {
                                                        picked = true;
                                                    }
                                                    ui.add_space(4.0);
                                                    let btn = pill_button(ui, &entry.label, selected);
                                                    super::set_label(&btn, Role::Button, &entry.label);
                                                    super::context_menu::attach_voice_card_menu(
                                                        &btn,
                                                        &entry.id,
                                                        &entry.label,
                                                        selected,
                                                        actions,
                                                    );
                                                    if btn.clicked() {
                                                        picked = true;
                                                    }
                                                    ui.label(
                                                        RichText::new(
                                                            super::avatar::friendly_subtitle(
                                                                &entry.id,
                                                            ),
                                                        )
                                                        .size(size::XS)
                                                        .color(p.fg_muted),
                                                    );
                                                });
                                            });
                                        if picked {
                                            actions.push(Action::UpdateSettings {
                                                patch: SettingsPatch {
                                                    selected_voice: Some(entry.id.clone()),
                                                    ..SettingsPatch::default()
                                                },
                                            });
                                        }
                                    }
                                });
                            }
                        }
                    });
                ui.add_space(space::SM);
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        section_header(ui, "Voice Quality & Transcript Check (Whisper)");
                        check_voices_section(ui, capture, voices, &ctx);
                    });
            }
            2 => {
                // Page 2: Guided Voice Clone Studio overview
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(14))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        section_header(ui, "Voice Clone Studio");
                        ui.add_space(space::XS);
                        ui.label(
                            RichText::new("Create high-fidelity 24 kHz ICL voice clones in 3 guided steps:")
                                .size(size::MD)
                                .color(p.fg_primary),
                        );
                        ui.add_space(space::XS);
                        for step_line in [
                            "1. Source: Paste a YouTube/audio link, record on your mic, or import a WAV.",
                            "2. Trim & Normalize: Auto-select the cleanest 10-15s clip and boost to studio loudness.",
                            "3. Verify & Save: Transcribe/check with Whisper and audition immediately.",
                        ] {
                            ui.label(RichText::new(step_line).size(size::SM).color(p.fg_muted));
                        }
                        ui.add_space(space::SM);
                        let launch = pill_button(ui, "Launch Voice Clone Wizard", true);
                        record(&launch, Role::Button, "Launch Voice Clone Wizard", None);
                        if launch.clicked() {
                            capture.open_wizard();
                        }
                    });
            }
            3 => {
                // Page 3: Bidirectional LAN + QR Voice Sharing (Send / Receive / Connect)
                super::voice_share::show(ui, state, voices, actions);
            }
            PACKS => {
                if let Some(base) = capture.clones_dir().parent() {
                    voice_packs(ui, &model_dir, base, active.as_deref());
                } else {
                    toast(ui, "Cannot locate the voice data directory.", true);
                }
            }
            _ => {
                // Page 4: Models (Fast Q4_K_M + Studio Q8_0 + Delete) + Steam-style LAN cache + Telemetry
                let ctx = ui.ctx().clone();
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        model_rows(ui, &ctx, &model_dir, &active);
                    });
                ui.add_space(space::SM);
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(egui::CornerRadius::same(12))
                    .show(ui, |ui| {
                        telemetry_log_section(ui, telemetry);
                    });
            }
        });
}

/// Voice Lab: type text and synthesize it with the selected narrator. The draft lives in
/// egui's temp data, so it survives frames without touching app state.
fn voice_lab_section(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Voice Lab");
    ui.add_space(space::XS);

    let draft_id = ui.make_persistent_id("metanoia.voice.lab_text");
    let mut draft: String = ui.data_mut(|d| d.get_temp::<String>(draft_id).unwrap_or_default());
    ui.horizontal(|ui| {
        let edit = ui.add(
            TextEdit::singleline(&mut draft)
                .hint_text("Type text to speak")
                .desired_width(360.0),
        );
        super::set_label(&edit, Role::TextInput, "Voice Lab text");

        let busy = state.tts.status == TtsStatus::Synthesizing;
        let can_speak = !draft.trim().is_empty() && !busy;
        ui.add_enabled_ui(can_speak, |ui| {
            let btn = pill_button(ui, "Synthesize", false);
            record(&btn, Role::Button, "Synthesize", None);
            if btn.clicked() {
                actions.push(Action::TtsSpeakText {
                    text: draft.trim().to_string(),
                });
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(draft_id, draft));
}

/// Voice and system log: newest telemetry events, with show more/less and clear. Clearing
/// hides events up to now; the journal itself is untouched.
fn telemetry_log_section(ui: &mut Ui, telemetry: Option<&Telemetry>) {
    let p = current_palette(ui.ctx());
    section_header(ui, "Voice and System Log");
    ui.add_space(space::XS);

    let Some(telemetry) = telemetry else {
        ui.label(
            RichText::new("Logging is off for this session.")
                .size(size::SM)
                .color(p.fg_muted),
        );
        return;
    };

    let expanded_id = ui.make_persistent_id("metanoia.voice.log_expanded");
    let cleared_id = ui.make_persistent_id("metanoia.voice.log_cleared");
    let mut expanded = ui.data(|d| d.get_temp::<bool>(expanded_id).unwrap_or(false));
    ui.horizontal(|ui| {
        let toggle_label = if expanded { "Show less" } else { "Show more" };
        let toggle = pill_button(ui, toggle_label, false);
        record(&toggle, Role::Button, toggle_label, None);
        if toggle.clicked() {
            expanded = !expanded;
        }

        let clear = pill_button(ui, "Clear log", false);
        record(&clear, Role::Button, "Clear log", None);
        if clear.clicked() {
            ui.data_mut(|d| d.insert_temp(cleared_id, telemetry.now_ms()));
        }
    });
    ui.data_mut(|d| d.insert_temp(expanded_id, expanded));

    let cleared: Option<u64> = ui.data(|d| d.get_temp::<u64>(cleared_id));
    let limit = if expanded {
        telemetry_log::LOG_LIMIT_EXPANDED
    } else {
        telemetry_log::LOG_LIMIT
    };
    let events = telemetry_log::recent_for_panel(telemetry, cleared, limit);
    if events.is_empty() {
        ui.label(
            RichText::new("No events yet.")
                .size(size::SM)
                .color(p.fg_muted),
        );
    }
    for event in &events {
        let text = telemetry_log::line(event);
        let row = ui.label(RichText::new(&text).size(size::SM).color(p.fg_muted));
        record(&row, Role::ListItem, &text, None);
    }
}

/// "Check voices": verifies every registered clone (reference clip + stored transcript) with
/// Whisper and lists a verdict per voice. Read-only: it never touches the clones.
fn check_voices_section(
    ui: &mut Ui,
    capture: &mut VoiceCaptureState,
    voices: &VoiceCatalog,
    ctx: &egui::Context,
) {
    let p = current_palette(ui.ctx());
    let running = capture.voice_check.is_running();
    let has_clones = !voices.clones().is_empty();
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!running && has_clones, |ui| {
            let b = pill_button(ui, "Check voices", false);
            super::set_label(&b, Role::Button, "Check voices");
            if b.clicked() {
                capture.start_check_voices(voices, ctx);
            }
        });
        let hint = if !has_clones {
            "No cloned voices yet.".to_string()
        } else if let Some((done, total)) = capture.voice_check.progress {
            format!("Checking {done} of {total}...")
        } else if capture.asr.model_ready() {
            "Compare each clone's transcript with its audio.".to_string()
        } else {
            format!(
                "Compare each clone's transcript with its audio (downloads a {} MB speech model once).",
                crate::asr_verify::whisper_download_mb()
            )
        };
        ui.label(RichText::new(hint).size(size::SM).color(p.fg_muted));
    });
    if running {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    if let Some(err) = capture.voice_check.error.clone() {
        toast(ui, &err, true);
    }
    for r in &capture.voice_check.results {
        let line = r.summary();
        let color = match r.verdict() {
            Some(Verdict::Match) => p.accent_teal,
            Some(Verdict::Close) => p.gold,
            Some(Verdict::Mismatch) => p.danger,
            None => p.fg_muted,
        };
        let row = ui.label(RichText::new(&line).size(size::SM).color(color));
        super::set_label(&row, Role::ListItem, &line);
        if let crate::asr_verify::VoiceOutcome::Verified { hints, .. } = &r.outcome {
            for h in hints {
                let hl = ui.label(
                    RichText::new(format!("   {h}"))
                        .size(size::SM)
                        .color(p.fg_muted),
                );
                super::set_label(&hl, Role::ListItem, h);
            }
        }
    }
}

#[derive(Default)]
struct DesktopModelDl {
    active_name: Option<String>,
    done: u64,
    total: u64,
    error: Option<String>,
    finished_msg: Option<String>,
    newly_installed_voices: Vec<String>,
}

fn desktop_model_dl() -> &'static std::sync::Mutex<DesktopModelDl> {
    static DL: std::sync::OnceLock<std::sync::Mutex<DesktopModelDl>> = std::sync::OnceLock::new();
    DL.get_or_init(|| std::sync::Mutex::new(DesktopModelDl::default()))
}

fn resolve_qwen_model_dir(custom_dir: &str) -> std::path::PathBuf {
    let trimmed = custom_dir.trim();
    if !trimmed.is_empty() {
        return std::path::PathBuf::from(trimmed);
    }
    if let Ok(d) = std::env::var("METANOIA_MODEL_DIR") {
        if !d.trim().is_empty() {
            return std::path::PathBuf::from(d);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    #[cfg(target_os = "macos")]
    {
        std::path::PathBuf::from(home).join("Library/Application Support/Metanoia/models/qwen3")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::path::PathBuf::from(home).join(".local/share/metanoia/models/qwen3")
    }
}

fn missing_speech_models(dir: &std::path::Path) -> Vec<metanoia_media::ModelFile> {
    use metanoia_media::{
        model_is_present, QWEN3_CODEC_Q4_K_M, QWEN3_CODEC_Q8_0, QWEN3_TALKER_Q4_K_M,
        QWEN3_TALKER_Q8_0,
    };
    [
        (QWEN3_TALKER_Q4_K_M, QWEN3_TALKER_Q8_0),
        (QWEN3_CODEC_Q4_K_M, QWEN3_CODEC_Q8_0),
    ]
    .into_iter()
    .filter_map(|(fast, studio)| {
        (!model_is_present(dir, &fast) && !model_is_present(dir, &studio)).then_some(fast)
    })
    .collect()
}

fn start_desktop_model_download(
    files: Vec<metanoia_media::ModelFile>,
    dir: std::path::PathBuf,
    ctx: egui::Context,
) {
    let Some(first) = files.first() else { return };
    let Ok(mut st) = desktop_model_dl().lock() else {
        return;
    };
    if st.active_name.is_some() {
        return;
    }
    st.active_name = Some(first.name.to_owned());
    st.done = 0;
    st.total = first.size;
    st.error = None;
    st.finished_msg = None;
    drop(st);
    std::thread::spawn(move || {
        let result = (|| -> Result<(), String> {
            let http = metanoia_media::ReqwestHttpClient::new(60).map_err(|e| e.to_string())?;
            for file in &files {
                if let Ok(mut st) = desktop_model_dl().lock() {
                    st.active_name = Some(file.name.to_owned());
                    st.done = 0;
                    st.total = file.size;
                }
                metanoia_media::ensure_model_file(&http, &dir, file, &mut |done, total| {
                    if let Ok(mut st) = desktop_model_dl().lock() {
                        st.done = done;
                        st.total = total;
                    }
                    ctx.request_repaint();
                })
                .map_err(|e| format!("{}: {e}", file.name))?;
            }
            Ok(())
        })();
        if let Ok(mut st) = desktop_model_dl().lock() {
            st.active_name = None;
            match result {
                Ok(()) => st.finished_msg = Some("Model download complete".into()),
                Err(e) => st.error = Some(e),
            }
        }
        ctx.request_repaint();
    });
}

fn start_desktop_voice_pack_install(
    file: metanoia_media::ModelFile,
    dir: std::path::PathBuf,
    base_dir: std::path::PathBuf,
    ctx: egui::Context,
) {
    if let Ok(mut st) = desktop_model_dl().lock() {
        if st.active_name.is_some() {
            return;
        }
        st.active_name = Some(file.name.to_owned());
        st.done = 0;
        st.total = file.size;
        st.error = None;
        st.finished_msg = None;
    }
    std::thread::spawn(move || {
        let res: Result<Vec<String>, String> = match metanoia_media::ReqwestHttpClient::new(60) {
            Ok(http) => {
                metanoia_media::ensure_model_file(&http, &dir, &file, &mut |done, total| {
                    if let Ok(mut st) = desktop_model_dl().lock() {
                        st.done = done;
                        st.total = total;
                    }
                    ctx.request_repaint();
                })
                .map_err(|e| e.to_string())
                .and_then(|obb_path| metanoia_media::install_voice_pack_obb(&obb_path, &base_dir))
            }
            Err(e) => Err(e.to_string()),
        };
        if let Ok(mut st) = desktop_model_dl().lock() {
            st.active_name = None;
            match res {
                Ok(ids) => {
                    st.finished_msg = Some(format!(
                        "Installed {} voice(s) from {}: {}",
                        ids.len(),
                        file.name,
                        ids.join(", ")
                    ));
                    st.newly_installed_voices.extend(ids);
                }
                Err(e) => st.error = Some(format!("{}: {e}", file.name)),
            }
        }
        ctx.request_repaint();
    });
}

fn download_status(
    ui: &mut Ui,
    voices: &mut VoiceCatalog,
    audio_sink: Option<&DesktopAudioSink>,
) -> Option<String> {
    let (active_name, done, total, error, finished_msg, installed_ids) = desktop_model_dl()
        .lock()
        .map(|mut s| {
            let ids = std::mem::take(&mut s.newly_installed_voices);
            (
                s.active_name.clone(),
                s.done,
                s.total,
                s.error.clone(),
                s.finished_msg.clone(),
                ids,
            )
        })
        .unwrap_or_default();
    if !installed_ids.is_empty() {
        for id in &installed_ids {
            super::avatar::invalidate_avatar_cache(ui.ctx(), id);
        }
        // An immediate reload consumes the file change before the app's periodic check.
        if voices.reload_if_changed() {
            if let Some(sink) = audio_sink {
                sink.seed_clones(voices);
            }
        }
    }

    if let Some(name) = &active_name {
        let frac = if total > 0 {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mb_done = done as f64 / 1_000_000.0;
        let mb_total = total as f64 / 1_000_000.0;
        ui.add(egui::ProgressBar::new(frac).text(format!("{mb_done:.1} / {mb_total:.1} MB")))
            .on_hover_text(name);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
    if let Some(msg) = finished_msg {
        toast(ui, &msg, false);
    }
    if let Some(err) = error {
        toast(ui, &err, true);
    }
    active_name
}

fn model_rows(
    ui: &mut Ui,
    ctx: &egui::Context,
    dir: &std::path::Path,
    active_name: &Option<String>,
) {
    let p = current_palette(ui.ctx());
    ui.add_space(space::XS);
    section_header(ui, "Model Manager & Storage");
    ui.add_space(space::XS);

    // Storage & active Edge LLM summary bar
    let (tts_cnt, tts_bytes) =
        metanoia_media::models_installed_summary(dir, metanoia_media::QWEN3_MODELS);
    let (llm_cnt, llm_bytes) =
        metanoia_media::models_installed_summary(dir, metanoia_media::EDGE_LLM_MODELS);
    let total_gb = (tts_bytes.saturating_add(llm_bytes)) as f64 / 1_073_741_824.0;
    let active_llm = match metanoia_tutor::qwen4_adapter::detect_edge_backend(dir) {
        metanoia_tutor::qwen4_adapter::EdgeModelBackend::Qwen4Moe { .. } => {
            "Active LLM: Qwen4-35B-A3B (.mmoe streaming)"
        }
        metanoia_tutor::qwen4_adapter::EdgeModelBackend::DenseQwen3(p) => {
            if p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains("1.7B"))
            {
                "Active LLM: Qwen3-1.7B (Q4_K_M)"
            } else {
                "Active LLM: Qwen3-0.6B (Q4_K_M)"
            }
        }
        metanoia_tutor::qwen4_adapter::EdgeModelBackend::OfflineFallback => {
            "Active LLM: Built-in Offline Greek Tutor (download an Edge LLM below)"
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!(
                "Installed: {} model(s) · {total_gb:.2} GB on disk",
                tts_cnt + llm_cnt
            ))
            .size(size::SM)
            .color(p.fg_primary),
        );
        ui.label(
            RichText::new(format!("· {active_llm}"))
                .size(size::SM)
                .color(p.accent_teal),
        );
        let trim_btn = pill_button(ui, "Trim LLM Cache", false);
        super::set_label(&trim_btn, Role::Button, "Trim Qwen4 LRU Expert Cache");
        if trim_btn.clicked() {
            metanoia_tutor::qwen4_adapter::trim_qwen4_cache(
                metanoia_qwen::qwen4_moe::TrimLevel::Background,
            );
            if let Ok(mut st) = desktop_model_dl().lock() {
                st.finished_msg = Some("Trimmed Qwen4 expert LRU cache (freed RAM)".to_owned());
                st.error = None;
            }
        }
    });
    ui.label(
        RichText::new("LAN cache active (UDP :8788 / HTTP :8789) - peers on Wi-Fi pull cached models automatically.")
            .size(size::SM)
            .color(p.fg_muted),
    );
    ui.add_space(space::SM);

    let render_model_row = |ui: &mut Ui,
                            label: &str,
                            spec: metanoia_media::ModelFile,
                            active_name: &Option<String>| {
        let present = metanoia_media::model_is_present(dir, &spec);
        let part_bytes = metanoia_media::model_partial_bytes(dir, &spec);
        let is_this = active_name.as_deref() == Some(spec.name);
        ui.horizontal_wrapped(|ui| {
            let status_color = if present { p.accent_teal } else { p.fg_primary };
            let tag = if present {
                "Installed".to_owned()
            } else if part_bytes > 0 {
                format!("Partial ({:.1} MB)", part_bytes as f64 / 1_048_576.0)
            } else {
                "Not installed".to_owned()
            };
            ui.label(RichText::new(label).size(size::SM).color(status_color));
            ui.label(
                RichText::new(format!("· {tag}"))
                    .size(size::SM)
                    .color(p.fg_muted),
            );
            if present {
                ui.add_enabled_ui(active_name.is_none(), |ui| {
                    let del = pill_button(ui, "Delete", false);
                    super::set_label(&del, Role::Button, &format!("Delete {label}"));
                    if del.clicked() {
                        let main_res = std::fs::remove_file(dir.join(spec.name));
                        let _ = std::fs::remove_file(dir.join(format!("{}.part", spec.name)));
                        if let Ok(mut st) = desktop_model_dl().lock() {
                            match main_res {
                                Ok(()) => {
                                    st.finished_msg =
                                        Some(format!("Deleted {} (freed space)", spec.name));
                                    st.error = None;
                                }
                                Err(e) => {
                                    st.error = Some(format!("Could not delete {}: {e}", spec.name));
                                    st.finished_msg = None;
                                }
                            }
                        }
                    }
                });
            } else {
                ui.add_enabled_ui(active_name.is_none(), |ui| {
                    let action_text = if is_this {
                        "Downloading..."
                    } else if part_bytes > 0 {
                        "Resume"
                    } else {
                        "Download"
                    };
                    let btn = pill_button(ui, action_text, false);
                    super::set_label(&btn, Role::Button, &format!("{action_text} {label}"));
                    if btn.clicked() {
                        start_desktop_model_download(vec![spec], dir.to_owned(), ctx.clone());
                    }
                    if part_bytes > 0 && !is_this {
                        let clean = pill_button(ui, "Discard .part", false);
                        if clean.clicked() {
                            let _ = std::fs::remove_file(dir.join(format!("{}.part", spec.name)));
                        }
                    }
                });
            }
        });
    };

    section_header(ui, "Voice Engine Models (Qwen3-TTS GGUF)");
    ui.add_space(space::XS);
    let voice_items = [
        (
            "Fast Talker 0.6B (Q4_K_M · 629 MB)",
            metanoia_media::QWEN3_TALKER_Q4_K_M,
        ),
        (
            "Studio Talker 0.6B (Q8_0 · 993 MB)",
            metanoia_media::QWEN3_TALKER_Q8_0,
        ),
        (
            "Compact 12 Hz Codec (Q4_K_M · 255 MB)",
            metanoia_media::QWEN3_CODEC_Q4_K_M,
        ),
        (
            "Studio 12 Hz Codec (Q8_0 · 291 MB)",
            metanoia_media::QWEN3_CODEC_Q8_0,
        ),
    ];
    for (label, spec) in voice_items {
        render_model_row(ui, label, spec, active_name);
    }

    ui.add_space(space::SM);
    section_header(ui, "Edge LLM Models (Offline Greek Tutor & Voice Call)");
    ui.add_space(space::XS);
    let llm_items = [
        (
            "Qwen3 0.6B · Fast Voice Call (Q4_K_M · 378 MB)",
            metanoia_media::QWEN3_EDGE_LLM_0_6B_Q4_K_M,
        ),
        (
            "Qwen3 1.7B · Deep Study (Q4_K_M · 1.03 GB)",
            metanoia_media::QWEN3_EDGE_LLM_1_7B_Q4_K_M,
        ),
        (
            "Qwen4 35B-A3B MoE · Mobile Split (IQ2_S · 11.88 GB · <= 3.5 GB RSS)",
            metanoia_media::QWEN4_35B_A3B_IQ2_S,
        ),
    ];
    for (label, spec) in llm_items {
        render_model_row(ui, label, spec, active_name);
    }
}

fn voice_packs(ui: &mut Ui, dir: &std::path::Path, base: &std::path::Path, active: Option<&str>) {
    let p = current_palette(ui.ctx());
    section_header(ui, "Download voice packs");
    ui.label("Choose a pack to install from GitHub. Then select a voice in Narrators.");
    ui.add_space(space::SM);
    for (title, detail, spec) in [
        (
            "Scholars & Icons",
            "10 voices and a bonus avatar",
            metanoia_media::VOICE_PACK_1_OBB,
        ),
        (
            "Legends",
            "Morgan Freeman, Arnold Schwarzenegger, David Attenborough and Michael Jackson",
            metanoia_media::VOICE_PACK_2_LEGENDS_OBB,
        ),
        (
            "WWE",
            "The Rock, Stone Cold, Macho Man and Undertaker",
            metanoia_media::VOICE_PACK_3_WWE_OBB,
        ),
    ] {
        let cached = metanoia_media::model_is_present(dir, &spec);
        let partial = metanoia_media::model_partial_bytes(dir, &spec);
        let action = if active == Some(spec.name) {
            "Installing…"
        } else if cached {
            "Install from cache"
        } else if partial > 0 {
            "Resume"
        } else {
            "Download & install"
        };
        ui.push_id(spec.name, |ui| {
            egui::Frame::group(ui.style())
                .inner_margin(egui::Margin::same(12))
                .corner_radius(egui::CornerRadius::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(title).strong().color(p.fg_primary));
                        ui.label(
                            RichText::new(format!("{:.1} MB", spec.size as f64 / 1_000_000.0))
                                .size(size::SM)
                                .color(p.fg_muted),
                        );
                    });
                    ui.label(RichText::new(detail).color(p.fg_primary));
                    ui.add_space(space::XS);
                    ui.add_enabled_ui(active.is_none(), |ui| {
                        let btn = pill_button(ui, action, !cached);
                        super::set_label(&btn, Role::Button, &format!("Install {title}"));
                        if btn.clicked() {
                            start_desktop_voice_pack_install(
                                spec,
                                dir.to_owned(),
                                base.to_owned(),
                                ui.ctx().clone(),
                            );
                        }
                    });
                });
        });
        ui.add_space(space::SM);
    }
}

#[cfg(test)]
mod speech_setup_tests {
    use super::*;
    use metanoia_media::{QWEN3_CODEC_Q4_K_M, QWEN3_TALKER_Q4_K_M, QWEN3_TALKER_Q8_0};

    #[test]
    fn offer_only_missing_speech_components() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        assert_eq!(
            missing_speech_models(path),
            vec![QWEN3_TALKER_Q4_K_M, QWEN3_CODEC_Q4_K_M]
        );
        for file in [QWEN3_TALKER_Q8_0, QWEN3_CODEC_Q4_K_M] {
            let handle = std::fs::File::create(path.join(file.name)).unwrap();
            handle.set_len(file.size).unwrap();
            if file == QWEN3_TALKER_Q8_0 {
                assert_eq!(missing_speech_models(path), vec![QWEN3_CODEC_Q4_K_M]);
            }
        }
        assert!(missing_speech_models(path).is_empty());
    }
}
