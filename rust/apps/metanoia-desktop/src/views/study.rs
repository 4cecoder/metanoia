//! Study tab: interlinear words, Strong's lexicon entry and cross references for the selected verse.

use egui::{Color32, RichText, TextEdit, Ui};
use metanoia_state::{Action, Job, LlmKind, Passage, State, TtsStatus};
use metanoia_tutor::{CallSpeaker, CallTurn, TutorContext, TutorWord};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header};

use super::set_label;

use crate::format::book_display_name;

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    section_header(ui, "Study");
    ui.add_space(space::SM);
    egui::ScrollArea::vertical()
        .id_salt("metanoia.study.scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            live_greek_call_panel(ui, state, actions);
            ui.add_space(space::SM);
            llm_panel(ui, state, actions);
            ui.add_space(space::SM);
            let Some(verse) = state.selection.iter().next().copied() else {
                ui.label("Select a verse in the Reader to study its Greek interlinear and Strong's lexicon.");
                return;
            };
            ui.label(
                RichText::new(format!(
                    "{} {}:{}",
                    book_display_name(&state.passage.book),
                    state.passage.chapter,
                    verse
                ))
                .size(size::MD)
                .strong(),
            );
            ui.add_space(space::SM);
            match &state.study {
                Job::Idle => {
                    ui.label("Loading study...");
                }
                Job::Loading => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading study...");
                    });
                }
                Job::Failed(err) => {
                    let p = current_palette(ui.ctx());
                    ui.label(
                        RichText::new(format!("Could not load study: {err}")).color(p.danger),
                    );
                }
                Job::Ready(data) if data.verse != verse => {
                    ui.label("Loading study...");
                }
                Job::Ready(data) => {
                    study_columns(ui, state, data, actions);
                }
            }
        });
}

/// Seamless "on a live call" offline Koine Greek & Scripture voice tutor with instant barge-in.
/// Strictly isolated to the active passage + Greek interlinear + Strong's lexicon.
fn live_greek_call_panel(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let p = current_palette(ui.ctx());
    let active_id = ui.make_persistent_id("metanoia.greek_call.active");
    let draft_id = ui.make_persistent_id("metanoia.greek_call.draft");
    let log_id = ui.make_persistent_id("metanoia.greek_call.log");

    let mut in_call: bool = ui.data(|d| d.get_temp::<bool>(active_id).unwrap_or(false));
    let mut draft: String = ui.data(|d| d.get_temp::<String>(draft_id).unwrap_or_default());
    let mut turns: Vec<CallTurn> =
        ui.data(|d| d.get_temp::<Vec<CallTurn>>(log_id).unwrap_or_default());

    let ctx = build_tutor_context(state);

    if !in_call {
        ui.horizontal_wrapped(|ui| {
            let start = pill_button(ui, "Start Greek Voice Call", true);
            set_label(&start, egui::Role::Button, "Start Greek Voice Call");
            if start.clicked() {
                in_call = true;
                let greeting = metanoia_tutor::offline_greek_reply(&ctx, "overview");
                turns.push(CallTurn {
                    speaker: CallSpeaker::Tutor,
                    text: greeting.clone(),
                });
                actions.push(Action::TtsStop);
                actions.push(Action::TtsSpeakText { text: greeting });
            }
            ui.label(
                RichText::new("Offline Greek & verse voice tutor · instant barge-in")
                    .size(size::SM)
                    .color(p.fg_muted),
            );
        });
        ui.data_mut(|d| {
            d.insert_temp(active_id, in_call);
            d.insert_temp(log_id, turns);
        });
        return;
    }

    let speaking = state.tts.status == TtsStatus::Playing;
    let thinking = state.tts.status == TtsStatus::Synthesizing;
    let ring_color = if speaking {
        Color32::from_rgb(0x23, 0xA5, 0x5A) // Discord speaking green
    } else if thinking {
        p.gold
    } else {
        p.fg_muted
    };
    let call_status = if speaking {
        "Speaking · tap Interrupt to barge in"
    } else if thinking {
        "Preparing Greek voice reply..."
    } else {
        "On call · ask about the Greek or tap a prompt"
    };

    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(12))
        .corner_radius(egui::CornerRadius::same(14))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                super::avatar::draw_chibi_avatar(
                    ui,
                    &state.settings.selected_voice,
                    48.0,
                    speaking,
                    thinking,
                    true,
                );
                ui.add_space(space::XS);

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Greek Tutor Call · {}",
                            if ctx.reference.is_empty() {
                                "Select a verse"
                            } else {
                                &ctx.reference
                            }
                        ))
                        .size(size::MD)
                        .strong()
                        .color(p.fg_primary),
                    );
                    ui.label(RichText::new(call_status).size(size::SM).color(ring_color));
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let end = pill_button(ui, "End Call", false);
                    set_label(&end, egui::Role::Button, "End Call");
                    if end.clicked() {
                        in_call = false;
                        actions.push(Action::TtsStop);
                    }
                    if speaking || thinking {
                        let barge = pill_button(ui, "Interrupt", true);
                        set_label(&barge, egui::Role::Button, "Interrupt");
                        if barge.clicked() {
                            actions.push(Action::TtsStop);
                        }
                    }
                });
            });

            ui.add_space(space::XS);
            // Quick 1-tap Greek tutor pills
            let mut submitted_question: Option<String> = None;
            ui.horizontal_wrapped(|ui| {
                for (label, prompt) in [
                    ("Pronounce Greek", "Pronounce the Greek words in this verse"),
                    ("Parse Grammar", "Break down the Greek grammar and verbs"),
                    ("Key Word", "Explain the key Greek word meaning"),
                    ("Quiz Me", "Quiz me on a Greek word in this verse"),
                ] {
                    let btn = pill_button(ui, label, false);
                    set_label(&btn, egui::Role::Button, label);
                    if btn.clicked() {
                        submitted_question = Some(prompt.to_owned());
                    }
                }
            });

            ui.add_space(space::XS);
            ui.horizontal(|ui| {
                let edit = ui.add(
                    TextEdit::singleline(&mut draft)
                        .hint_text(
                            "Ask about any Greek word, tense, or meaning (Enter to barge in & ask)",
                        )
                        .desired_width(360.0),
                );
                set_label(&edit, egui::Role::TextInput, "Greek Call question");
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ask = pill_button(ui, "Ask", true);
                set_label(&ask, egui::Role::Button, "Ask Greek Tutor");
                if (ask.clicked() || enter) && !draft.trim().is_empty() {
                    submitted_question = Some(draft.trim().to_owned());
                    draft.clear();
                }
            });

            if let Some(q) = submitted_question {
                // Instant barge-in: stop active narration before speaking the new reply.
                actions.push(Action::TtsStop);
                turns.push(CallTurn {
                    speaker: CallSpeaker::User,
                    text: q.clone(),
                });
                let reply = metanoia_tutor::offline_greek_reply(&ctx, &q);
                turns.push(CallTurn {
                    speaker: CallSpeaker::Tutor,
                    text: reply.clone(),
                });
                if turns.len() > 10 {
                    let excess = turns.len() - 10;
                    turns.drain(0..excess);
                }
                actions.push(Action::TtsSpeakText { text: reply });
            }

            if !turns.is_empty() {
                ui.add_space(space::XS);
                for turn in turns.iter().rev().take(4).rev() {
                    let (prefix, color) = match turn.speaker {
                        CallSpeaker::User => ("You: ", p.accent_teal),
                        CallSpeaker::Tutor => ("Tutor: ", p.fg_primary),
                    };
                    ui.label(
                        RichText::new(format!("{prefix}{}", turn.text))
                            .size(size::SM)
                            .color(color),
                    );
                }
            }
        });

    ui.data_mut(|d| {
        d.insert_temp(active_id, in_call);
        d.insert_temp(draft_id, draft);
        d.insert_temp(log_id, turns);
    });
}

fn build_tutor_context(state: &State) -> TutorContext {
    let Some(verse_num) = state.selection.iter().next().copied() else {
        return TutorContext::default();
    };
    let reference = format!(
        "{} {}:{}",
        book_display_name(&state.passage.book),
        state.passage.chapter,
        verse_num
    );
    let verse_text = match &state.chapter {
        Job::Ready(ch) => ch
            .iter()
            .find(|v| v.number == verse_num)
            .map(|v| v.text.clone())
            .unwrap_or_default(),
        _ => String::new(),
    };
    let words = match &state.study {
        Job::Ready(data) if data.verse == verse_num => data
            .words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let def = match &data.lexicon {
                    Some(lex) if data.selected_word == Some(i) || lex.strongs == w.strongs => {
                        lex.definition.clone()
                    }
                    _ => String::new(),
                };
                let translit = match &data.lexicon {
                    Some(lex) if lex.strongs == w.strongs => lex.transliteration.clone(),
                    _ => String::new(),
                };
                TutorWord {
                    original: w.original_text.clone(),
                    transliteration: translit,
                    lemma: w.lemma.clone(),
                    strongs: w.strongs.clone(),
                    morph: w.morph.clone(),
                    gloss: w.translation.clone(),
                    definition: def,
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    TutorContext {
        reference,
        verse_text,
        words,
    }
}

/// AI study prompts. They run only when the user asks, and only when an endpoint is set in
/// Settings; otherwise the panel says so.
fn llm_panel(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        for (kind, label) in [
            (LlmKind::ChapterSummary, "Summarise chapter"),
            (LlmKind::VerseStudy, "Study verse"),
            (LlmKind::WordStudy, "Word study"),
        ] {
            let response = ui.button(label);
            set_label(&response, egui::Role::Button, label);
            if response.clicked() {
                actions.push(Action::RunLlm { kind });
            }
        }
    });
    let Some(kind) = state.llm.kind else {
        return;
    };
    let heading = match kind {
        LlmKind::ChapterSummary => "Chapter summary",
        LlmKind::VerseStudy => "Verse study",
        LlmKind::WordStudy => "Word study",
    };
    match &state.llm.job {
        Job::Idle => {}
        Job::Loading => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{heading}: asking the model..."));
            });
        }
        Job::Ready(text) => {
            ui.label(RichText::new(heading).size(size::SM));
            ui.label(text);
        }
        Job::Failed(err) => {
            let p = current_palette(ui.ctx());
            ui.label(RichText::new(format!("{heading}: {err}")).color(p.danger));
        }
    }
}

fn study_columns(
    ui: &mut Ui,
    state: &State,
    data: &metanoia_state::StudyData,
    actions: &mut Vec<Action>,
) {
    {
        {
            ui.columns(2, |cols| {
                let ui = &mut cols[0];
                section_header(ui, "Interlinear");
                super::inspector::ot_notice(ui, state, data);
                if data.words.is_empty() {
                    ui.add_space(space::XS);
                    if pill_button(ui, "Open John 1:1 (Greek NT)", false).clicked() {
                        actions.push(Action::OpenVerse {
                            passage: Passage::new(&state.passage.version, "John", 1, Some(1)),
                            verse: 1,
                        });
                    }
                }
                for (i, word) in data.words.iter().enumerate() {
                    let text = super::inspector::word_text(word);
                    let row = ui.selectable_label(data.selected_word == Some(i), text);
                    set_label(&row, egui::Role::ListItem, &format!("Word {}", i + 1));
                    row.context_menu(|ui| {
                        ui.set_min_width(190.0);
                        if ui.button("Inspect in Lexicon").clicked() {
                            actions.push(Action::SelectWord { index: i });
                            ui.close();
                        }
                        if ui
                            .button(format!("Copy Greek ({})", word.original_text))
                            .clicked()
                        {
                            ui.ctx().copy_text(word.original_text.clone());
                            ui.close();
                        }
                        if !word.lemma.is_empty()
                            && ui.button(format!("Copy lemma ({})", word.lemma)).clicked()
                        {
                            ui.ctx().copy_text(word.lemma.clone());
                            ui.close();
                        }
                        if !word.strongs.is_empty()
                            && ui
                                .button(format!("Copy Strong's ({})", word.strongs))
                                .clicked()
                        {
                            ui.ctx().copy_text(word.strongs.clone());
                            ui.close();
                        }
                    });
                    if row.clicked() {
                        actions.push(Action::SelectWord { index: i });
                    }
                }
                let ui = &mut cols[1];
                section_header(ui, "Lexicon");
                match &data.lexicon {
                    Some(lex) => {
                        ui.label(
                            RichText::new(&lex.lemma)
                                .size(size::LG)
                                .color(current_palette(ui.ctx()).fg_primary),
                        );
                        ui.label(format!("{} \u{00b7} {}", lex.strongs, lex.transliteration));
                        ui.label(&lex.definition);
                        let text = if lex.favorite {
                            "Remove favorite"
                        } else {
                            "Save favorite"
                        };
                        let favorite = ui.button(text);
                        set_label(&favorite, egui::Role::Button, text);
                        if favorite.clicked() {
                            actions.push(Action::ToggleLexiconFavorite);
                        }
                        if !lex.usage.is_empty() {
                            ui.label(RichText::new(&lex.usage).size(size::SM));
                        }
                    }
                    None => {
                        ui.label("Select a word to see its entry.");
                    }
                }
                super::inspector::lexicon_footer(ui, data);
                section_header(ui, "Cross references");
                for cr in &data.cross_refs {
                    let label = format!(
                        "{} {}:{}",
                        book_display_name(&cr.to_book),
                        cr.to_chapter,
                        cr.to_verse
                    );
                    if ui.button(&label).clicked() {
                        actions.push(Action::OpenVerse {
                            passage: Passage::new(
                                &state.passage.version,
                                &cr.to_book,
                                cr.to_chapter,
                                Some(cr.to_verse),
                            ),
                            verse: cr.to_verse,
                        });
                    }
                }
            });
        }
    }
}
