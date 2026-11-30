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
    ScrollArea::vertical()
        .id_salt("metanoia.voice.scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            section_header(ui, "Voice Narration");
            ui.add_space(space::SM);
            clone_voice_button(ui, capture, voices);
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
                    RichText::new("No cloned voices yet.")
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

/// Entry point to the "Clone a voice" wizard (the wizard itself takes over the tab).
fn clone_voice_button(ui: &mut Ui, capture: &mut VoiceCaptureState, voices: &VoiceCatalog) {
    let p = current_palette(ui.ctx());
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        let open = pill_button(ui, "Clone a voice", true);
        record(&open, Role::Button, "Clone a voice", None);
        if open.clicked() {
            capture.open_wizard();
        }
        ui.label(
            RichText::new("Link, file, or mic. Trim. Save.")
                .size(size::SM)
                .color(p.fg_muted),
        );
    });
    check_voices_section(ui, capture, voices, &ctx);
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
