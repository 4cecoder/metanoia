//! Reading column: continuous scrolling over a window of chapters. The focused chapter has the
//! full verse actions; its neighbours above and below are read-only rows under a subtle chapter
//! heading. Near the bottom the next chapter is appended, near the top (when the reader scrolls up)
//! the previous one is prepended without moving what the reader sees, and the chapter that is
//! mostly in view becomes `State::passage` after a short debounce.
//!
//! View memory (`Mem`, in egui's temp data) keeps what is needed between frames: the scroll offset,
//! the block list with measured heights, and the verse at the top of the view. Layout changes
//! (parallel, font size, theme, width) and navigation re-anchor that verse.

use std::collections::HashMap;

use egui::style::ScrollAnimation;
use egui::{Align, Id, Layout, Rect, Response, RichText, Role, ScrollArea, Sense, Ui, UiBuilder};
use metanoia_state::{Action, Job, Passage, ScrollAnchor, State, TtsStatus, Verse};
use metanoia_ui::components::scripture_measure;
use metanoia_ui::tokens::{highlight_color, size, space};
use metanoia_ui::{current_palette, fonts, verse_column_width, verse_row_styled, VerseStyle};

use super::{note_editor_id, record_verse, select_only};
use crate::format::{book_display_name, passage_title};
use crate::ui_registry::record;

/// Seconds a chapter must stay the mostly-visible one before it becomes the focused chapter.
pub const FOCUS_DEBOUNCE: f64 = 0.12;
/// A neighbouring chapter is requested when less than this fraction of a viewport is left.
const EDGE_FRACTION: f32 = 0.75;
/// Width of the verse-number column (matches `metanoia_ui`'s verse rows).
const NUMBER_INDENT: f32 = 28.0;
/// Height of one verse action button, and the width the five of them take with their gaps.
const ACTION_SIZE: f32 = 26.0;

/// A chapter of the window, by book and chapter (the witness is the same for all of them).
type Key = (String, u16);

/// Everything that changes row heights. A change re-anchors the top verse.
#[derive(Debug, Clone, PartialEq)]
struct Sig {
    parallel: bool,
    parallel_ready: bool,
    font_bits: u32,
    numbers: bool,
    width: i32,
    version: String,
    dark: bool,
}

/// What decides a block's height besides its width: its role, load state and parallel text.
type Tag = (bool, u8, bool);

/// The verse at the top of the view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopVerse {
    pub book: String,
    pub chapter: u16,
    pub verse: u16,
}

#[derive(Clone, Default)]
struct Mem {
    sig: Option<Sig>,
    keys: Vec<Key>,
    tags: Vec<Tag>,
    /// Drawn height of each block last frame (parallel to `keys`).
    heights: Vec<f32>,
    /// Block that held the top of the view last frame.
    view_key: Option<Key>,
    /// Scroll offset after last frame.
    offset: f32,
    /// Height of the view and of the blocks without the tail padding, last frame.
    view_h: f32,
    natural_h: f32,
    /// Content height drawn last frame (egui's scroll bound for the next one).
    content_h: f32,
    /// The reader scrolled since the last navigation; only then does focus follow the view.
    moved: bool,
    top: Option<TopVerse>,
    pending: Option<ScrollAnchor>,
    seen_seq: u64,
    /// Mostly-visible chapter that is not the focused one yet, and since when.
    candidate: Option<(Key, f64)>,
    last_forward: Option<Key>,
    last_back: Option<Key>,
    /// Heights measured off screen, valid for `sig`.
    measured: HashMap<(Key, Tag), f32>,
}

fn mem_id() -> Id {
    Id::unique("metanoia.reader.mem")
}

fn load_mem(ctx: &egui::Context) -> Mem {
    ctx.data_mut(|d| d.remove_temp::<Mem>(mem_id()))
        .unwrap_or_default()
}

fn store_mem(ctx: &egui::Context, mem: Mem) {
    ctx.data_mut(|d| d.insert_temp(mem_id(), mem));
}

/// The verse at the top of the reader last frame, for anchoring a witness switch.
pub fn top_verse(ctx: &egui::Context) -> Option<TopVerse> {
    ctx.data(|d| d.get_temp::<Mem>(mem_id()))
        .and_then(|m| m.top)
}

/// One chapter of the window as the view sees it.
struct BlockView<'a> {
    passage: &'a Passage,
    verses: &'a Job<Vec<Verse>>,
    parallel: &'a Job<Vec<Verse>>,
    current: bool,
}

impl BlockView<'_> {
    fn key(&self) -> Key {
        (self.passage.book.clone(), self.passage.chapter)
    }

    fn tag(&self, parallel_on: bool) -> Tag {
        let status = match self.verses {
            Job::Ready(_) => 1,
            Job::Failed(_) => 2,
            _ => 0,
        };
        (
            self.current,
            status,
            parallel_on && matches!(self.parallel, Job::Ready(_)),
        )
    }
}

fn window_blocks(state: &State) -> Vec<BlockView<'_>> {
    let reader = &state.reader;
    let mut blocks: Vec<BlockView<'_>> = reader
        .before
        .iter()
        .map(|b| BlockView {
            passage: &b.passage,
            verses: &b.verses,
            parallel: &b.parallel,
            current: false,
        })
        .collect();
    blocks.push(BlockView {
        passage: &state.passage,
        verses: &state.chapter,
        parallel: &state.parallel,
        current: true,
    });
    blocks.extend(reader.after.iter().map(|b| BlockView {
        passage: &b.passage,
        verses: &b.verses,
        parallel: &b.parallel,
        current: false,
    }));
    blocks
}

/// State of one drawing pass over the blocks.
struct Pass<'a> {
    state: &'a State,
    style: VerseStyle,
    column: f32,
    /// Top of the visible area, in screen coordinates.
    clip_top: f32,
    actions: &'a mut Vec<Action>,
    /// Off-screen measuring: no actions, no registry records, no scrolling, no tracking.
    dry: bool,
    /// First verse whose bottom is below `clip_top`.
    top: Option<TopVerse>,
    /// A scroll request still waiting for its verse or chapter.
    pending: Option<ScrollAnchor>,
    /// True once `pending` was applied this frame.
    applied: bool,
}

pub fn content(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let style = VerseStyle {
        font_size: state.settings.english_font_size as f32,
        show_number: state.settings.show_verse_numbers,
    };
    let column = verse_column_width(&style);
    ui.add_space(space::XS);
    centred_column(ui, column, |ui| {
        let p = current_palette(ui.ctx());
        // Indented by the verse-number column so the heading lines up with the scripture.
        ui.horizontal(|ui| {
            if style.show_number {
                ui.add_space(NUMBER_INDENT);
            }
            // Truncate (full title on hover) instead of overflowing the card on narrow windows.
            ui.add(
                egui::Label::new(
                    RichText::new(passage_title(&state.passage))
                        .size(size::XL)
                        .color(p.fg_primary),
                )
                .truncate(),
            );
        });
    });
    ui.add_space(space::SM);

    let blocks = window_blocks(state);
    let alone = state.reader.before.is_empty() && state.reader.after.is_empty();
    if alone && !matches!(state.chapter, Job::Ready(_)) {
        let mut mem = load_mem(ui.ctx());
        mem.keys.clear();
        mem.heights.clear();
        mem.tags.clear();
        mem.view_key = None;
        store_mem(ui.ctx(), mem);
        match &state.chapter {
            Job::Idle => {}
            Job::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading chapter...");
                });
            }
            Job::Failed(err) => {
                let p = current_palette(ui.ctx());
                ui.label(
                    RichText::new(format!("Could not load this chapter: {err}")).color(p.danger),
                );
            }
            Job::Ready(_) => {}
        }
        return;
    }
    if state.settings.parallel {
        parallel_headers(ui, state);
    }
    scroll_window(ui, state, &blocks, style, column, actions);
}

/// Pane titles above the two columns of parallel mode.
fn parallel_headers(ui: &mut Ui, state: &State) {
    let p = current_palette(ui.ctx());
    ui.columns(2, |cols| {
        cols[0].label(
            RichText::new(crate::format::witness_short(&state.passage.version))
                .size(size::SM)
                .color(p.fg_muted),
        );
        cols[1].label(
            RichText::new(crate::format::witness_short(
                &state.settings.parallel_witness,
            ))
            .size(size::SM)
            .color(p.fg_muted),
        );
    });
    if let Job::Failed(err) = &state.parallel {
        ui.label(RichText::new(format!("Second witness unavailable: {err}")).color(p.danger));
    }
}

fn scroll_window(
    ui: &mut Ui,
    state: &State,
    blocks: &[BlockView<'_>],
    style: VerseStyle,
    column: f32,
    actions: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    let mut mem = load_mem(&ctx);
    let parallel_on = state.settings.parallel;
    let keys: Vec<Key> = blocks.iter().map(BlockView::key).collect();
    let tags: Vec<Tag> = blocks.iter().map(|b| b.tag(parallel_on)).collect();

    // A layout change drops stale measurements and re-anchors the top verse.
    let sig = Sig {
        parallel: parallel_on,
        parallel_ready: matches!(state.parallel, Job::Ready(_)),
        font_bits: style.font_size.to_bits(),
        numbers: style.show_number,
        width: ui.available_width().round() as i32,
        version: state.passage.version.clone(),
        dark: ui.visuals().dark_mode,
    };
    if mem.sig.as_ref() != Some(&sig) {
        if mem.sig.is_some() && mem.pending.is_none() {
            mem.pending = mem.top.as_ref().map(|t| ScrollAnchor {
                book: t.book.clone(),
                chapter: t.chapter,
                verse: Some(t.verse),
            });
        }
        mem.measured.clear();
        mem.sig = Some(sig);
    }
    if state.reader.anchor_seq != mem.seen_seq {
        mem.seen_seq = state.reader.anchor_seq;
        mem.pending = state.reader.anchor.clone();
        mem.moved = false;
    }

    let mut pass = Pass {
        state,
        style,
        column,
        clip_top: 0.0,
        actions,
        dry: false,
        top: None,
        pending: mem.pending.take(),
        applied: false,
    };

    // Keep the view still when blocks above it appear, vanish or change height.
    let mut offset_override = None;
    if mem.keys != keys || mem.tags != tags {
        offset_override = Some(plan_offset(ui, &mut mem, &mut pass, blocks, &keys, &tags));
    }

    let mut area = ScrollArea::vertical()
        .id_salt("metanoia.reader.scroll")
        // Jumps (anchors, prepend compensation) must land at once, not glide.
        .animated(false)
        .auto_shrink([false, false]);
    if let Some(offset) = offset_override {
        area = area.vertical_scroll_offset(offset);
    }
    // Block heights from last frame still hold: same chapters, same load states, same layout.
    let steady = offset_override.is_none() && mem.keys == keys && mem.heights.len() == keys.len();
    let mut rects: Vec<Rect> = Vec::with_capacity(blocks.len());
    let mut natural_h = 0.0;
    // A jump beyond last frame's content (a chapter prepended above a short tail) must not
    // spring back: without rubber-banding egui clamps the offset after laying the content out.
    ui.spacing_mut().scroll.kinetic.rubber_band = false;
    let out = area.show(ui, |ui| {
        pass.clip_top = ui.clip_rect().min.y;
        for (i, block) in blocks.iter().enumerate() {
            let known = steady
                .then(|| mem.heights.get(i).copied())
                .flatten()
                .filter(|_| pass.pending.is_none() && !block.current);
            match known {
                Some(h) if far_from_view(ui, h) => {
                    // Off screen and its height is known: reserve the space, skip the layout.
                    let width = ui.available_width();
                    let (_, rect) = ui.allocate_space(egui::vec2(width, h));
                    rects.push(rect);
                }
                _ => rects.push(draw_block(ui, &mut pass, block)),
            }
        }
        natural_h = ui.min_rect().height();
        // Content shorter than offset + view would clamp the offset and move what the reader
        // sees (a prepended chapter above a short tail). Blank space below keeps it in place.
        let pad = (mem.offset + mem.view_h - mem.natural_h).max(0.0);
        if pad > 0.0 && mem.view_h > 0.0 {
            ui.add_space(pad);
        }
        // A request whose chapter never shows up must not linger and block focus changes.
        if let Some(a) = &pass.pending {
            let known = blocks.iter().any(|b| matches_block(a, b.passage));
            let loading = blocks.iter().any(|b| matches!(b.verses, Job::Loading));
            if !known && !loading {
                pass.pending = None;
            }
        }
    });

    let viewport = out.inner_rect;
    let offset = out.state.clamped_offset().y;
    let view_h = viewport.height();
    let content_h = out.content_size.y;
    let moved_up = offset < mem.offset - 0.5;
    let (wheel, wheel_up) = ui.input(|i| {
        (
            i.smooth_scroll_delta.y != 0.0,
            i.smooth_scroll_delta.y > 0.0,
        )
    });

    // Per-block drawn heights and the block holding the top of the view, for the next frame.
    mem.heights = rects.iter().map(|r| r.height()).collect();
    mem.view_key = rects
        .iter()
        .position(|r| r.max.y > viewport.min.y)
        .map(|i| keys[i].clone());
    mem.keys = keys.clone();
    mem.tags = tags;
    if wheel || (offset_override.is_none() && !pass.applied && (offset - mem.offset).abs() > 0.5) {
        mem.moved = true;
    }
    mem.offset = offset;
    mem.view_h = view_h;
    mem.content_h = content_h;
    mem.natural_h = natural_h;
    if !pass.applied {
        if let Some(top) = pass.top.take() {
            mem.top = Some(top);
        }
    }
    mem.pending = pass.pending.take();

    // Neighbouring chapters on demand.
    let current_ready = matches!(state.chapter, Job::Ready(_));
    let edge = (view_h * EDGE_FRACTION).max(200.0);
    if current_ready {
        let settled =
            |b: Option<&BlockView<'_>>| b.is_some_and(|b| !matches!(b.verses, Job::Loading));
        if let (Some(last), true) = (keys.last(), settled(blocks.last())) {
            // Until the reader scrolls, one chapter ahead is enough.
            let wanted = mem.moved || state.reader.after.is_empty();
            if wanted
                && content_h - (offset + view_h) < edge
                && mem.last_forward.as_ref() != Some(last)
            {
                mem.last_forward = Some(last.clone());
                pass.actions.push(Action::ExtendWindow { forward: true });
            }
        }
        if let (Some(first), true) = (keys.first(), settled(blocks.first())) {
            // Scrolling up toward the top is the intent that earns a previous chapter.
            if offset < edge && (moved_up || wheel_up) && mem.last_back.as_ref() != Some(first) {
                mem.last_back = Some(first.clone());
                pass.actions.push(Action::ExtendWindow { forward: false });
            }
        }
    }

    // The chapter mostly in view becomes the focused one, after a short debounce.
    if mem.moved && mem.pending.is_none() && !pass.applied {
        focus_follows_view(
            &ctx,
            state,
            blocks,
            &keys,
            &rects,
            viewport,
            &mut mem,
            pass.actions,
        );
    }
    store_mem(&ctx, mem);
}

/// Blocks more than this far outside the visible area are not laid out (their height is known).
const CULL_MARGIN: f32 = 800.0;

/// True when a block of height `h` starting at the cursor lies wholly beyond `CULL_MARGIN`
/// of the visible area.
fn far_from_view(ui: &Ui, h: f32) -> bool {
    let top = ui.cursor().min.y;
    let clip = ui.clip_rect();
    top + h < clip.min.y - CULL_MARGIN || top > clip.max.y + CULL_MARGIN
}

/// Dispatches `FocusChapter` once the chapter with the most visible height has been stable
/// for `FOCUS_DEBOUNCE`.
#[allow(clippy::too_many_arguments)]
fn focus_follows_view(
    ctx: &egui::Context,
    state: &State,
    blocks: &[BlockView<'_>],
    keys: &[Key],
    rects: &[Rect],
    viewport: Rect,
    mem: &mut Mem,
    actions: &mut Vec<Action>,
) {
    let visible = |r: &Rect| (r.max.y.min(viewport.max.y) - r.min.y.max(viewport.min.y)).max(0.0);
    let Some((best, best_h)) = rects
        .iter()
        .enumerate()
        .map(|(i, r)| (i, visible(r)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
    else {
        return;
    };
    let focused = (state.passage.book.clone(), state.passage.chapter);
    if best_h <= 0.0 || keys[best] == focused || blocks[best].current {
        mem.candidate = None;
        return;
    }
    let now = ctx.input(|i| i.time);
    match &mem.candidate {
        Some((key, since)) if *key == keys[best] => {
            if now - since >= FOCUS_DEBOUNCE {
                mem.candidate = None;
                actions.push(Action::FocusChapter {
                    passage: blocks[best].passage.clone(),
                });
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                    FOCUS_DEBOUNCE - (now - since),
                ));
            }
        }
        _ => {
            mem.candidate = Some((keys[best].clone(), now));
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(FOCUS_DEBOUNCE));
        }
    }
}

fn matches_block(anchor: &ScrollAnchor, passage: &Passage) -> bool {
    anchor.book == passage.book && anchor.chapter == passage.chapter
}

/// Scroll offset that keeps the content at the top of the view where it was, after the blocks
/// above it changed. Heights of blocks seen last frame are reused; new ones are measured off
/// screen. A navigation that shares no block with the old window starts at the top.
fn plan_offset(
    ui: &mut Ui,
    mem: &mut Mem,
    pass: &mut Pass<'_>,
    blocks: &[BlockView<'_>],
    keys: &[Key],
    tags: &[Tag],
) -> f32 {
    let valid = mem.heights.len() == mem.keys.len() && mem.tags.len() == mem.keys.len();
    let anchor = valid
        .then(|| {
            mem.view_key
                .clone()
                .filter(|k| keys.contains(k))
                .or_else(|| mem.keys.iter().find(|k| keys.contains(k)).cloned())
        })
        .flatten();
    let Some(anchor) = anchor else {
        return 0.0;
    };
    let (Some(old_i), Some(new_i)) = (
        mem.keys.iter().position(|k| *k == anchor),
        keys.iter().position(|k| *k == anchor),
    ) else {
        return 0.0;
    };
    let gap = ui.spacing().item_spacing.y;
    let old_top: f32 = mem.heights[..old_i].iter().map(|h| h + gap).sum();
    let mut new_top = 0.0;
    for j in 0..new_i {
        let known = mem
            .keys
            .iter()
            .position(|k| *k == keys[j])
            .filter(|&i| mem.tags[i] == tags[j])
            .map(|i| mem.heights[i]);
        let height = match known {
            Some(h) => h,
            None => measure(ui, mem, pass, &blocks[j], &keys[j], tags[j]),
        };
        new_top += height + gap;
    }
    (mem.offset + new_top - old_top).max(0.0)
}

/// Height `block` takes when drawn, from the cache or by laying it out invisibly.
fn measure(
    ui: &mut Ui,
    mem: &mut Mem,
    pass: &mut Pass<'_>,
    block: &BlockView<'_>,
    key: &Key,
    tag: Tag,
) -> f32 {
    if let Some(h) = mem.measured.get(&(key.clone(), tag)) {
        return *h;
    }
    let rect = Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 100_000.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("metanoia.reader.measure")
            .max_rect(rect)
            .invisible(),
    );
    let mut scratch = Vec::new();
    let mut dry = Pass {
        state: pass.state,
        style: pass.style,
        column: pass.column,
        clip_top: 0.0,
        actions: &mut scratch,
        dry: true,
        top: None,
        pending: None,
        applied: false,
    };
    let height = draw_block(&mut child, &mut dry, block).height();
    mem.measured.insert((key.clone(), tag), height);
    height
}

/// Draws one chapter and returns the rectangle it took.
fn draw_block(ui: &mut Ui, pass: &mut Pass<'_>, block: &BlockView<'_>) -> Rect {
    let parallel = pass.state.settings.parallel;
    let id = (
        "metanoia.reader.block",
        block.passage.book.as_str(),
        block.passage.chapter,
    );
    let inner = ui.push_id(id, |ui| {
        let column = pass.column;
        let mut body = |ui: &mut Ui| block_body(ui, pass, block);
        if parallel {
            body(ui);
        } else {
            centred_column(ui, column, body);
        }
    });
    inner.response.rect
}

fn block_body(ui: &mut Ui, pass: &mut Pass<'_>, block: &BlockView<'_>) {
    block_heading(ui, pass, block);
    match block.verses {
        Job::Ready(verses) if verses.is_empty() => {
            empty_witness_notice(ui, pass, block);
        }
        Job::Ready(verses) => {
            let right: std::collections::BTreeMap<u16, &str> = match block.parallel {
                Job::Ready(v) if pass.state.settings.parallel => {
                    v.iter().map(|v| (v.number, v.text.as_str())).collect()
                }
                _ => Default::default(),
            };
            for verse in verses {
                if pass.state.settings.parallel {
                    parallel_row(ui, pass, block, verse, &right);
                } else {
                    let rect = verse_cell(ui, pass, block, verse);
                    after_row(ui, pass, block, verse.number, rect);
                }
                ui.add_space(space::XS);
            }
        }
        Job::Idle | Job::Loading => {
            ui.horizontal(|ui| {
                // Only the focused chapter animates; a neighbour's placeholder must not keep
                // the UI repainting.
                if block.current {
                    ui.spinner();
                }
                ui.label("Loading chapter...");
            });
        }
        Job::Failed(err) => {
            let p = current_palette(ui.ctx());
            ui.label(RichText::new(format!("No text for this chapter: {err}")).color(p.danger));
        }
    }
    // A request for a chapter top (or a verse the chapter lacks) lands on the chapter itself.
    if !pass.dry && !matches!(block.verses, Job::Loading | Job::Idle) {
        let hit = pass
            .pending
            .as_ref()
            .is_some_and(|a| matches_block(a, block.passage));
        if hit {
            let rect = ui.min_rect();
            scroll_to(ui, rect);
            pass.pending = None;
            pass.applied = true;
        }
    }
}

/// Empty state shown when the primary witness lacks the current book/chapter.
fn empty_witness_notice(ui: &mut Ui, pass: &Pass<'_>, block: &BlockView<'_>) {
    let p = current_palette(ui.ctx());
    let name = crate::format::witness_short(&block.passage.version);
    let msg = format!("Not in {name}");
    let show_notice = |ui: &mut Ui| {
        ui.add_space(space::MD);
        let label = ui.label(
            RichText::new(&msg)
                .size(pass.style.font_size)
                .color(p.fg_muted),
        );
        if !pass.dry {
            super::set_label(&label, Role::Label, &msg);
            record(&label, Role::Label, &msg, None);
        }
        ui.add_space(space::XS);
        ui.label(
            RichText::new("Switch witnesses in the top bar to read this book.")
                .size(size::SM)
                .color(p.fg_muted),
        );
        ui.add_space(space::MD);
    };
    if pass.state.settings.parallel {
        ui.columns(2, |cols| {
            show_notice(&mut cols[0]);
            if let Job::Ready(right_verses) = block.parallel {
                for v in right_verses {
                    cols[1].label(
                        RichText::new(&v.text)
                            .size(pass.style.font_size)
                            .color(p.fg_primary),
                    );
                    cols[1].add_space(space::XS);
                }
            }
        });
    } else {
        show_notice(ui);
    }
}

/// Subtle chapter heading: small caps-style name and a hairline.
fn block_heading(ui: &mut Ui, pass: &mut Pass<'_>, block: &BlockView<'_>) {
    let p = current_palette(ui.ctx());
    let name = book_display_name(&block.passage.book);
    ui.add_space(space::SM);
    let response = ui
        .horizontal(|ui| {
            if pass.style.show_number {
                ui.add_space(NUMBER_INDENT);
            }
            ui.label(
                RichText::new(format!("{} {}", name.to_uppercase(), block.passage.chapter))
                    .size(size::XS)
                    .color(p.fg_muted),
            )
        })
        .inner;
    let line_y = response.rect.bottom() + 2.0;
    let x0 = ui.min_rect().left();
    let x1 = ui.min_rect().right();
    if !pass.dry {
        ui.painter()
            .hline(x0..=x1, line_y, egui::Stroke::new(1.0, p.glass_edge));
        let label = format!("Chapter start: {name} {}", block.passage.chapter);
        metanoia_ui::set_label(&response, Role::Heading, &label);
        record(&response, Role::Heading, &label, None);
    }
    ui.add_space(space::XS);
}

/// One verse row in the single-witness layout: full actions in the focused chapter, a plain
/// read-only row in the others. Returns the row's rectangle.
fn verse_cell(ui: &mut Ui, pass: &mut Pass<'_>, block: &BlockView<'_>, verse: &Verse) -> Rect {
    if block.current {
        focused_row(ui, pass, verse)
    } else {
        plain_row(ui, pass, block, verse)
    }
}

/// Two witnesses side by side, aligned by canonical verse number. The left pane is the primary
/// witness; the right pane is read-only text of the parallel witness.
fn parallel_row(
    ui: &mut Ui,
    pass: &mut Pass<'_>,
    block: &BlockView<'_>,
    verse: &Verse,
    right: &std::collections::BTreeMap<u16, &str>,
) {
    let p = current_palette(ui.ctx());
    let font_size = pass.style.font_size;
    let mut left_rect = Rect::NOTHING;
    ui.columns(2, |cols| {
        left_rect = verse_cell(&mut cols[0], pass, block, verse);
        if right.is_empty() && matches!(block.parallel, Job::Ready(_)) {
            // The second witness lacks this book: a calm note on the first row only.
            let first = matches!(block.verses, Job::Ready(v) if v.first().is_some_and(|f| f.number == verse.number));
            if first {
                let name = crate::format::witness_short(&pass.state.settings.parallel_witness);
                let label = cols[1]
                    .label(RichText::new(format!("Not in {name}")).size(font_size).color(p.fg_muted));
                if !pass.dry {
                    super::set_label(&label, Role::Label, "Parallel witness missing");
                }
            }
        } else if let Some(text) = right.get(&verse.number) {
            let label = cols[1].label(RichText::new(*text).size(font_size).color(p.fg_primary));
            if !pass.dry {
                let name = if block.current {
                    format!("Parallel verse {}", verse.number)
                } else {
                    format!(
                        "Parallel {} {}:{}",
                        block.passage.book, block.passage.chapter, verse.number
                    )
                };
                super::set_label(&label, Role::ListItem, &name);
            }
        }
    });
    after_row(ui, pass, block, verse.number, left_rect);
}

/// Top-of-view tracking and anchor scrolling for a drawn row.
fn after_row(ui: &Ui, pass: &mut Pass<'_>, block: &BlockView<'_>, n: u16, rect: Rect) {
    if pass.dry {
        return;
    }
    if pass.top.is_none() && rect.max.y > pass.clip_top + 1.0 {
        pass.top = Some(TopVerse {
            book: block.passage.book.clone(),
            chapter: block.passage.chapter,
            verse: n,
        });
    }
    let hit = pass.pending.as_ref().is_some_and(|a| {
        matches_block(a, block.passage)
            && a.verse == Some(n)
            // A selected verse is centred by `follow_selection` instead.
            && !(block.current && pass.state.selection.contains(&n))
    });
    if hit {
        scroll_to(ui, rect);
        pass.pending = None;
        pass.applied = true;
    }
}

/// Scrolls `rect` to the top of the view at once.
fn scroll_to(ui: &Ui, rect: Rect) {
    ui.scroll_to_rect_animation(rect, Some(Align::Min), ScrollAnimation::none());
}

/// Scrolls the reader to a verse once it becomes the selection, so J/K and Home/End keep
/// the selected verse on screen. Scrolls again after the verse is deselected and reselected.
fn follow_selection(ui: &Ui, row: &Response, number: u16, selected: bool) {
    let id = Id::unique("metanoia.reader.followed_verse");
    let followed: Option<u16> = ui.data(|d| d.get_temp(id));
    if selected && followed != Some(number) {
        row.scroll_to_me(Some(Align::Center));
        ui.data_mut(|d| d.insert_temp(id, number));
    } else if !selected && followed == Some(number) {
        ui.data_mut(|d| d.remove::<u16>(id));
    }
}

/// Runs `add` in a column `width` points wide, centred in the available width (or full width when
/// the window is narrower).
fn centred_column(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let avail = ui.available_width();
    let col = width.min(avail);
    let pad = ((avail - col) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(col);
            add(ui);
        });
    });
}

/// A read-only verse row for the chapters around the focused one. It has the same geometry as
/// `verse_row_styled` (number column, text column, an empty actions column), so a chapter does
/// not change height when focus moves to it. Clicking opens the verse.
fn plain_row(ui: &mut Ui, pass: &mut Pass<'_>, block: &BlockView<'_>, verse: &Verse) -> Rect {
    let style = pass.style;
    let p = current_palette(ui.ctx());
    let number_w = if style.show_number {
        NUMBER_INDENT
    } else {
        0.0
    };
    let actions_w =
        verse_column_width(&style) - scripture_measure(style.font_size) - number_w - space::MD;
    let scope = ui.scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
        ui.horizontal_top(|ui| {
            if style.show_number {
                ui.allocate_ui_with_layout(
                    egui::vec2(number_w, 0.0),
                    Layout::top_down(Align::RIGHT),
                    |ui| {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(verse.number.to_string())
                                .size(size::XS - 1.0)
                                .raised()
                                .color(p.fg_muted),
                        );
                    },
                );
            }
            let text_w = (ui.available_width() - actions_w - number_w - space::MD)
                .min(scripture_measure(style.font_size))
                .max(120.0);
            ui.allocate_ui_with_layout(
                egui::vec2(text_w, 0.0),
                Layout::top_down(Align::LEFT),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&verse.text)
                                .font(egui::FontId::new(
                                    style.font_size,
                                    fonts::scripture_family(),
                                ))
                                .color(p.fg_scripture),
                        )
                        .wrap(),
                    );
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(actions_w, 0.0),
                Layout::left_to_right(Align::Min),
                |ui| {
                    ui.allocate_exact_size(egui::vec2(actions_w, ACTION_SIZE), Sense::hover());
                },
            );
        });
    });
    let row = scope.response;
    if !pass.dry {
        let label = format!(
            "{} {}:{}",
            block.passage.book, block.passage.chapter, verse.number
        );
        metanoia_ui::set_value(&row, Role::ListItem, &label, &verse.text);
        record(&row, Role::ListItem, &label, Some(&verse.text));
        if row.clicked() {
            let passage = Passage::new(
                &block.passage.version,
                &block.passage.book,
                block.passage.chapter,
                Some(verse.number),
            );
            pass.actions.push(Action::OpenVerse {
                passage,
                verse: verse.number,
            });
        }
    }
    row.rect
}

/// Scrolls the reader to the verse currently being spoken so narration stays in view.
fn follow_narration(ui: &Ui, row: &Response, number: u16, speaking: bool) {
    let id = Id::unique("metanoia.reader.followed_tts_verse");
    let followed: Option<u16> = ui.data(|d| d.get_temp(id));
    if speaking && followed != Some(number) {
        row.scroll_to_me(Some(Align::Center));
        ui.data_mut(|d| d.insert_temp(id, number));
    } else if !speaking && followed == Some(number) {
        ui.data_mut(|d| d.remove::<u16>(id));
    }
}

/// A verse row of the focused chapter, with its hover actions. Returns the row's rectangle.
fn focused_row(ui: &mut Ui, pass: &mut Pass<'_>, verse: &Verse) -> Rect {
    let state = pass.state;
    let n = verse.number;
    let selected = state.selection.contains(&n);
    let speaking = state.tts.status != TtsStatus::Idle && state.tts.current_verse == Some(n);
    let p = current_palette(ui.ctx());
    let user_highlight = state
        .annotations
        .highlights
        .get(&n)
        .and_then(|c| highlight_color(c));
    let highlight = if speaking {
        user_highlight.or(Some(p.selection))
    } else {
        user_highlight
    };
    let has_note = state
        .annotations
        .notes
        .get(&n)
        .is_some_and(|notes| !notes.is_empty());
    let bookmarked = state.annotations.bookmarks.contains_key(&n);
    let r = verse_row_styled(
        ui,
        &pass.style,
        n,
        &verse.text,
        selected || speaking,
        highlight,
        has_note,
        bookmarked,
    );
    if speaking && !pass.dry {
        let bar = Rect::from_min_size(
            r.row.rect.left_top() + egui::vec2(0.0, 2.0),
            egui::vec2(3.0, (r.row.rect.height() - 4.0).max(4.0)),
        );
        ui.painter().rect_filled(bar, 1.5, p.accent);
    }
    if pass.dry {
        return r.row.rect;
    }
    record_verse(&r, n, &verse.text);
    follow_selection(ui, &r.row, n, selected);
    follow_narration(ui, &r.row, n, narration_follows(state, n));
    let actions = &mut *pass.actions;
    if r.row.clicked() {
        actions.push(Action::SelectVerse { number: n });
    }
    let hover_command = [
        (r.highlight.clicked(), VerseCommand::Highlight),
        (r.note.clicked(), VerseCommand::Note),
        (r.bookmark.clicked(), VerseCommand::Bookmark),
        (r.copy.clicked(), VerseCommand::Copy),
        (r.study.clicked(), VerseCommand::Study),
    ]
    .into_iter()
    .find_map(|(clicked, cmd)| clicked.then_some(cmd));
    // Right-click menu: the same commands plus "Copy text only" (founder report 2026-11-29).
    let mut menu_command = None;
    r.row.context_menu(|ui| {
        let mut item = |ui: &mut Ui, text: &str, label: &str, cmd: VerseCommand| {
            let response = ui.button(text);
            super::set_label(&response, Role::Button, label);
            if response.clicked() {
                menu_command = Some(cmd);
                ui.close();
            }
        };
        item(
            ui,
            "Play this verse",
            "Play this verse",
            VerseCommand::PlayVerse,
        );
        item(
            ui,
            "Play from here",
            "Play from here",
            VerseCommand::PlayFrom,
        );
        ui.separator();
        item(ui, "Copy", "Copy verse with reference", VerseCommand::Copy);
        item(
            ui,
            "Copy text only",
            "Copy verse text only",
            VerseCommand::CopyTextOnly,
        );
        ui.separator();
        let highlight = if user_highlight.is_some() {
            "Remove highlight"
        } else {
            "Highlight"
        };
        item(
            ui,
            highlight,
            "Highlight from menu",
            VerseCommand::Highlight,
        );
        item(ui, "Add note", "Add note from menu", VerseCommand::Note);
        let bookmark = if bookmarked {
            "Remove bookmark"
        } else {
            "Bookmark"
        };
        item(ui, bookmark, "Bookmark from menu", VerseCommand::Bookmark);
        item(ui, "Study", "Study from menu", VerseCommand::Study);
    });
    if let Some(cmd) = hover_command.or(menu_command) {
        run_verse_command(ui, state, verse, user_highlight.is_some(), cmd, actions);
    }
    r.row.rect
}

/// What a verse's hover buttons and right-click menu can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerseCommand {
    Highlight,
    Note,
    Bookmark,
    /// Every selected verse with its reference (the verse itself if it isn't selected).
    Copy,
    /// Just this verse's text, no reference.
    CopyTextOnly,
    /// Narrate only this verse.
    PlayVerse,
    /// Narrate from this verse to the end of the chapter.
    PlayFrom,
    Study,
}

fn run_verse_command(
    ui: &Ui,
    state: &State,
    verse: &Verse,
    highlighted: bool,
    cmd: VerseCommand,
    actions: &mut Vec<Action>,
) {
    let n = verse.number;
    match cmd {
        VerseCommand::Highlight => {
            select_only(state, n, actions);
            let color = (!highlighted).then(|| "gold".to_string());
            actions.push(Action::HighlightVerse { color });
        }
        VerseCommand::Note => {
            select_only(state, n, actions);
            if !state.inspector_open {
                actions.push(Action::ToggleInspector);
            }
            ui.ctx().memory_mut(|m| m.request_focus(note_editor_id()));
        }
        VerseCommand::Bookmark => {
            select_only(state, n, actions);
            actions.push(Action::ToggleBookmark);
        }
        VerseCommand::Copy => {
            // Keep a multi-verse selection that includes this verse; otherwise copy just this one.
            if !state.selection.contains(&n) {
                select_only(state, n, actions);
            }
            actions.push(Action::CopyVerse);
        }
        VerseCommand::CopyTextOnly => ui.ctx().copy_text(verse.text.clone()),
        VerseCommand::PlayVerse => actions.push(Action::TtsSpeakVerse { number: n }),
        VerseCommand::PlayFrom => actions.push(Action::TtsPlayFrom { verse: n }),
        VerseCommand::Study => {
            if !state.inspector_open {
                actions.push(Action::ToggleInspector);
            }
            select_only(state, n, actions);
        }
    }
}

/// Whether the reader should scroll to verse `n` for narration: only the verse being spoken,
/// and only while the "auto-scroll during narration" setting is on.
pub fn narration_follows(state: &State, n: u16) -> bool {
    state.settings.auto_scroll_during_tts
        && state.tts.status != TtsStatus::Idle
        && state.tts.current_verse == Some(n)
}

#[cfg(test)]
mod narration_follow_tests {
    use super::narration_follows;
    use metanoia_state::{State, TtsStatus};

    fn speaking(verse: u16, auto_scroll: bool) -> State {
        let mut s = State::default();
        s.tts.status = TtsStatus::Playing;
        s.tts.current_verse = Some(verse);
        s.settings.auto_scroll_during_tts = auto_scroll;
        s
    }

    #[test]
    fn narration_follows_only_the_spoken_verse_when_auto_scroll_is_on() {
        let s = speaking(4, true);
        assert!(narration_follows(&s, 4));
        assert!(!narration_follows(&s, 5));
    }

    #[test]
    fn narration_does_not_scroll_when_auto_scroll_is_off() {
        assert!(!narration_follows(&speaking(4, false), 4));
    }

    #[test]
    fn idle_narration_never_follows() {
        let mut s = speaking(4, true);
        s.tts.status = TtsStatus::Idle;
        assert!(!narration_follows(&s, 4));
    }
}
