//! Study tab: interlinear words, Strong's lexicon entry and cross references for the selected verse.

use std::sync::{Arc, Mutex, OnceLock};

use egui::{Color32, CornerRadius, RichText, Stroke, TextEdit, Ui};
use metanoia_db::corpus::{ConcordanceReport, Corpus, WitnessComparison};
use metanoia_state::{Action, Job, LlmKind, Passage, State, TtsStatus};
use metanoia_tutor::{CallSpeaker, CallTurn, TutorContext, TutorWord};
use metanoia_ui::tokens::{size, space};
use metanoia_ui::{current_palette, pill_button, section_header};

use super::set_label;

use crate::asr_verify::{AsrProvider, WhisperProvider};
use crate::format::book_display_name;
use crate::voice_capture::MicRecorder;

type PendingMicTurn = Arc<Mutex<Option<Result<(String, String), String>>>>;
type StreamedClauseQueue = Arc<Mutex<Vec<(u64, String)>>>;

struct CallMicState {
    session: Arc<metanoia_tutor::realtime::CallSession>,
    recorder: Option<MicRecorder>,
    busy: bool,
    status: Option<String>,
    pending_turn: PendingMicTurn,
    streamed_clauses: StreamedClauseQueue,
}

impl Default for CallMicState {
    fn default() -> Self {
        Self {
            session: Arc::new(metanoia_tutor::realtime::CallSession::new()),
            recorder: None,
            busy: false,
            status: None,
            pending_turn: Arc::new(Mutex::new(None)),
            streamed_clauses: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

fn spawn_streaming_tutor_turn(ctx: TutorContext, question: String, egui_ctx: egui::Context) {
    let mic_arc = call_mic(&egui_ctx);
    let Ok(mut ms) = mic_arc.lock() else {
        return;
    };
    let session = Arc::clone(&ms.session);
    let queue = Arc::clone(&ms.streamed_clauses);
    if let Ok(mut q) = queue.lock() {
        q.clear();
    }
    let (turn_id, cancel) = session.begin_turn();
    ms.busy = true;
    ms.status = Some("Thinking...".to_string());
    let models_dir = desktop_models_dir();
    let mic_done = Arc::clone(&mic_arc);
    std::thread::spawn(move || {
        metanoia_tutor::realtime::stream_reply_with_edge_llm(
            &models_dir,
            &ctx,
            &question,
            &cancel,
            |clause| {
                if session.is_turn_active(turn_id) {
                    if let Ok(mut q) = queue.lock() {
                        q.push((turn_id, clause.to_owned()));
                    }
                    egui_ctx.request_repaint();
                }
            },
        );
        if let Ok(mut ms_done) = mic_done.lock() {
            if ms_done.session.is_turn_active(turn_id) {
                ms_done.busy = false;
                ms_done.status = None;
            }
        }
        egui_ctx.request_repaint();
    });
}

fn call_mic(ctx: &egui::Context) -> Arc<Mutex<CallMicState>> {
    let id = egui::Id::unique("metanoia.study.call_mic_state");
    if let Some(existing) = ctx.data(|d| d.get_temp::<Arc<Mutex<CallMicState>>>(id)) {
        return existing;
    }
    let state = Arc::new(Mutex::new(CallMicState::default()));
    ctx.data_mut(|d| d.insert_temp(id, Arc::clone(&state)));
    state
}

fn desktop_models_dir() -> std::path::PathBuf {
    crate::paths::default_data_dir().join("models")
}

#[derive(Default)]
struct StudyToolsState {
    concordance: Option<ConcordanceReport>,
    concordance_error: Option<String>,
    compare_key: Option<(String, u16, u16)>,
    comparisons: Vec<WitnessComparison>,
    compare_error: Option<String>,
}

fn study_tools() -> &'static Mutex<StudyToolsState> {
    static TOOLS: OnceLock<Mutex<StudyToolsState>> = OnceLock::new();
    TOOLS.get_or_init(|| Mutex::new(StudyToolsState::default()))
}

fn open_desktop_corpus() -> Result<Corpus, String> {
    let data_dir = crate::paths::default_data_dir();
    let mut starts = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            starts.push(dir.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    let env_dir = std::env::var_os("METANOIA_CONTENT_DIR").map(std::path::PathBuf::from);
    let start_refs: Vec<&std::path::Path> =
        starts.iter().map(std::path::PathBuf::as_path).collect();
    let content_dir = crate::paths::find_content_dir(env_dir.as_deref(), &data_dir, &start_refs)
        .ok_or_else(|| "content directory not found".to_string())?;
    Corpus::open(&content_dir).map_err(|e| e.to_string())
}

fn run_concordance(strongs: &str) {
    let res = open_desktop_corpus().and_then(|c| {
        c.concordance_by_strongs(strongs, 60)
            .map_err(|e| e.to_string())
    });
    if let Ok(mut st) = study_tools().lock() {
        match res {
            Ok(rep) => {
                st.concordance = Some(rep);
                st.concordance_error = None;
            }
            Err(e) => {
                st.concordance_error = Some(e);
            }
        }
    }
}

fn run_compare_verse(book: &str, chapter: u16, verse: u16) {
    let res = open_desktop_corpus().and_then(|c| {
        c.compare_verse(book, u32::from(chapter), u32::from(verse))
            .map_err(|e| e.to_string())
    });
    if let Ok(mut st) = study_tools().lock() {
        st.compare_key = Some((book.to_string(), chapter, verse));
        match res {
            Ok(rows) => {
                st.comparisons = rows;
                st.compare_error = None;
            }
            Err(e) => {
                st.comparisons.clear();
                st.compare_error = Some(e);
            }
        }
    }
}

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>, user_db: &std::path::Path) {
    if super::greek_school::show(ui, user_db) {
        return;
    }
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
            ui.horizontal_wrapped(|ui| {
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
                let cmp = pill_button(ui, "Compare All Witnesses", false);
                set_label(&cmp, egui::Role::Button, "Compare All Witnesses");
                if cmp.clicked() {
                    run_compare_verse(&state.passage.book, state.passage.chapter, verse);
                }
            });
            render_compare_panel(ui, &state.passage.book, state.passage.chapter, verse);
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
        super::greek_school::entry(ui);
        ui.add_space(space::SM);
        ui.horizontal_wrapped(|ui| {
            let start = pill_button(ui, "Start Greek Voice Call", true);
            set_label(&start, egui::Role::Button, "Start Greek Voice Call");
            if start.clicked() {
                in_call = true;
                actions.push(Action::TtsStop);
                spawn_streaming_tutor_turn(ctx.clone(), "overview".to_owned(), ui.ctx().clone());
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
        .corner_radius(CornerRadius::same(14))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                super::avatar::draw_chibi_avatar(
                    ui,
                    &state.settings.selected_voice,
                    68.0,
                    speaking,
                    thinking,
                    true,
                );
                ui.add_space(space::SM);

                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Live Call · {} · {}",
                            super::avatar::friendly_subtitle(&state.settings.selected_voice),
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
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for (vid, label) in [
                            ("scourby", "Scourby"),
                            ("lennox", "Lennox"),
                            ("roumie", "Roumie"),
                            ("mari", "Mari"),
                            ("dawkins", "Dawkins"),
                            ("tovia", "Tovia"),
                        ] {
                            let active = state.settings.selected_voice.eq_ignore_ascii_case(vid);
                            let btn = pill_button(ui, label, active);
                            set_label(
                                &btn,
                                egui::Role::Button,
                                &format!("Switch narrator to {label}"),
                            );
                            if btn.clicked() && !active {
                                if let Ok(ms) = call_mic(ui.ctx()).lock() {
                                    ms.session.barge_in();
                                }
                                actions.push(Action::TtsStop);
                                actions.push(Action::UpdateSettings {
                                    patch: metanoia_state::SettingsPatch {
                                        selected_voice: Some(vid.to_string()),
                                        ..Default::default()
                                    },
                                });
                            }
                        }
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let end = pill_button(ui, "End Call", false);
                    set_label(&end, egui::Role::Button, "End Call");
                    if end.clicked() {
                        in_call = false;
                        if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                            ms.session.barge_in();
                            ms.busy = false;
                            ms.status = None;
                        }
                        actions.push(Action::TtsStop);
                    }
                    if speaking || thinking {
                        let barge = pill_button(ui, "Interrupt", true);
                        set_label(&barge, egui::Role::Button, "Interrupt");
                        if barge.clicked() {
                            if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                                ms.session.barge_in();
                                ms.busy = false;
                                ms.status = None;
                            }
                            actions.push(Action::TtsStop);
                        }
                    }
                });
            });

            ui.add_space(space::XS);
            // Poll any finished mic -> Whisper Tiny -> Edge LLM turn AND streamed clauses.
            let mut finished_mic: Option<Result<(String, String), String>> = None;
            let mut ready_clauses: Vec<String> = Vec::new();
            let mut is_recording = false;
            let mut rec_secs = 0.0f32;
            let mut rec_level = 0.0f32;
            let mut mic_busy = false;
            let mut mic_status: Option<String> = None;
            if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                if let Ok(mut slot) = ms.pending_turn.lock() {
                    finished_mic = slot.take();
                }
                if let Ok(mut q) = ms.streamed_clauses.lock() {
                    let drained: Vec<(u64, String)> = q.drain(..).collect();
                    for (tid, clause) in drained {
                        if ms.session.is_turn_active(tid) {
                            ready_clauses.push(clause);
                        }
                    }
                }
                if finished_mic.is_some() {
                    ms.busy = false;
                    ms.status = None;
                }
                if let Some(ref rec) = ms.recorder {
                    is_recording = true;
                    rec_secs = rec.elapsed_secs();
                    rec_level = rec.live_level();
                }
                mic_busy = ms.busy;
                mic_status = ms.status.clone();
            }
            if is_recording || mic_busy {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(20));
            }
            if !ready_clauses.is_empty() {
                let joined = ready_clauses.join(" ");
                turns.push(CallTurn {
                    speaker: CallSpeaker::Tutor,
                    text: joined.clone(),
                });
                if turns.len() > 10 {
                    let excess = turns.len() - 10;
                    turns.drain(0..excess);
                }
                actions.push(Action::TtsSpeakText { text: joined });
            }
            if let Some(res) = finished_mic {
                match res {
                    Ok((spoken, reply)) => {
                        turns.push(CallTurn {
                            speaker: CallSpeaker::User,
                            text: spoken,
                        });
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
                    Err(err) => {
                        if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                            ms.status = Some(err);
                        }
                    }
                }
            }

            // Skype/Discord Call Dock: Talk (Mic) + Quick 1-tap Greek tutor pills
            let mut submitted_question: Option<String> = None;
            ui.horizontal_wrapped(|ui| {
                let mic_label = if is_recording {
                    format!("Stop & Send ({rec_secs:.1}s)")
                } else if mic_busy {
                    "Listening / Thinking...".to_string()
                } else {
                    "Talk (Mic)".to_string()
                };
                let mic_btn = pill_button(ui, &mic_label, is_recording || !mic_busy);
                set_label(&mic_btn, egui::Role::Button, "Talk Mic");
                if mic_btn.clicked() && !mic_busy {
                    if is_recording {
                        if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                            if let Some(rec) = ms.recorder.take() {
                                match rec.stop() {
                                    Ok(clip) => {
                                        ms.busy = true;
                                        ms.status =
                                            Some("Transcribing with Whisper Tiny...".to_string());
                                        let out = Arc::clone(&ms.pending_turn);
                                        let tutor_ctx = ctx.clone();
                                        let models_dir = desktop_models_dir();
                                        std::thread::spawn(move || {
                                            let whisper =
                                                WhisperProvider::new(models_dir.join("whisper"));
                                            let res = whisper
                                                .acquire(&mut |_| {})
                                                .and_then(|t| {
                                                    t.transcribe(&clip.samples_24k, Some("en"))
                                                })
                                                .and_then(|heard| {
                                                    let q = heard
                                                        .iter()
                                                        .map(|w| w.word.trim())
                                                        .filter(|s| !s.is_empty())
                                                        .collect::<Vec<_>>()
                                                        .join(" ");
                                                    if q.is_empty() {
                                                        Err("Didn't catch any speech. Try speaking closer to the mic.".to_string())
                                                    } else {
                                                        let reply = metanoia_tutor::edge_llm::answer_with_edge_llm(
                                                            &models_dir,
                                                            &tutor_ctx,
                                                            &q,
                                                        );
                                                        Ok((q, reply))
                                                    }
                                                });
                                            if let Ok(mut guard) = out.lock() {
                                                *guard = Some(res);
                                            }
                                        });
                                    }
                                    Err(e) => {
                                        ms.status = Some(e);
                                    }
                                }
                            }
                        }
                    } else {
                        // Instant barge-in on mic tap!
                        actions.push(Action::TtsStop);
                        match MicRecorder::start(ui.ctx().clone()) {
                            Ok(rec) => {
                                if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                                    ms.recorder = Some(rec);
                                    ms.status = Some("Mic live — speak your question".to_string());
                                }
                            }
                            Err(e) => {
                                if let Ok(mut ms) = call_mic(ui.ctx()).lock() {
                                    ms.status = Some(e);
                                }
                            }
                        }
                    }
                }
                if is_recording {
                    let bars = ((rec_level * 12.0).round() as usize).clamp(1, 10);
                    ui.label(
                        RichText::new("|".repeat(bars))
                            .size(size::SM)
                            .color(Color32::from_rgb(0x23, 0xA5, 0x5A)),
                    );
                }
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
            if let Some(st_msg) = mic_status {
                ui.label(RichText::new(st_msg).size(size::XS).color(p.fg_muted));
            }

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
                // Instant barge-in + off-thread clause streaming (never blocks UI frame).
                actions.push(Action::TtsStop);
                turns.push(CallTurn {
                    speaker: CallSpeaker::User,
                    text: q.clone(),
                });
                if turns.len() > 10 {
                    let excess = turns.len() - 10;
                    turns.drain(0..excess);
                }
                spawn_streaming_tutor_turn(ctx.clone(), q, ui.ctx().clone());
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
                                .button(format!("Find all LXX + NT occurrences ({})", word.strongs))
                                .clicked()
                        {
                            run_concordance(&word.strongs);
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
                        ui.horizontal_wrapped(|ui| {
                            let favorite = ui.button(text);
                            set_label(&favorite, egui::Role::Button, text);
                            if favorite.clicked() {
                                actions.push(Action::ToggleLexiconFavorite);
                            }
                            if !lex.strongs.is_empty() {
                                let conc_label =
                                    format!("Find LXX + NT Occurrences ({})", lex.strongs);
                                let conc = pill_button(ui, &conc_label, false);
                                set_label(&conc, egui::Role::Button, &conc_label);
                                if conc.clicked() {
                                    run_concordance(&lex.strongs);
                                }
                            }
                        });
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
            render_concordance_panel(ui, state, actions);
        }
    }
}

fn render_compare_panel(ui: &mut Ui, book: &str, chapter: u16, verse: u16) {
    let p = current_palette(ui.ctx());
    let Ok(mut st) = study_tools().lock() else {
        return;
    };
    let matches_current = st
        .compare_key
        .as_ref()
        .is_some_and(|(b, c, v)| b == book && *c == chapter && *v == verse);
    if !matches_current {
        return;
    }
    let mut close = false;
    ui.add_space(space::XS);
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 8))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(0xD4, 0xAF, 0x37, 80),
        ))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                section_header(ui, "Compare Witnesses");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        close = true;
                    }
                });
            });
            if let Some(err) = &st.compare_error {
                ui.label(RichText::new(err).size(size::SM).color(p.danger));
            }
            for row in &st.comparisons {
                ui.add_space(space::XS);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} ({})", row.witness_name, row.language))
                            .size(size::XS)
                            .strong()
                            .color(p.gold),
                    );
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(row.text.clone());
                    }
                });
                ui.label(RichText::new(&row.text).size(size::SM).color(p.fg_primary));
            }
        });
    if close {
        st.compare_key = None;
        st.comparisons.clear();
    }
}

fn render_concordance_panel(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let p = current_palette(ui.ctx());
    let Ok(mut st) = study_tools().lock() else {
        return;
    };
    let Some(report) = st.concordance.clone() else {
        if let Some(err) = &st.concordance_error {
            ui.add_space(space::SM);
            ui.label(RichText::new(err).size(size::SM).color(p.danger));
        }
        return;
    };
    let mut close = false;
    ui.add_space(space::MD);
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 8))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 24),
        ))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                section_header(
                    ui,
                    &format!(
                        "Cross-Testament Concordance · {} ({} OT LXX · {} NT)",
                        report.strongs, report.ot_count, report.nt_count
                    ),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(space::XS);
            if report.hits.is_empty() {
                ui.label(
                    RichText::new("No occurrences found in installed Greek witnesses.")
                        .size(size::SM)
                        .color(p.fg_muted),
                );
            } else {
                for hit in &report.hits {
                    let ref_label = format!(
                        "[{}] {} {}:{} ({})",
                        hit.testament,
                        book_display_name(&hit.work),
                        hit.chapter,
                        hit.verse,
                        hit.surface
                    );
                    let row = ui.selectable_label(false, format!("{ref_label}\n{}", hit.text));
                    if row.clicked() {
                        let ch = u16::try_from(hit.chapter).unwrap_or(1);
                        let vs = u16::try_from(hit.verse).unwrap_or(1);
                        actions.push(Action::OpenVerse {
                            passage: Passage::new(&state.passage.version, &hit.work, ch, Some(vs)),
                            verse: vs,
                        });
                    }
                    ui.add_space(space::XS);
                }
            }
        });
    if close {
        st.concordance = None;
    }
}
