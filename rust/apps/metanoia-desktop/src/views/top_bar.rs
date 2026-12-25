//! Top glass bar: passage picker, version, search field and narration controls.

use egui::{ComboBox, DragValue, Frame, Key, Panel, Rangef, RichText, Role, TextEdit, Ui};
use metanoia_core::reference::suggest_books;
use metanoia_db::corpus::{ENGLISH_BIBLE, GREEK_BIBLE};
use metanoia_state::{Action, Passage, SettingsPatch, State, Tab, TtsStatus};
use metanoia_ui::tokens::{radius, size, space};
use metanoia_ui::{glass_button, glass_panel_at, icon_button, icon_toggle, Depth, Icon};

use crate::catalog::Catalog;
use crate::format::{book_display_name, chapter_of_label, clamp_chapter};
use crate::glass::GlassPanels;
use crate::navigation;

use super::set_label;

/// Slim banner above the top bar while a newer release is known and not dismissed.
pub fn update_banner(ui: &mut Ui, state: &State, actions: &mut Vec<Action>) {
    let Some(notice) = &state.update_notice else {
        return;
    };
    Panel::top("update_banner")
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Metanoia {} is available.", notice.tag));
                let open = ui.button("Open release");
                set_label(&open, Role::Button, "Open release");
                if open.clicked() {
                    crate::integrations::open_url(&notice.url);
                }
                let dismiss = ui.button("Dismiss");
                set_label(&dismiss, Role::Button, "Dismiss");
                if dismiss.clicked() {
                    actions.push(Action::DismissUpdate);
                }
            });
        });
}

/// Id of the search field, so the Cmd+K shortcut can focus it.
pub fn search_id() -> egui::Id {
    egui::Id::unique("metanoia.search_field")
}

/// Id of the "Go to" quick-jump field, so Cmd/Ctrl+L and "/" can focus it.
pub fn go_to_id() -> egui::Id {
    egui::Id::unique("metanoia.go_to")
}

fn go_to_text_id() -> egui::Id {
    egui::Id::unique("metanoia.go_to.text")
}

fn books_open_id() -> egui::Id {
    egui::Id::unique("metanoia.books.open")
}

fn books_book_id() -> egui::Id {
    egui::Id::unique("metanoia.books.book")
}

/// Whether the Books popover is open.
pub fn books_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(books_open_id()))
        .unwrap_or(false)
}

/// Closes the Books popover and forgets the book it was showing.
pub fn close_books(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.insert_temp(books_open_id(), false);
        d.remove::<String>(books_book_id());
    });
}

/// How much of the top bar fits. Controls drop in priority order as the window narrows:
/// button labels become icons, combos and fields shrink, and the search box collapses to an
/// icon that opens it on demand. Nothing may overflow at 900 px.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Density {
    /// Labelled buttons and wide fields.
    Full,
    /// Icon-only buttons, narrower combos and fields.
    Compact,
    /// As compact, with the search box collapsed to an icon and the smallest fields.
    Tight,
    /// Very narrow windows (down to 480 px): keep core navigation + inspector in bounds.
    Micro,
}

impl Density {
    /// Bar width (px) from which labelled buttons fit.
    pub const FULL_FROM: f32 = 1700.0;
    /// Bar width (px) from which the search box stays inline.
    pub const COMPACT_FROM: f32 = 1180.0;
    /// Bar width (px) below which secondary controls hide to avoid overflow at 480 px.
    pub const TIGHT_FROM: f32 = 700.0;

    pub fn for_width(width: f32) -> Self {
        if width >= Self::FULL_FROM {
            Self::Full
        } else if width >= Self::COMPACT_FROM {
            Self::Compact
        } else if width >= Self::TIGHT_FROM {
            Self::Tight
        } else {
            Self::Micro
        }
    }

    fn labels(self) -> bool {
        self == Self::Full
    }

    /// Widths of the book combo, witness combo, second-witness combo and Go-to field.
    fn widths(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Full => (170.0, 190.0, 150.0, 124.0),
            Self::Compact => (130.0, 130.0, 110.0, 110.0),
            Self::Tight => (100.0, 100.0, 90.0, 80.0),
            Self::Micro => (76.0, 76.0, 64.0, 60.0),
        }
    }
}

/// `text` cut with an ellipsis so it fits a combo `width` px wide (about 7 px per character,
/// less 24 px for the arrow and padding). The combo would otherwise grow to its text.
fn clip(text: &str, width: f32) -> String {
    let max = (((width - 24.0) / 7.0).floor() as usize).max(4);
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max - 1).collect();
    format!("{}…", head.trim_end())
}

/// A button that shows its label at full density and only its icon otherwise.
fn bar_button(
    ui: &mut Ui,
    density: Density,
    icon: Icon,
    text: &str,
    label: &str,
    selected: bool,
) -> egui::Response {
    let response = if density.labels() {
        glass_button(ui, Some(icon), text, label, selected)
    } else {
        icon_toggle(ui, icon, label, selected)
    };
    set_label(&response, Role::Button, label);
    response
}

/// Room left of the header for the macOS traffic lights: the window uses a full-size content
/// view with no system title bar (founder ask 2026-11-29: "clean up ... nicer smoother").
///
/// The lights are pinned `TRAFFIC_LIGHTS_LEFT` from the window edge and centred on the header
/// pill (see [`show`]'s return value); the inset clears their ~56 px run plus a gap.
pub const TRAFFIC_LIGHTS_INSET: f32 = if cfg!(target_os = "macos") { 80.0 } else { 0.0 };

/// Distance from the window's left edge to the close button (egui points).
pub const TRAFFIC_LIGHTS_LEFT: f32 = 14.0;

pub fn show(
    ui: &mut Ui,
    state: &State,
    catalog: &Catalog,
    sink: &mut GlassPanels<'_>,
    actions: &mut Vec<Action>,
) -> Rangef {
    let mut pill_y = Rangef::new(0.0, 0.0);
    Panel::top("top_bar")
        .exact_size(80.0)
        .frame(Frame::NONE)
        .show_separator_line(false)
        .show(ui, |ui| {
            let full = ui.max_rect();
            // The whole header strip drags the window (double-click zooms), like a title bar.
            // Added first, so the controls drawn on top of it keep their own clicks.
            let drag = ui.interact(
                full,
                egui::Id::unique("metanoia.titlebar_drag"),
                egui::Sense::click_and_drag(),
            );
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            let mut rect = full.shrink(space::SM);
            rect.min.x += TRAFFIC_LIGHTS_INSET;
            pill_y = rect.y_range();
            glass_panel_at(ui, sink, rect, radius::PANEL, Depth::Z2, |ui| {
                let density = Density::for_width(rect.width());
                ui.horizontal_centered(|ui| {
                    passage_picker(ui, density, state, catalog, actions);
                    if density != Density::Micro {
                        quick_jump(ui, density, state, actions);
                        books_button(ui, density);
                    }
                    // Cmd/Ctrl+K also requests the compact popup. An inline field already
                    // handles that focus request, so don't reopen a popup on later tabs.
                    if state.active_tab == Tab::Search
                        || matches!(density, Density::Full | Density::Compact)
                    {
                        ui.data_mut(|d| d.remove::<bool>(search_open_id()));
                    }
                    if state.active_tab != Tab::Search {
                        search_field(ui, density, state, actions);
                    }
                    narration(ui, density, state, actions);
                });
            });
        });
    pill_y
}

fn passage_picker(
    ui: &mut Ui,
    density: Density,
    state: &State,
    catalog: &Catalog,
    actions: &mut Vec<Action>,
) {
    let passage = &state.passage;

    let book_combo = ComboBox::from_id_salt("book")
        .selected_text(clip(&book_display_name(&passage.book), density.widths().0))
        .width(density.widths().0)
        .truncate()
        .show_ui(ui, |ui| {
            for (section, books) in catalog.sections() {
                ui.label(RichText::new(section.label()).small().strong());
                for book in books {
                    let selected = book.work == passage.book;
                    if ui
                        .selectable_label(selected, book_display_name(&book.work))
                        .clicked()
                    {
                        actions.push(Action::Navigate {
                            passage: Passage::new(&passage.version, &book.work, 1, None),
                        });
                    }
                }
            }
        });
    set_label(&book_combo.response, Role::ComboBox, "Book");

    let count = catalog.chapter_count(&passage.book);
    let prev = icon_button(ui, Icon::ChevronLeft, "Previous chapter");
    set_label(&prev, Role::Button, "Previous chapter");
    if prev.clicked() {
        actions.push(Action::PrevChapter);
    }

    let mut chapter = passage.chapter;
    let max = count.unwrap_or(1).max(1);
    let drag = ui.add(DragValue::new(&mut chapter).range(1..=max).speed(0.1));
    set_label(&drag, Role::SpinButton, "Chapter");
    if drag.changed() {
        actions.push(Action::Navigate {
            passage: Passage::new(
                &passage.version,
                &passage.book,
                clamp_chapter(chapter, count),
                None,
            ),
        });
    }
    if !matches!(density, Density::Tight | Density::Micro) {
        ui.label(chapter_of_label(count));
    }

    let next = icon_button(ui, Icon::ChevronRight, "Next chapter");
    set_label(&next, Role::Button, "Next chapter");
    if next.clicked() {
        actions.push(Action::NextChapter);
    }

    // Micro (480 px) has to leave the traffic-light gutter free, so the witness combo yields.
    if density != Density::Micro {
        witness_picker(ui, density, state, catalog, actions);
        parallel_controls(ui, density, state, catalog, actions);
    }
}

/// Witness picker: the two continuous Bibles first, then every shipping witness grouped
/// by language. The last entry opens the source card of the current selection.
fn witness_picker(
    ui: &mut Ui,
    density: Density,
    state: &State,
    catalog: &Catalog,
    actions: &mut Vec<Action>,
) {
    let passage = &state.passage;
    let combo = ComboBox::from_id_salt("witness")
        .selected_text(clip(
            &catalog.witness_label(&passage.version),
            density.widths().1,
        ))
        .width(density.widths().1)
        .truncate()
        .show_ui(ui, |ui| {
            let mut choose = |ui: &mut Ui, id: &str, label: &str| {
                if ui.selectable_label(id == passage.version, label).clicked() {
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            primary_witness: Some(id.to_string()),
                            ..SettingsPatch::default()
                        },
                    });
                    // Keep the verse at the top of the view when the witness changes.
                    let target = match super::reader::top_verse(ui.ctx()) {
                        Some(t) => Passage::new(id, &t.book, t.chapter, Some(t.verse)),
                        None => Passage::new(id, &passage.book, passage.chapter, None),
                    };
                    actions.push(Action::Navigate { passage: target });
                }
            };
            ui.label(RichText::new("Continuous").small().strong());
            for id in [GREEK_BIBLE, ENGLISH_BIBLE] {
                choose(ui, id, &catalog.witness_label(id));
            }
            for (language, witnesses) in catalog.language_groups() {
                ui.label(RichText::new(language).small().strong());
                for w in witnesses {
                    choose(ui, &w.id, &w.name);
                }
            }
            ui.separator();
            if ui.button("Source card").clicked() {
                set_source_card(ui.ctx(), true);
            }
        });
    set_label(&combo.response, Role::ComboBox, "Witness");
}

/// The "Parallel" toggle and, while it is on, the second pane's witness.
fn parallel_controls(
    ui: &mut Ui,
    density: Density,
    state: &State,
    catalog: &Catalog,
    actions: &mut Vec<Action>,
) {
    let s = &state.settings;
    let toggle = bar_button(ui, density, Icon::Copy, "Parallel", "Parallel", s.parallel);
    if toggle.clicked() {
        actions.push(Action::UpdateSettings {
            patch: SettingsPatch {
                parallel: Some(!s.parallel),
                ..SettingsPatch::default()
            },
        });
    }
    if !s.parallel {
        return;
    }
    let combo = ComboBox::from_id_salt("second_witness")
        .selected_text(clip(
            &catalog.witness_label(&s.parallel_witness),
            density.widths().2,
        ))
        .width(density.widths().2)
        .truncate()
        .show_ui(ui, |ui| {
            let mut ids: Vec<(String, String)> = [GREEK_BIBLE, ENGLISH_BIBLE]
                .iter()
                .map(|id| ((*id).to_string(), catalog.witness_label(id)))
                .collect();
            ids.extend(
                catalog
                    .witnesses()
                    .iter()
                    .map(|w| (w.id.clone(), w.name.clone())),
            );
            for (id, label) in ids {
                if ui
                    .selectable_label(id == s.parallel_witness, label)
                    .clicked()
                {
                    actions.push(Action::UpdateSettings {
                        patch: SettingsPatch {
                            parallel_witness: Some(id),
                            ..SettingsPatch::default()
                        },
                    });
                }
            }
        });
    set_label(&combo.response, Role::ComboBox, "Second witness");
}

fn source_card_id() -> egui::Id {
    egui::Id::unique("metanoia.source_card_open")
}

fn set_source_card(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(source_card_id(), open));
}

/// Floating card with edition, license and attribution of the selected witness (for the
/// composites, of every witness they draw from). Opened from the witness picker.
pub fn source_card(ctx: &egui::Context, state: &State, catalog: &Catalog) {
    let mut open: bool = ctx.data(|d| d.get_temp(source_card_id())).unwrap_or(false);
    if !open {
        return;
    }
    let id = &state.passage.version;
    egui::Window::new("Source card")
        .open(&mut open)
        .collapsible(false)
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(catalog.witness_label(id)).strong());
            let shown = catalog.concrete_witnesses(id);
            if shown.is_empty() {
                ui.label("No source information for this witness.");
            }
            for w in shown {
                ui.separator();
                ui.label(RichText::new(&w.name).strong());
                ui.label(format!("Edition: {}", w.edition));
                ui.label(format!(
                    "Language: {} ({})",
                    crate::catalog::language_name(&w.language),
                    w.script
                ));
                ui.label(format!("License: {}", w.license));
                ui.label(format!("Attribution: {}", w.attribution));
                if !w.source_url.is_empty() {
                    ui.label(format!("Source: {}", w.source_url));
                }
            }
        });
    set_source_card(ctx, open);
}

/// The "Go to" box: parses a reference on Enter, and offers book suggestions while typing.
fn quick_jump(ui: &mut Ui, density: Density, state: &State, actions: &mut Vec<Action>) {
    let mut text: String = ui.data(|d| d.get_temp(go_to_text_id())).unwrap_or_default();
    let field = ui.add(
        TextEdit::singleline(&mut text)
            .id(go_to_id())
            .hint_text("e.g. Jn 3:16")
            .desired_width(density.widths().3),
    );
    set_label(&field, Role::TextInput, "Go to");
    let mut chosen = None;
    if field.has_focus() && !text.trim().is_empty() {
        chosen = suggestion_list(ui, state, &field, &text);
    }
    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        chosen = navigation::jump_actions(state, &text)
            .ok()
            .or_else(|| navigation::best_book_actions(state, &text));
    }
    if let Some(found) = chosen {
        actions.extend(found);
        text.clear();
    }
    ui.data_mut(|d| d.insert_temp(go_to_text_id(), text));
}

/// Book suggestions under the "Go to" field. Picking one goes to that book, keeping the
/// chapter and verse the user typed when there is one.
fn suggestion_list(
    ui: &mut Ui,
    state: &State,
    anchor: &egui::Response,
    text: &str,
) -> Option<Vec<Action>> {
    let rows = suggest_books(text, navigation::MAX_SUGGESTIONS);
    if rows.is_empty() {
        return None;
    }
    let mut chosen = None;
    egui::Area::new(go_to_id().with("suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor.rect.left_bottom())
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                for row in &rows {
                    let name = book_display_name(row.book);
                    let button = ui.button(&name);
                    set_label(&button, Role::Button, &format!("Go to {name}"));
                    if button.clicked() {
                        chosen =
                            navigation::jump_actions(state, &navigation::with_book(text, row.book))
                                .ok();
                    }
                }
            });
        });
    chosen
}

/// Opens the Books popover (section grid, then a chapter grid for the chosen book).
fn books_button(ui: &mut Ui, density: Density) {
    let open = books_open(ui.ctx());
    let button = bar_button(ui, density, Icon::Library, "Books", "Books", open);
    if button.clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(books_open_id(), !open));
    }
}

/// The Books sheet: a modal over the reader with every book in Orthodox section order,
/// filterable by name, then that book's chapter grid. Escape or a click outside closes it.
pub fn books_popover(
    ctx: &egui::Context,
    state: &State,
    catalog: &Catalog,
    actions: &mut Vec<Action>,
) {
    if !books_open(ctx) {
        return;
    }
    let p = metanoia_ui::theme::current_palette(ctx);
    let shown: Option<String> = ctx.data(|d| d.get_temp(books_book_id()));
    let filter_id = books_book_id().with("filter");
    let mut filter: String = ctx.data(|d| d.get_temp(filter_id)).unwrap_or_default();
    let mut close = false;
    let mut pick: Option<String> = None;
    let mut back = false;
    let mut go: Option<(String, u16)> = None;

    let screen = ctx.content_rect();
    let width = (screen.width() - 48.0).clamp(300.0, 680.0);
    let body_height = (screen.height() * 0.72 - 72.0).clamp(160.0, 560.0);
    let frame = Frame::new()
        .fill(p.card_top)
        .stroke(egui::Stroke::new(1.0, p.glass_edge))
        .corner_radius(radius::PANEL + 4.0)
        .inner_margin(egui::Margin::same(20))
        .shadow(egui::Shadow {
            offset: [0, 12],
            blur: 40,
            spread: 0,
            color: p.glass_shadow,
        });
    let modal = egui::Modal::new(books_open_id().with("modal"))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(110))
        .show(ctx, |ui| {
            ui.set_width(width);
            // Header: title (or back + book), filter, close.
            ui.horizontal(|ui| {
                if let Some(book) = &shown {
                    let b =
                        ui.add(egui::Button::new(RichText::new("‹").size(size::XL)).frame(false));
                    set_label(&b, Role::Button, "Back to books");
                    if b.clicked() {
                        back = true;
                    }
                    ui.label(
                        RichText::new(book_display_name(book))
                            .family(metanoia_ui::fonts::scripture_family())
                            .size(size::XL)
                            .color(p.fg_scripture),
                    );
                } else {
                    ui.label(
                        RichText::new("Books")
                            .family(metanoia_ui::fonts::scripture_family())
                            .size(size::XL)
                            .color(p.fg_scripture),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let x = ui.add(
                        egui::Button::new(RichText::new("×").size(size::LG).color(p.fg_muted))
                            .frame(false),
                    );
                    set_label(&x, Role::Button, "Close books");
                    if x.clicked() {
                        close = true;
                    }
                    if shown.is_none() {
                        let field = ui.add(
                            TextEdit::singleline(&mut filter)
                                .hint_text("Find a book")
                                .desired_width(180.0),
                        );
                        set_label(&field, Role::SearchInput, "Find a book");
                        if !field.has_focus()
                            && filter.is_empty()
                            && ui.input(|i| {
                                i.events.iter().any(|e| matches!(e, egui::Event::Text(_)))
                            })
                        {
                            field.request_focus();
                        }
                    }
                });
            });
            ui.add_space(space::MD);
            egui::ScrollArea::vertical()
                // A fresh scroll position for each view: the chapter grid starts at the top.
                .id_salt(("books-scroll", shown.clone()))
                // Same size for both views, so the sheet never jumps when it switches.
                .min_scrolled_height(body_height)
                .max_height(body_height)
                .auto_shrink([false, false])
                .show(ui, |ui| match &shown {
                    None => {
                        let needle = filter.trim().to_lowercase();
                        let columns = ((ui.available_width() + space::SM) / (180.0 + space::SM))
                            .floor()
                            .max(1.0) as usize;
                        let tile_w = (ui.available_width() - space::SM * (columns as f32 - 1.0))
                            / columns as f32;
                        let mut any = false;
                        for (section, books) in catalog.sections() {
                            let books: Vec<_> = books
                                .into_iter()
                                .filter(|b| {
                                    needle.is_empty()
                                        || book_display_name(&b.work)
                                            .to_lowercase()
                                            .contains(&needle)
                                })
                                .collect();
                            if books.is_empty() {
                                continue;
                            }
                            any = true;
                            ui.label(
                                RichText::new(section.label().to_uppercase())
                                    .size(size::XS)
                                    .strong()
                                    .color(p.accent),
                            );
                            ui.add_space(space::XS);
                            for row in books.chunks(columns) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = space::SM;
                                    for book in row {
                                        let count = catalog.chapter_count(&book.work).unwrap_or(1);
                                        let name = book_display_name(&book.work);
                                        let here = book.work == state.passage.book;
                                        let tile = book_tile(
                                            ui,
                                            &p,
                                            tile_w,
                                            &name,
                                            &format!("{count}"),
                                            here,
                                        );
                                        set_label(
                                            &tile,
                                            Role::Button,
                                            &format!("{name}, {count} chapters"),
                                        );
                                        if tile.clicked() {
                                            pick = Some(book.work.clone());
                                        }
                                    }
                                });
                                ui.add_space(space::SM);
                            }
                            ui.add_space(space::MD);
                        }
                        if !any {
                            ui.label(
                                RichText::new(format!("No book matches “{}”", filter.trim()))
                                    .color(p.fg_muted),
                            );
                        }
                    }
                    Some(book) => {
                        let count = catalog.chapter_count(book).unwrap_or(1);
                        let columns = ((ui.available_width() + space::SM) / (52.0 + space::SM))
                            .floor()
                            .max(1.0) as usize;
                        let tile_w = (ui.available_width() - space::SM * (columns as f32 - 1.0))
                            / columns as f32;
                        let chapters: Vec<u16> = (1..=count).collect();
                        for row in chapters.chunks(columns) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = space::SM;
                                for &chapter in row {
                                    let here = *book == state.passage.book
                                        && chapter == state.passage.chapter;
                                    let tile =
                                        book_tile(ui, &p, tile_w, &chapter.to_string(), "", here);
                                    set_label(&tile, Role::Button, &format!("Chapter {chapter}"));
                                    if tile.clicked() {
                                        go = Some((book.clone(), chapter));
                                    }
                                }
                            });
                            ui.add_space(space::SM);
                        }
                    }
                });
        });
    if modal.should_close() {
        close = true;
    }
    ctx.data_mut(|d| d.insert_temp(filter_id, filter));
    if let Some(book) = pick {
        if catalog.chapter_count(&book) == Some(1) {
            go = Some((book, 1));
        } else {
            ctx.data_mut(|d| d.insert_temp(books_book_id(), book));
        }
    }
    if back {
        ctx.data_mut(|d| d.remove::<String>(books_book_id()));
    }
    if let Some((book, chapter)) = go {
        actions.push(Action::Navigate {
            passage: Passage::new(&state.passage.version, &book, chapter, None),
        });
        close = true;
    }
    if close {
        ctx.data_mut(|d| d.remove::<String>(filter_id));
        close_books(ctx);
    }
}

/// One tile of the Books sheet: `label` left (centred when `detail` is empty), `detail`
/// muted on the right. The current book or chapter is filled with the accent.
fn book_tile(
    ui: &mut Ui,
    p: &metanoia_ui::tokens::Palette,
    width: f32,
    label: &str,
    detail: &str,
    current: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::hover());
    let response = ui.interact(
        rect,
        ui.scope_id().with(("books-tile", label)),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let fill = if current {
        p.selection
    } else if hovered {
        p.glass_fill
    } else {
        p.bg_base
    };
    let stroke = if current {
        p.accent
    } else if hovered {
        p.glass_edge
    } else {
        p.card_top
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        radius::CONTROL,
        fill,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    let text_color = if current { p.accent } else { p.fg_primary };
    let font = egui::FontId::proportional(size::MD);
    if detail.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            text_color,
        );
    } else {
        painter.text(
            rect.left_center() + egui::vec2(space::MD, 0.0),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            text_color,
        );
        painter.text(
            rect.right_center() - egui::vec2(space::MD, 0.0),
            egui::Align2::RIGHT_CENTER,
            detail,
            egui::FontId::proportional(size::XS),
            p.fg_muted,
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn search_open_id() -> egui::Id {
    egui::Id::unique("metanoia.search.open")
}

/// Focuses the search box (Cmd+K). When the bar is too narrow the box is collapsed to an
/// icon, so this opens its popup first.
pub fn open_search(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(search_open_id(), true));
    ctx.memory_mut(|m| m.request_focus(search_id()));
}

/// The search box inline, or (when the bar is too narrow) an icon that opens it in a small
/// popup under the button. The popup closes on Enter or Escape.
fn search_field(ui: &mut Ui, density: Density, state: &State, actions: &mut Vec<Action>) {
    if !matches!(density, Density::Tight | Density::Micro) {
        let width = if density.labels() { 160.0 } else { 130.0 };
        search_box(ui, state, actions, width);
        return;
    }
    let open: bool = ui.data(|d| d.get_temp(search_open_id())).unwrap_or(false);
    let button = icon_toggle(ui, Icon::Search, "Open search", open);
    set_label(&button, Role::Button, "Open search");
    if button.clicked() {
        ui.ctx()
            .data_mut(|d| d.insert_temp(search_open_id(), !open));
        if !open {
            ui.ctx().memory_mut(|m| m.request_focus(search_id()));
        }
    }
    if !open && !button.clicked() {
        return;
    }
    if open {
        let mut close = false;
        egui::Area::new(search_id().with("popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(button.rect.left_bottom() + egui::vec2(-200.0, 6.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    close = search_box(ui, state, actions, 240.0);
                });
            });
        if close || ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.ctx()
                .data_mut(|d| d.insert_temp(search_open_id(), false));
        }
    }
}

/// The text field. Returns true when a search was submitted.
pub(super) fn search_box(
    ui: &mut Ui,
    state: &State,
    actions: &mut Vec<Action>,
    width: f32,
) -> bool {
    let mut query = state.search_query.clone();
    let search = ui.add(
        TextEdit::singleline(&mut query)
            .id(search_id())
            .hint_text(if cfg!(target_os = "macos") {
                "Search  ⌘K"
            } else {
                "Search  Ctrl+K"
            })
            .desired_width(width),
    );
    set_label(&search, Role::SearchInput, "Search");
    if search.changed() {
        actions.push(Action::SetSearchQuery { query });
    }
    let submitted = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if submitted {
        actions.push(Action::SubmitSearch);
        if state.active_tab != Tab::Search {
            actions.push(Action::SwitchTab { tab: Tab::Search });
        }
    }
    submitted
}

fn narration(ui: &mut Ui, density: Density, state: &State, actions: &mut Vec<Action>) {
    if state.tts.status == TtsStatus::Playing {
        let pause = bar_button(ui, density, Icon::Pause, "Pause", "Pause narration", true);
        if pause.clicked() {
            actions.push(Action::TtsPause);
        }
    } else {
        let active = state.tts.status == TtsStatus::Synthesizing;
        let play = bar_button(ui, density, Icon::Play, "Play", "Play narration", active);
        if play.clicked() {
            actions.push(Action::TtsPlay);
        }
    }
    if density != Density::Micro {
        let stop = bar_button(ui, density, Icon::Square, "Stop", "Stop narration", false);
        if stop.clicked() {
            actions.push(Action::TtsStop);
        }
    }
    let inspector = bar_button(
        ui,
        density,
        Icon::PanelRight,
        "Inspector",
        "Toggle inspector",
        state.inspector_open,
    );
    if inspector.clicked() {
        actions.push(Action::ToggleInspector);
    }
}
