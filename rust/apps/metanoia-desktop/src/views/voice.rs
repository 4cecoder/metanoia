//! Voice tab: desktop narration controls (Play/Pause/Stop), speech speed,
//! narrator library, and reference-clip voice clones.

use std::path::PathBuf;

use egui::{Id, RichText, Role, ScrollArea, Slider, TextEdit, Ui};
use metanoia_state::{Action, SettingsPatch, State, TtsStatus};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header, toast};

use crate::format::passage_title;
use crate::tts::{DesktopAudioSink, VoiceCatalog};
use crate::ui_registry::record;

fn clone_name_id() -> Id {
    Id::unique("metanoia.voice.clone_name")
}

fn clone_path_id() -> Id {
    Id::unique("metanoia.voice.clone_path")
}

fn clone_text_id() -> Id {
    Id::unique("metanoia.voice.clone_text")
}

fn clone_feedback_id() -> Id {
    Id::unique("metanoia.voice.clone_feedback")
}

pub fn content(
    ui: &mut Ui,
    state: &State,
    voices: &mut VoiceCatalog,
    audio_sink: Option<&DesktopAudioSink>,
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

            ui.add_space(space::LG);

            // Narrator library.
            section_header(ui, "Narrator Library");
            ui.add_space(space::SM);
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

            ui.add_space(space::LG);

            // Voice clones.
            section_header(ui, "Voice Clones");
            ui.add_space(space::SM);
            let clones = voices.clones();
            if clones.is_empty() {
                ui.label(
                    RichText::new("No cloned voices yet. Add a reference WAV clip below.")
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
            add_clone_form(ui, voices, audio_sink, actions);
        });
}

fn add_clone_form(
    ui: &mut Ui,
    voices: &mut VoiceCatalog,
    audio_sink: Option<&DesktopAudioSink>,
    actions: &mut Vec<Action>,
) {
    let p = current_palette(ui.ctx());
    let mut name: String = ui.data(|d| d.get_temp(clone_name_id())).unwrap_or_default();
    let mut path: String = ui.data(|d| d.get_temp(clone_path_id())).unwrap_or_default();
    let mut text: String = ui.data(|d| d.get_temp(clone_text_id())).unwrap_or_default();
    let mut feedback: Option<(String, bool)> = ui.data(|d| d.get_temp(clone_feedback_id()));

    ui.label(
        RichText::new("Register voice clone")
            .size(size::SM)
            .strong()
            .color(p.fg_primary),
    );
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        let name_edit = ui.add(
            TextEdit::singleline(&mut name)
                .hint_text("Voice name")
                .desired_width(140.0),
        );
        super::set_label(&name_edit, Role::TextInput, "Voice clone name");
        let path_edit = ui.add(
            TextEdit::singleline(&mut path)
                .hint_text("Path to reference .wav")
                .desired_width(240.0),
        );
        super::set_label(&path_edit, Role::TextInput, "Reference WAV path");
    });
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        let text_edit = ui.add(
            TextEdit::singleline(&mut text)
                .hint_text("Optional reference transcript")
                .desired_width(300.0),
        );
        super::set_label(&text_edit, Role::TextInput, "Reference transcript");
        let add = pill_button(ui, "Add clone", false);
        record(&add, Role::Button, "Add clone", None);
        if add.clicked() {
            let audio_path = PathBuf::from(path.trim());
            let ref_text = (!text.trim().is_empty()).then(|| text.trim().to_string());
            match voices.register_clone(&name, audio_path.clone(), ref_text.clone()) {
                Ok(entry) => {
                    if let Some(sink) = audio_sink {
                        if let Err(err) =
                            sink.register_voice(&entry.id, &audio_path, ref_text.as_deref())
                        {
                            feedback = Some((format!("Saved locally; worker: {err}"), true));
                        } else {
                            feedback = Some((format!("Added clone '{}'.", entry.label), false));
                        }
                    } else {
                        feedback = Some((format!("Added clone '{}'.", entry.label), false));
                    }
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            selected_voice: Some(entry.id),
                            ..SettingsPatch::default()
                        },
                    });
                    name.clear();
                    path.clear();
                    text.clear();
                }
                Err(err) => {
                    feedback = Some((err, true));
                }
            }
        }
    });

    if let Some((msg, is_err)) = &feedback {
        ui.add_space(space::XS);
        toast(ui, msg, *is_err);
    }

    ui.data_mut(|d| {
        d.insert_temp(clone_name_id(), name);
        d.insert_temp(clone_path_id(), path);
        d.insert_temp(clone_text_id(), text);
        if let Some(fb) = feedback {
            d.insert_temp(clone_feedback_id(), fb);
        }
    });
}
