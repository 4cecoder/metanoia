//! The "Clone a voice" wizard: four one-screen steps (Source, Trim, Transcript, Save) and a
//! success screen. Thin: all rules live in `crate::voice_wizard` and `crate::voice_capture`.

use std::time::Duration;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
};
use metanoia_asr::verify::{DiffKind, Verdict};
use metanoia_state::{Action, SettingsPatch};
use metanoia_ui::tokens::{size, space, Palette};
use metanoia_ui::{current_palette, pill_button, section_header, toast};

use crate::tts::{DesktopAudioSink, VoiceCatalog};
use crate::voice_capture::{downloads_dir, LoadedClip, VoiceCaptureState};
use crate::voice_wizard::{
    duration_guidance, effective_start, format_time, guidance_text, parse_time, Guidance,
    SourceKind, Step, NUDGE_SECS,
};

const FOOTER_H: f32 = 44.0;

pub fn show(
    ui: &mut Ui,
    voices: &mut VoiceCatalog,
    capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
    actions: &mut Vec<Action>,
) {
    let full = ui.available_rect_before_wrap();
    let body = Rect::from_min_max(full.min, pos2(full.max.x, full.max.y - FOOTER_H));
    let footer = Rect::from_min_max(pos2(full.min.x, full.max.y - FOOTER_H), full.max);

    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        header(ui, capture);
        ui.add_space(space::SM);
        ScrollArea::vertical()
            .id_salt("metanoia.voice.wizard.scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if capture.wizard.saved.is_some() {
                    success_step(ui, capture, actions);
                    return;
                }
                match capture.wizard.step {
                    Step::Source => source_step(ui, capture),
                    Step::Trim => trim_step(ui, capture),
                    Step::Transcript => transcript_step(ui, capture),
                    Step::Save => save_step(ui, capture),
                }
            });
    });
    ui.scope_builder(UiBuilder::new().max_rect(footer), |ui| {
        footer_bar(ui, voices, capture, audio_sink);
    });
}

// ---------------------------------------------------------------- header

fn header(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Clone a voice")
                .size(size::LG)
                .strong()
                .color(p.fg_primary),
        );
        ui.add_space(space::MD);
        step_indicator(ui, capture, &p);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = pill_button(ui, "Close", false);
            super::set_label(&close, Role::Button, "Close wizard");
            if close.clicked() {
                capture.close_wizard();
            }
        });
    });
}

fn step_indicator(ui: &mut Ui, capture: &VoiceCaptureState, p: &Palette) {
    let current = if capture.wizard.saved.is_some() {
        5
    } else {
        capture.wizard.step.number()
    };
    for step in Step::ALL {
        let n = step.number();
        let (rect, resp) = ui.allocate_exact_size(vec2(96.0, 24.0), Sense::hover());
        let painter = ui.painter_at(rect);
        let active = n == current;
        let done = n < current;
        let dot =
            Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(20.0, 20.0));
        let fill = if active {
            p.accent
        } else if done {
            p.accent_teal
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(dot, CornerRadius::same(10), fill);
        painter.rect_stroke(
            dot,
            CornerRadius::same(10),
            Stroke::new(1.0, if active || done { fill } else { p.glass_edge }),
            StrokeKind::Inside,
        );
        painter.text(
            dot.center(),
            Align2::CENTER_CENTER,
            n.to_string(),
            FontId::proportional(size::XS),
            if active || done {
                p.bg_deep
            } else {
                p.fg_muted
            },
        );
        painter.text(
            pos2(dot.right() + 6.0, rect.center().y),
            Align2::LEFT_CENTER,
            step.title(),
            FontId::proportional(size::SM),
            if active { p.fg_primary } else { p.fg_muted },
        );
        super::set_label(
            &resp,
            Role::Label,
            &format!("Step {n} of 4: {}", step.title()),
        );
    }
}

// ---------------------------------------------------------------- footer

fn footer_bar(
    ui: &mut Ui,
    voices: &mut VoiceCatalog,
    capture: &mut VoiceCaptureState,
    audio_sink: Option<&DesktopAudioSink>,
) {
    let p = current_palette(ui.ctx());
    ui.horizontal_centered(|ui| {
        if capture.wizard.saved.is_some() {
            let done = pill_button(ui, "Done", true);
            super::set_label(&done, Role::Button, "Done");
            if done.clicked() {
                capture.close_wizard();
            }
            return;
        }
        let step = capture.wizard.step;
        let gate = capture.gate();

        ui.add_enabled_ui(step.prev().is_some(), |ui| {
            let back = pill_button(ui, "Back", false);
            super::set_label(&back, Role::Button, "Back");
            if back.clicked() {
                capture.stop_playback();
                capture.wizard.back();
            }
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let allowed = crate::voice_wizard::can_leave(step, &gate);
            let mismatch = capture
                .verification()
                .is_some_and(|v| v.verdict == Verdict::Mismatch);
            let (label, accessible) = if step == Step::Save && mismatch {
                ("Save anyway", "Save anyway")
            } else if step == Step::Save {
                ("Save voice", "Save voice")
            } else {
                ("Next", "Next")
            };
            ui.add_enabled_ui(allowed.is_ok() && !gate.busy, |ui| {
                let next = pill_button(ui, label, true);
                super::set_label(&next, Role::Button, accessible);
                if next.clicked() {
                    capture.stop_playback();
                    if step == Step::Save {
                        if let Err(err) = capture.save_clone(voices, audio_sink) {
                            capture.feedback = Some((err, true));
                        }
                    } else {
                        let _ = capture.wizard.advance(&gate);
                    }
                }
            });
            if let Err(why) = allowed {
                // On Source the cards already say what to do; only nag on later steps.
                if step != Step::Source || gate.busy {
                    ui.label(RichText::new(why).size(size::SM).color(p.fg_muted));
                }
            }
        });
    });
}

// ---------------------------------------------------------------- step 1

fn source_step(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    let ctx = ui.ctx().clone();
    ui.label(
        RichText::new("Where is the voice?")
            .size(size::MD)
            .color(p.fg_muted),
    );
    ui.add_space(space::SM);

    // Three big choices.
    let gap = space::SM;
    let card_w = ((ui.available_width() - 2.0 * gap) / 3.0).max(120.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (kind, title, sub) in [
            (SourceKind::Link, "Paste a link", "YouTube or audio URL"),
            (
                SourceKind::File,
                "Choose an audio file",
                "wav, mp3, ogg, m4a",
            ),
            (SourceKind::Mic, "Record from mic", "Read 10-20 seconds"),
        ] {
            if source_card(ui, &p, card_w, title, sub, capture.wizard.source == kind).clicked() {
                capture.wizard.source = kind;
            }
        }
    });
    ui.add_space(space::MD);

    match capture.wizard.source {
        SourceKind::Link => link_inputs(ui, capture, &p),
        SourceKind::File => file_inputs(ui, capture),
        SourceKind::Mic => mic_inputs(ui, capture, &p),
    }

    if let Some(msg) = capture.busy_label() {
        ui.add_space(space::MD);
        let secs = capture.busy_secs();
        let msg = msg.to_string();
        ui.horizontal(|ui| {
            ui.spinner();
            let l = ui.label(
                RichText::new(format!("{msg} {secs:.0} s"))
                    .size(size::MD)
                    .color(p.accent),
            );
            super::set_label(&l, Role::Label, "Fetch progress");
        });
        ctx.request_repaint_after(Duration::from_millis(250));
    } else if let Some(clip) = &capture.loaded_clip {
        ui.add_space(space::MD);
        ui.label(
            RichText::new(format!(
                "Audio ready: {} ({:.0} s). Press Next to trim.",
                clip.source_label, clip.duration_secs
            ))
            .size(size::SM)
            .color(p.accent_teal),
        );
    }
    if let Some((msg, is_err)) = &capture.feedback {
        ui.add_space(space::SM);
        toast(ui, msg, *is_err);
    }
}

fn source_card(
    ui: &mut Ui,
    p: &Palette,
    width: f32,
    title: &str,
    sub: &str,
    selected: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 84.0), Sense::click());
    let painter = ui.painter_at(rect);
    let hovered = resp.hovered();
    let fill = if selected {
        Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 30)
    } else if hovered {
        p.glass_fill
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, CornerRadius::same(12), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(
            if selected { 2.0 } else { 1.0 },
            if selected { p.accent } else { p.glass_edge },
        ),
        StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.center().x, rect.center().y - 10.0),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(size::MD),
        if selected { p.accent } else { p.fg_primary },
    );
    painter.text(
        pos2(rect.center().x, rect.center().y + 14.0),
        Align2::CENTER_CENTER,
        sub,
        FontId::proportional(size::SM),
        p.fg_muted,
    );
    super::set_label(&resp, Role::Button, title);
    resp
}

fn link_inputs(ui: &mut Ui, capture: &mut VoiceCaptureState, p: &Palette) {
    let ctx = ui.ctx().clone();
    let busy = capture.is_busy();

    // A Paste click asked the OS for the clipboard; the text arrives as an event.
    if capture.wizard.awaiting_paste {
        let pasted = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(t) => Some(t.clone()),
                _ => None,
            })
        });
        if let Some(text) = pasted {
            if let Some(url) = capture.wizard.take_paste(&text) {
                capture.url_input = url;
            }
        }
    }

    let mut fetch = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 80.0).max(160.0);
        let edit = ui.add(
            TextEdit::singleline(&mut capture.url_input)
                .hint_text("https://youtu.be/...")
                .desired_width(w),
        );
        super::set_label(&edit, Role::TextInput, "Link");
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            fetch = true;
        }
        let paste = pill_button(ui, "Paste", false);
        super::set_label(&paste, Role::Button, "Paste");
        if paste.clicked() {
            capture.wizard.awaiting_paste = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
    });
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Start near").size(size::SM).color(p.fg_muted));
        let near = ui.add(
            TextEdit::singleline(&mut capture.wizard.start_near)
                .hint_text("1:44")
                .desired_width(80.0),
        );
        super::set_label(&near, Role::TextInput, "Start near");
        let typed = effective_start(&capture.url_input, &capture.wizard.start_near);
        let hint = match typed {
            Some(t) => format!("Fetching about a minute around {}.", format_time(t)),
            None => "Optional. We fetch about a minute around it.".to_string(),
        };
        ui.label(RichText::new(hint).size(size::SM).color(p.fg_muted));
    });
    ui.add_space(space::SM);
    let can = !busy && !capture.url_input.trim().is_empty();
    ui.add_enabled_ui(can, |ui| {
        let btn = pill_button(ui, "Fetch audio", true);
        super::set_label(&btn, Role::Button, "Fetch audio");
        if btn.clicked() {
            fetch = true;
        }
    });
    if fetch && can {
        capture.start_url_grab(&ctx);
    }
}

fn file_inputs(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let ctx = ui.ctx().clone();
    let busy = capture.is_busy();
    // Drag and drop a file anywhere on the window.
    let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
    if let Some(path) = dropped {
        capture.file_path_input = path.display().to_string();
        capture.start_file_import(&ctx);
    }
    let mut load = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 100.0).max(160.0);
        let edit = ui.add(
            TextEdit::singleline(&mut capture.file_path_input)
                .hint_text("/path/to/audio.wav (or drop a file here)")
                .desired_width(w),
        );
        super::set_label(&edit, Role::TextInput, "Audio file path");
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            load = true;
        }
        let can = !busy && !capture.file_path_input.trim().is_empty();
        ui.add_enabled_ui(can, |ui| {
            let btn = pill_button(ui, "Load file", true);
            super::set_label(&btn, Role::Button, "Load file");
            if btn.clicked() {
                load = true;
            }
        });
        if load && can {
            capture.start_file_import(&ctx);
        }
    });
}

fn mic_inputs(ui: &mut Ui, capture: &mut VoiceCaptureState, p: &Palette) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        let recording = capture.is_recording();
        let label = if recording {
            "Stop recording"
        } else {
            "Record"
        };
        let btn = pill_button(ui, label, recording);
        super::set_label(&btn, Role::Button, label);
        if btn.clicked() {
            if recording {
                capture.stop_mic();
            } else {
                capture.start_mic(&ctx);
            }
        }
        if capture.is_recording() {
            let e = capture.mic_elapsed_secs();
            ui.label(
                RichText::new(format!("{:02}:{:04.1}", (e as u32) / 60, e % 60.0))
                    .size(size::SM)
                    .color(p.accent),
            );
            level_meter(ui, capture.mic_level(), p.accent, p.glass_edge);
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ui.label(
                RichText::new("Speak naturally in a quiet room.")
                    .size(size::SM)
                    .color(p.fg_muted),
            );
        }
    });
}

fn level_meter(ui: &mut Ui, level: f32, fill: Color32, border: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(110.0, 12.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let f = (level * 3.0).clamp(0.0, 1.0);
    if f > 0.0 {
        let r = Rect::from_min_max(
            rect.min,
            pos2(rect.left() + rect.width() * f, rect.bottom()),
        );
        painter.rect_filled(r, CornerRadius::same(4), fill);
    }
}

// ---------------------------------------------------------------- step 2

fn trim_step(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    let ctx = ui.ctx().clone();
    let playhead = capture.playhead_local();
    let Some(clip) = capture.loaded_clip.as_mut() else {
        ui.label(RichText::new("No audio yet. Go back.").color(p.fg_muted));
        return;
    };

    ui.label(
        RichText::new(format!(
            "Drag the handles to the exact words. Showing {} to {}.",
            format_time(clip.source_offset),
            format_time(clip.source_offset + clip.duration_secs)
        ))
        .size(size::SM)
        .color(p.fg_muted),
    );
    ui.add_space(space::XS);

    let wave_h = (ui.available_height() - 150.0).clamp(110.0, 230.0);
    trim_waveform(ui, clip, playhead, wave_h, &p);
    ui.add_space(space::SM);

    // Start and end: nudge, editable field, nudge.
    ui.horizontal(|ui| {
        handle_controls(ui, clip, true, &p);
        ui.add_space(space::LG);
        handle_controls(ui, clip, false, &p);
    });
    ui.add_space(space::SM);

    // Duration readout with guidance colour.
    let dur = clip.trimmed_duration();
    let color = match duration_guidance(dur) {
        Guidance::Ideal => p.accent_teal,
        Guidance::Fine => p.fg_primary,
        Guidance::Warn => p.gold,
    };
    ui.horizontal(|ui| {
        let readout = ui.label(
            RichText::new(format!("{dur:.1} s"))
                .size(size::XL)
                .strong()
                .color(color),
        );
        super::set_label(&readout, Role::Label, "Selection length");
        ui.label(
            RichText::new(guidance_text(dur))
                .size(size::MD)
                .color(color),
        );
    });
    ui.label(
        RichText::new("Start and end on full sentences.")
            .size(size::SM)
            .color(p.fg_muted),
    );
    ui.add_space(space::SM);

    let mut play = false;
    let mut stop = false;
    let playing = playhead.is_some();
    ui.horizontal(|ui| {
        if playing {
            let b = pill_button(ui, "Stop", true);
            super::set_label(&b, Role::Button, "Stop playback");
            stop = b.clicked();
        } else {
            let b = pill_button(ui, "Play selection", false);
            super::set_label(&b, Role::Button, "Play selection");
            play = b.clicked();
        }
        let sug = pill_button(ui, "Suggest", false);
        super::set_label(&sug, Role::Button, "Suggest");
        if sug.clicked() {
            clip.apply_suggest_clip();
        }
    });
    if playing {
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    if play {
        capture.play_selection();
    }
    if stop {
        capture.stop_playback();
    }
    if let Some((msg, true)) = &capture.feedback {
        ui.add_space(space::XS);
        toast(ui, msg, true);
    }
}

/// `[-0.1] [m:ss.s] [+0.1]` for one handle, with a label.
fn handle_controls(ui: &mut Ui, clip: &mut LoadedClip, is_start: bool, p: &Palette) {
    let name = if is_start { "Start" } else { "End" };
    ui.label(RichText::new(name).size(size::MD).color(p.fg_muted));
    let minus = pill_button(ui, "-0.1", false);
    super::set_label(&minus, Role::Button, &format!("{name} -0.1 s"));
    let current = if is_start {
        clip.source_start()
    } else {
        clip.source_end()
    };
    let id = ui.make_persistent_id(("metanoia.wizard.time", name));
    let focused = ui.memory(|m| m.has_focus(id));
    let mut buf: String = if focused {
        ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default()
    } else {
        format_time(current)
    };
    let edit = ui.add(
        TextEdit::singleline(&mut buf)
            .id(id)
            .desired_width(78.0)
            .font(FontId::monospace(size::MD)),
    );
    super::set_label(&edit, Role::TextInput, &format!("{name} time"));
    let plus = pill_button(ui, "+0.1", false);
    super::set_label(&plus, Role::Button, &format!("{name} +0.1 s"));

    if edit.changed() || edit.lost_focus() {
        if let Some(t) = parse_time(&buf) {
            if is_start {
                clip.type_source_start(t);
            } else {
                clip.type_source_end(t);
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(id, buf));
    if minus.clicked() || plus.clicked() {
        let d = if plus.clicked() {
            NUDGE_SECS
        } else {
            -NUDGE_SECS
        };
        if is_start {
            clip.nudge_start(d);
        } else {
            clip.nudge_end(d);
        }
        ui.memory_mut(|m| m.surrender_focus(id));
    }
}

/// The big waveform with two draggable handles and a shaded selection.
fn trim_waveform(
    ui: &mut Ui,
    clip: &mut LoadedClip,
    playhead: Option<f32>,
    height: f32,
    p: &Palette,
) {
    let width = ui.available_width();
    let (rect, base) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    super::set_label(&base, Role::Group, "Waveform");
    let total = clip.duration_secs.max(1e-3);
    let x_of = |t: f32| rect.left() + rect.width() * (t / total).clamp(0.0, 1.0);
    let t_of = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * total;

    // Handles: wide grab zones centred on each line.
    let zone =
        |t: f32| Rect::from_center_size(pos2(x_of(t), rect.center().y), vec2(20.0, rect.height()));
    let start_resp = ui.interact(zone(clip.trim_start), base.id.with("start"), Sense::drag());
    let end_resp = ui.interact(zone(clip.trim_end), base.id.with("end"), Sense::drag());
    super::set_label(&start_resp, Role::Slider, "Start handle");
    super::set_label(&end_resp, Role::Slider, "End handle");
    if start_resp.dragged() {
        if let Some(pos) = start_resp.interact_pointer_pos() {
            clip.set_source_start(clip.source_offset + t_of(pos.x));
        }
    } else if end_resp.dragged() {
        if let Some(pos) = end_resp.interact_pointer_pos() {
            clip.set_source_end(clip.source_offset + t_of(pos.x));
        }
    } else if base.clicked() {
        // Click elsewhere: move the nearest handle there.
        if let Some(pos) = base.interact_pointer_pos() {
            let t = t_of(pos.x);
            if (t - clip.trim_start).abs() <= (t - clip.trim_end).abs() {
                clip.set_source_start(clip.source_offset + t);
            } else {
                clip.set_source_end(clip.source_offset + t);
            }
        }
    }
    if start_resp.hovered() || end_resp.hovered() || start_resp.dragged() || end_resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), p.bg_deep);
    let x0 = x_of(clip.trim_start);
    let x1 = x_of(clip.trim_end);
    let sel = Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom()));
    painter.rect_filled(
        sel,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 40),
    );

    let n = clip.peaks.len();
    if n > 0 {
        let slot = rect.width() / n as f32;
        let bar_w = (slot * 0.7).max(1.0);
        let half = rect.height() * 0.40;
        for (i, &peak) in clip.peaks.iter().enumerate() {
            let x = rect.left() + (i as f32 + 0.5) * slot;
            let inside = x >= x0 && x <= x1;
            let h = (peak.clamp(0.0, 1.0) * half).max(1.5);
            let c = if inside {
                p.accent
            } else {
                p.fg_muted.gamma_multiply(0.45)
            };
            painter.rect_filled(
                Rect::from_center_size(pos2(x, rect.center().y), vec2(bar_w, h * 2.0)),
                CornerRadius::same(1),
                c,
            );
        }
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, p.glass_edge),
        StrokeKind::Inside,
    );

    // Edge time labels (source times).
    let small = FontId::proportional(size::XS);
    painter.text(
        pos2(rect.left() + 6.0, rect.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        format_time(clip.source_offset),
        small.clone(),
        p.fg_muted,
    );
    painter.text(
        pos2(rect.right() - 6.0, rect.bottom() - 4.0),
        Align2::RIGHT_BOTTOM,
        format_time(clip.source_offset + clip.duration_secs),
        small,
        p.fg_muted,
    );

    // Handles: line, grip, and a time tag above the grip.
    for (x, t, left_side, active) in [
        (
            x0,
            clip.source_start(),
            true,
            start_resp.dragged() || start_resp.hovered(),
        ),
        (
            x1,
            clip.source_end(),
            false,
            end_resp.dragged() || end_resp.hovered(),
        ),
    ] {
        let color = if active { p.fg_primary } else { p.accent };
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(2.0, color),
        );
        let grip = Rect::from_center_size(pos2(x, rect.center().y), vec2(10.0, 34.0));
        painter.rect_filled(grip, CornerRadius::same(5), color);
        let tag = format_time(t);
        let anchor = if left_side {
            Align2::RIGHT_TOP
        } else {
            Align2::LEFT_TOP
        };
        let dx = if left_side { -6.0 } else { 6.0 };
        painter.text(
            pos2(x + dx, rect.top() + 6.0),
            anchor,
            tag,
            FontId::monospace(size::SM),
            p.fg_primary,
        );
    }

    if let Some(local) = playhead {
        let x = x_of(local);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(2.0, p.gold),
        );
    }
}

// ---------------------------------------------------------------- step 3

fn transcript_step(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    capture.asr_tick(ui.ctx());
    if let Some(clip) = &capture.loaded_clip {
        ui.label(
            RichText::new(format!(
                "Selection {} to {} ({:.1} s)",
                format_time(clip.source_start()),
                format_time(clip.source_end()),
                clip.trimmed_duration()
            ))
            .size(size::SM)
            .color(p.fg_muted),
        );
    }
    ui.add_space(space::XS);
    ui.label(
        RichText::new("What is said in the clip?")
            .size(size::MD)
            .strong()
            .color(p.fg_primary),
    );
    ui.label(
        RichText::new("Must match the audio exactly - it guides the voice.")
            .size(size::SM)
            .color(p.fg_muted),
    );
    ui.add_space(space::SM);

    let ctx = ui.ctx().clone();
    let mut play = false;
    let mut stop = false;
    let playing = capture.is_playing();
    ui.horizontal(|ui| {
        if playing {
            let b = pill_button(ui, "Stop", true);
            super::set_label(&b, Role::Button, "Stop playback");
            stop = b.clicked();
        } else {
            let b = pill_button(ui, "Play selection", false);
            super::set_label(&b, Role::Button, "Play selection");
            play = b.clicked();
        }
        let auto_busy = capture.asr.is_busy();
        ui.add_enabled_ui(!auto_busy, |ui| {
            let b = pill_button(ui, "Auto-transcribe", false);
            super::set_label(&b, Role::Button, "Auto-transcribe");
            if b.clicked() {
                capture.start_auto_transcribe(&ctx);
            }
        });
    });
    if playing {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
    if play {
        capture.play_selection();
    }
    if stop {
        capture.stop_playback();
    }
    ui.add_space(space::SM);

    let h = (ui.available_height() - 150.0).clamp(80.0, 220.0);
    let edit = ui.add_sized(
        [ui.available_width(), h],
        TextEdit::multiline(&mut capture.transcript)
            .hint_text("Type the words you hear...")
            .desired_width(f32::INFINITY),
    );
    super::set_label(&edit, Role::MultilineTextInput, "Transcript");
    ui.add_space(space::SM);
    verify_panel(ui, capture);
}

/// Inline verdict under the transcript box: progress, green match, amber close, red mismatch.
fn verify_panel(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    let ctx = ui.ctx().clone();

    if capture.asr.is_busy() {
        let label = capture.asr.stage().label();
        let label = if label.is_empty() {
            "Checking...".to_string()
        } else {
            label
        };
        ui.horizontal(|ui| {
            ui.spinner();
            let l = ui.label(RichText::new(&label).size(size::SM).color(p.accent));
            super::set_label(&l, Role::Label, "Verify progress");
        });
        return;
    }
    let mut check_now = false;
    if let Some(err) = capture.asr.error.clone() {
        toast(ui, &err, true);
        let b = pill_button(ui, "Retry check", false);
        super::set_label(&b, Role::Button, "Check transcript");
        if b.clicked() {
            check_now = true;
        }
    } else if capture.transcript.trim().is_empty() {
        ui.label(
            RichText::new(
                "Type the transcript, or press Auto-transcribe, to check it against the audio.",
            )
            .size(size::SM)
            .color(p.fg_muted),
        );
    } else if let Some(v) = capture.verification().cloned() {
        let src_start = capture
            .loaded_clip
            .as_ref()
            .map_or(0.0, |c| f64::from(c.source_start()));
        let (color, headline) = match v.verdict {
            Verdict::Match => (p.accent_teal, "Transcript matches the audio"),
            Verdict::Close => (p.gold, "Transcript is close to the audio"),
            Verdict::Mismatch => (p.danger, "Audio and transcript don't match"),
        };
        let l = ui.label(RichText::new(headline).size(size::MD).strong().color(color));
        super::set_label(&l, Role::Label, headline);
        if v.verdict != Verdict::Match {
            let n = v.transcript_words.iter().filter(|w| w.differs).count();
            ui.label(
                RichText::new(format!(
                    "{:.0}% of the words differ ({n} highlighted below).",
                    v.wer * 100.0
                ))
                .size(size::SM)
                .color(p.fg_muted),
            );
            ui.add_space(space::XS);
            let mut job = egui::text::LayoutJob::default();
            for (i, w) in v.transcript_words.iter().enumerate() {
                let fmt = egui::TextFormat {
                    font_id: FontId::proportional(size::MD),
                    color: if w.differs { color } else { p.fg_primary },
                    underline: if w.differs {
                        Stroke::new(1.5, color)
                    } else {
                        Stroke::NONE
                    },
                    ..egui::TextFormat::default()
                };
                let sep = if i + 1 < v.transcript_words.len() {
                    " "
                } else {
                    ""
                };
                job.append(&format!("{}{sep}", w.text), 0.0, fmt);
            }
            let hl = ui.label(job);
            super::set_label(&hl, Role::Label, "Transcript with differences highlighted");
            for d in v.diffs.iter().take(6) {
                let line = match d.kind {
                    DiffKind::Substitute => {
                        format!("\"{}\" was heard as \"{}\"", d.transcript, d.heard)
                    }
                    DiffKind::ExtraInTranscript => {
                        format!("\"{}\" was not heard in the audio", d.transcript)
                    }
                    DiffKind::MissingFromTranscript => {
                        format!("Heard but not in your transcript: \"{}\"", d.heard)
                    }
                };
                let dl = ui.label(RichText::new(&line).size(size::SM).color(p.fg_muted));
                super::set_label(&dl, Role::ListItem, &line);
            }
        }
        for h in &v.hints {
            let msg = h.message(src_start);
            let hl = ui.label(RichText::new(&msg).size(size::SM).color(color));
            super::set_label(&hl, Role::Label, &msg);
        }
        if v.verdict == Verdict::Mismatch {
            let heard = capture
                .asr_key()
                .and_then(|k| capture.asr.heard_for(k))
                .map(|h| h.text());
            if let Some(text) = heard.filter(|t| !t.is_empty()) {
                ui.add_space(space::XS);
                let b = pill_button(ui, "Use what Whisper heard", false);
                super::set_label(&b, Role::Button, "Use what Whisper heard");
                if b.clicked() {
                    capture.transcript = text;
                }
            }
        }
    } else if capture.asr.model_ready() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                RichText::new("Checking the transcript...")
                    .size(size::SM)
                    .color(p.fg_muted),
            );
        });
    } else {
        ui.horizontal(|ui| {
            let b = pill_button(ui, "Check transcript", false);
            super::set_label(&b, Role::Button, "Check transcript");
            if b.clicked() {
                check_now = true;
            }
            ui.label(
                RichText::new(format!(
                    "Downloads a {} MB speech model once.",
                    crate::asr_verify::whisper_download_mb()
                ))
                .size(size::SM)
                .color(p.fg_muted),
            );
        });
    }
    if check_now {
        capture.start_verify(&ctx);
    }
}

// ---------------------------------------------------------------- step 4

fn save_step(ui: &mut Ui, capture: &mut VoiceCaptureState) {
    let p = current_palette(ui.ctx());
    capture.asr_tick(ui.ctx());
    ui.label(
        RichText::new("Name it and confirm.")
            .size(size::MD)
            .color(p.fg_muted),
    );
    ui.add_space(space::MD);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Voice name")
                .size(size::MD)
                .color(p.fg_primary),
        );
        let edit = ui.add(
            TextEdit::singleline(&mut capture.voice_name)
                .hint_text("e.g. Tovia")
                .desired_width(260.0),
        );
        super::set_label(&edit, Role::TextInput, "Voice name");
    });
    ui.add_space(space::MD);
    let consent_label = "I have permission to clone this voice";
    let consent = ui.checkbox(&mut capture.consent_checked, consent_label);
    super::set_label(&consent, Role::CheckBox, consent_label);
    ui.add_space(space::MD);
    if let Some(clip) = &capture.loaded_clip {
        ui.label(
            RichText::new(format!(
                "Clip {} to {} ({:.1} s). Transcript: {} characters.",
                format_time(clip.source_start()),
                format_time(clip.source_end()),
                clip.trimmed_duration(),
                capture.transcript.trim().chars().count()
            ))
            .size(size::SM)
            .color(p.fg_muted),
        );
    }
    if let Some(v) = capture.verification() {
        let (color, text) = match v.verdict {
            Verdict::Match => (p.accent_teal, "Transcript matches the audio."),
            Verdict::Close => (p.gold, "Transcript is close to the audio; saving is fine."),
            Verdict::Mismatch => (
                p.danger,
                "The transcript does not match the audio, so the voice may stammer. Go back and fix it, or save anyway.",
            ),
        };
        ui.add_space(space::SM);
        let l = ui.label(RichText::new(text).size(size::SM).color(color));
        super::set_label(&l, Role::Label, text);
    }
    if let Some((msg, is_err)) = &capture.feedback {
        ui.add_space(space::SM);
        toast(ui, msg, *is_err);
    }
}

fn success_step(ui: &mut Ui, capture: &mut VoiceCaptureState, actions: &mut Vec<Action>) {
    let p = current_palette(ui.ctx());
    let Some(saved) = capture.wizard.saved.clone() else {
        return;
    };
    section_header(ui, &format!("Saved: {}", saved.label));
    ui.add_space(space::SM);
    ui.label(
        RichText::new("Your voice is ready.")
            .size(size::MD)
            .color(p.fg_muted),
    );
    ui.add_space(space::MD);
    let select = |actions: &mut Vec<Action>| {
        actions.push(Action::UpdateSettings {
            patch: SettingsPatch {
                selected_voice: Some(saved.id.clone()),
                ..SettingsPatch::default()
            },
        });
    };
    ui.horizontal(|ui| {
        let test = pill_button(ui, "Test voice", true);
        super::set_label(&test, Role::Button, "Test voice");
        if test.clicked() {
            select(actions);
            actions.push(Action::TtsTestVoice);
        }
        let usev = pill_button(ui, "Use this voice", false);
        super::set_label(&usev, Role::Button, "Use this voice");
        if usev.clicked() {
            select(actions);
            capture.close_wizard();
        }
        let export = pill_button(ui, "Export clip (WAV)", false);
        super::set_label(&export, Role::Button, "Export clip (WAV)");
        if export.clicked() {
            let dir = capture.export_dir.clone().or_else(downloads_dir);
            capture.wizard.export_note = Some(match dir {
                Some(dir) => match capture.export_clip_to(&dir, &saved.label) {
                    Ok(path) => (format!("Saved {}", path.display()), false),
                    Err(e) => (e, true),
                },
                None => ("No Downloads folder found.".to_string(), true),
            });
        }
    });
    if let Some((msg, is_err)) = &capture.wizard.export_note {
        ui.add_space(space::SM);
        toast(ui, msg, *is_err);
    }
}
