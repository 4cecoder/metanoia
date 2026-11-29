//! Voice tab: desktop narration controls (Play/Pause/Stop), speech speed,
//! narrator library, voice capture (URL grab, file import, mic recorder),
//! waveform clip editor with `suggest_clip`, and consent-gated voice clones.

use std::time::Duration;

use egui::{
    pos2, vec2, Color32, CornerRadius, Rect, RichText, Role, ScrollArea, Sense, Slider, Stroke,
    TextEdit, Ui,
};
use metanoia_state::{Action, SettingsPatch, State, TtsStatus};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header, toast};

use metanoia_telemetry::Telemetry;

use crate::format::passage_title;
use crate::telemetry_log;
use crate::tts::{DesktopAudioSink, VoiceCatalog};
use crate::ui_registry::record;
use crate::voice_capture::{LoadedClip, VoiceCaptureState};

pub fn content(
    ui: &mut Ui,
    state: &State,
    voices: &mut VoiceCatalog,
    capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
    telemetry: Option<&Telemetry>,
    actions: &mut Vec<Action>,
) {
    let p = current_palette(ui.ctx());
    ScrollArea::vertical()
        .id_salt("metanoia.voice.scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            section_header(ui, "Voice Narration");
            ui.add_space(space::SM);

            // Playback status summary.
            let status_text = match (state.tts.status, state.tts.current_verse) {
                (TtsStatus::Idle, _) => "Ready".to_string(),
                (TtsStatus::Synthesizing, Some(v)) => format!("Synthesizing verse {v}..."),
                (TtsStatus::Synthesizing, None) => "Synthesizing...".to_string(),
                (TtsStatus::Playing, Some(v)) => format!("Playing verse {v}"),
                (TtsStatus::Playing, None) => "Playing".to_string(),
                (TtsStatus::Paused, Some(v)) => format!("Paused at verse {v}"),
                (TtsStatus::Paused, None) => "Paused".to_string(),
            };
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
                        .color(if state.tts.status == TtsStatus::Playing {
                            p.accent
                        } else {
                            p.fg_muted
                        }),
                );
            });
            ui.label(
                RichText::new(format!(
                    "Active voice: {}",
                    voices.label_for(&state.settings.selected_voice)
                ))
                .size(size::SM)
                .color(p.fg_muted),
            );
            ui.add_space(space::MD);

            // Transport controls: Play / Pause / Stop.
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

            ui.add_space(space::MD);

            // Speech speed.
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

            // Speech pitch (applied by the audio sink; varispeed, so duration changes too).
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

            ui.add_space(space::MD);

            // Narrator library.
            section_header(ui, "Narrator Library");
            ui.add_space(space::XS);
            let active_id = state.settings.selected_voice.to_ascii_lowercase();
            ui.horizontal_wrapped(|ui| {
                for entry in voices.narrators() {
                    let selected = active_id == entry.id;
                    let btn = pill_button(ui, &entry.label, selected);
                    record(&btn, Role::Button, &entry.label, None);
                    if btn.clicked() {
                        actions.push(Action::UpdateSettings {
                            patch: SettingsPatch {
                                selected_voice: Some(entry.id.clone()),
                                ..SettingsPatch::default()
                            },
                        });
                    }
                }
            });

            ui.add_space(space::MD);

            // Voice clones.
            section_header(ui, "Voice Clones");
            ui.add_space(space::XS);
            let clones = voices.clones();
            if clones.is_empty() {
                ui.label(
                    RichText::new(
                        "No cloned voices yet. Capture, grab, or import a reference clip below.",
                    )
                    .size(size::SM)
                    .color(p.fg_muted),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    for entry in clones {
                        let selected = active_id == entry.id;
                        let btn = pill_button(ui, &entry.label, selected);
                        record(&btn, Role::Button, &entry.label, None);
                        if btn.clicked() {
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

            ui.add_space(space::MD);
            voice_lab_section(ui, state, actions);

            ui.add_space(space::MD);
            voice_capture_section(ui, voices, capture, audio_sink, actions);

            ui.add_space(space::MD);
            telemetry_log_section(ui, telemetry);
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

fn voice_capture_section(
    ui: &mut Ui,
    voices: &mut VoiceCatalog,
    capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
    actions: &mut Vec<Action>,
) {
    let p = current_palette(ui.ctx());
    let ctx = ui.ctx().clone();
    let busy = capture.is_busy();

    section_header(ui, "Capture & Clone Voice");
    ui.add_space(space::SM);

    // 1. Grab from URL.
    ui.horizontal(|ui| {
        let url_edit = ui.add(
            TextEdit::singleline(&mut capture.url_input)
                .hint_text("YouTube or direct audio URL")
                .desired_width(300.0),
        );
        super::set_label(&url_edit, Role::TextInput, "Media or YouTube URL");
        let grab_enabled = !busy && !capture.url_input.trim().is_empty();
        ui.add_enabled_ui(grab_enabled, |ui| {
            let grab = pill_button(ui, "Grab", false);
            record(&grab, Role::Button, "Grab", None);
            if grab.clicked() {
                capture.start_url_grab(&ctx);
            }
        });
    });

    ui.add_space(space::XS);

    // 2. Import local audio file.
    ui.horizontal(|ui| {
        let path_edit = ui.add(
            TextEdit::singleline(&mut capture.file_path_input)
                .hint_text("Path to audio file (.wav, .mp3, .ogg)")
                .desired_width(300.0),
        );
        super::set_label(&path_edit, Role::TextInput, "Audio file path");
        let import_enabled = !busy && !capture.file_path_input.trim().is_empty();
        ui.add_enabled_ui(import_enabled, |ui| {
            let import_btn = pill_button(ui, "Import", false);
            record(&import_btn, Role::Button, "Import", None);
            if import_btn.clicked() {
                capture.start_file_import(&ctx);
            }
        });
    });

    ui.add_space(space::XS);

    // 3. Microphone recorder with elapsed time and live level meter.
    ui.horizontal(|ui| {
        let recording = capture.is_recording();
        let mic_label = if recording {
            "Stop recording"
        } else {
            "Record mic"
        };
        let mic_btn = pill_button(ui, mic_label, recording);
        record(&mic_btn, Role::Button, mic_label, None);
        if mic_btn.clicked() {
            if recording {
                capture.stop_mic();
            } else {
                capture.start_mic(&ctx);
            }
        }

        if recording {
            let elapsed = capture.mic_elapsed_secs();
            let mins = (elapsed as u32) / 60;
            let secs = elapsed % 60.0;
            ui.label(
                RichText::new(format!("{mins:02}:{secs:04.1}"))
                    .size(size::SM)
                    .color(p.accent),
            );
            paint_level_meter(ui, capture.mic_level(), p.accent, p.glass_edge);
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ui.label(
                RichText::new("Record 10-20s of clear speech")
                    .size(size::SM)
                    .color(p.fg_muted),
            );
        }
    });

    if let Some(busy_msg) = capture.busy_label() {
        ui.add_space(space::XS);
        ui.label(RichText::new(busy_msg).size(size::SM).color(p.accent));
    }

    // 4. Waveform clip editor (visible once a clip is loaded).
    if let Some(clip) = capture.loaded_clip.as_mut() {
        ui.add_space(space::MD);
        waveform_clip_editor(ui, clip);
    }

    // 5. Clone registration with required consent checkbox.
    ui.add_space(space::MD);
    ui.label(
        RichText::new("Register voice clone")
            .size(size::SM)
            .strong()
            .color(p.fg_primary),
    );
    ui.add_space(space::XS);

    ui.horizontal(|ui| {
        let name_edit = ui.add(
            TextEdit::singleline(&mut capture.voice_name)
                .hint_text("Voice name")
                .desired_width(160.0),
        );
        super::set_label(&name_edit, Role::TextInput, "Voice clone name");

        let text_edit = ui.add(
            TextEdit::singleline(&mut capture.transcript)
                .hint_text("Optional reference transcript")
                .desired_width(260.0),
        );
        super::set_label(&text_edit, Role::TextInput, "Reference transcript");
    });

    ui.add_space(space::XS);

    let consent_label = "I have permission to clone this voice";
    let consent = ui.checkbox(&mut capture.consent_checked, consent_label);
    super::set_label(&consent, Role::CheckBox, consent_label);

    ui.add_space(space::XS);

    let can_save = capture.can_save();
    let save_resp = ui
        .add_enabled_ui(can_save, |ui| {
            let btn = pill_button(ui, "Save clone", false);
            record(&btn, Role::Button, "Save clone", None);
            btn
        })
        .inner;

    if save_resp.clicked() && can_save {
        if let Ok(entry) = capture.save_clone(voices, audio_sink) {
            actions.push(Action::UpdateSettings {
                patch: SettingsPatch {
                    selected_voice: Some(entry.id),
                    ..SettingsPatch::default()
                },
            });
        }
    }

    if let Some((msg, is_err)) = &capture.feedback {
        ui.add_space(space::XS);
        toast(ui, msg, *is_err);
    }
}

fn waveform_clip_editor(ui: &mut Ui, clip: &mut LoadedClip) {
    let p = current_palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("Clip: {}", clip.source_label))
                .size(size::SM)
                .strong()
                .color(p.fg_primary),
        );
        ui.label(
            RichText::new(format!(
                "Selected {:.1}s / {:.1}s ({:.1}s - {:.1}s)",
                clip.trimmed_duration(),
                clip.duration_secs,
                clip.trim_start,
                clip.trim_end,
            ))
            .size(size::SM)
            .color(p.fg_muted),
        );
    });

    ui.add_space(space::XS);
    paint_waveform(ui, clip);
    ui.add_space(space::XS);

    let total = clip.duration_secs.max(0.25);
    ui.horizontal(|ui| {
        let start_lbl = ui.label(RichText::new("Start").size(size::SM).color(p.fg_muted));
        let start_slider = ui
            .add(
                Slider::new(&mut clip.trim_start, 0.0..=total)
                    .step_by(0.1)
                    .suffix("s"),
            )
            .labelled_by(start_lbl.id);
        super::set_label(&start_slider, Role::Slider, "Clip start");

        let end_lbl = ui.label(RichText::new("End").size(size::SM).color(p.fg_muted));
        let end_slider = ui
            .add(
                Slider::new(&mut clip.trim_end, 0.0..=total)
                    .step_by(0.1)
                    .suffix("s"),
            )
            .labelled_by(end_lbl.id);
        super::set_label(&end_slider, Role::Slider, "Clip end");

        if start_slider.changed() || end_slider.changed() {
            clip.clamp_trim();
        }

        let suggest_btn = pill_button(ui, "Suggest clip", false);
        record(&suggest_btn, Role::Button, "Suggest clip", None);
        if suggest_btn.clicked() {
            clip.apply_suggest_clip();
        }
    });
}

fn paint_waveform(ui: &mut Ui, clip: &LoadedClip) {
    let p = current_palette(ui.ctx());
    let width = ui.available_width().clamp(240.0, 560.0);
    let height = 64.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    super::set_label(&response, Role::Group, "Waveform preview");

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(6), p.bg_deep);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, p.glass_edge),
        egui::StrokeKind::Inside,
    );

    let total = clip.duration_secs.max(1e-4);
    let start_frac = (clip.trim_start / total).clamp(0.0, 1.0);
    let end_frac = (clip.trim_end / total).clamp(start_frac, 1.0);

    let sel_x0 = rect.left() + rect.width() * start_frac;
    let sel_x1 = rect.left() + rect.width() * end_frac;
    let sel_rect = Rect::from_min_max(pos2(sel_x0, rect.top()), pos2(sel_x1, rect.bottom()));
    let tint = Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 28);
    painter.rect_filled(sel_rect, CornerRadius::ZERO, tint);

    let count = clip.peaks.len();
    if count > 0 {
        let bar_slot = rect.width() / count as f32;
        let bar_w = (bar_slot * 0.65).max(1.5);
        let mid_y = rect.center().y;
        let half_h = (rect.height() * 0.44).max(2.0);
        for (i, &peak) in clip.peaks.iter().enumerate() {
            let x = rect.left() + (i as f32 + 0.5) * bar_slot;
            let frac = (i as f32 + 0.5) / count as f32;
            let in_range = frac >= start_frac && frac <= end_frac;
            let bar_h = (peak.clamp(0.0, 1.0) * half_h).max(2.0);
            let color = if in_range { p.accent } else { p.fg_muted };
            let bar_rect = Rect::from_center_size(pos2(x, mid_y), vec2(bar_w, bar_h * 2.0));
            painter.rect_filled(bar_rect, CornerRadius::same(1), color);
        }
    }

    // Trim handle vertical lines.
    let handle_stroke = Stroke::new(2.0, p.accent);
    painter.line_segment(
        [pos2(sel_x0, rect.top()), pos2(sel_x0, rect.bottom())],
        handle_stroke,
    );
    painter.line_segment(
        [pos2(sel_x1, rect.top()), pos2(sel_x1, rect.bottom())],
        handle_stroke,
    );
}

fn paint_level_meter(ui: &mut Ui, level: f32, fill: Color32, border: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(110.0, 12.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let clamped = (level * 3.0).clamp(0.0, 1.0);
    if clamped > 0.0 {
        let fill_rect = Rect::from_min_max(
            rect.min,
            pos2(rect.left() + rect.width() * clamped, rect.bottom()),
        );
        painter.rect_filled(fill_rect, CornerRadius::same(4), fill);
    }
}
