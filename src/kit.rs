//! v54 design tokens — the single source for the app's chrome colors.
//!
//! The UI accent (selection frames, active states, drag highlights, the
//! bridge kit's value readouts) is painted in ~20 places across the main
//! window, the dock chrome, and the plugin bridge. Before v54 those sites
//! hand-wrote two nearly identical blues, `(150,200,255)` and
//! `(150,215,255)`, so a highlight could look subtly different in the
//! piano roll vs the mixer. Rule: never write an accent RGB again —
//! import it from here.
//!
//! Which colors belong here: CHROME (accents, text/edge tokens shared by
//! several widgets/windows). Which do NOT: data palettes — clip/note/grid
//! colors live with their owning painter (`COL_CLIP`, `COL_PLAYHEAD`, the
//! note-state blues in `roll_inner`) because they encode meaning, not
//! theme. The plugin canvas fill (`KIT_BG`) deliberately stays dark in
//! both themes: script canvas colors are dark-authored RGBA floats handed
//! to the host verbatim, so a light canvas would silently hide them
//! (contributor docs: AGENT-GUIDE + THEMING-DESIGN; the script-author
//! docs do NOT say it yet — card t_054474bf).

use egui::{
    Color32, FontId, Key, Painter, PointerButton, Rect, Response, Shape, Stroke, StrokeKind,
    TextStyle, Ui, Visuals,
};

/// The one accent: selection frames, drag highlights, kit value readouts,
/// the knob needle. Light-mode plugin editors borrow this same blue from
/// the egui theme (`Kit::of`), dark mode uses it verbatim.
pub(crate) const ACCENT: Color32 = Color32::from_rgb(150, 200, 255);

/// Custom script-canvas fill — deliberately DARK IN BOTH THEMES (see the
/// module docs). The frame edge around it is `EDGE`.
pub(crate) const KIT_BG: Color32 = Color32::from_rgb(21, 23, 28);
pub(crate) const EDGE: Color32 = Color32::from_gray(58);
/// v174 (TS-020): the ONE hairline-separator tone (mixer band rule and
/// any surface that divides rows with a 1px line).
pub(crate) const SEP: Color32 = Color32::from_gray(64);
/// v174 (TS-020): the dimmer inner rule (strip-row dividers under the band).
pub(crate) const SEP_SOFT: Color32 = Color32::from_gray(48);
/// v1450: fixed artwork line colour from the maintainer's Manim intro, not
/// theme chrome. v1480: the background is the theme's `panel_fill`; the line
/// stays as supplied (9.2:1 on built-in dark, 1.8:1 on built-in light).
/// Frozen by design_audit::v1450_intro_palette_matches_the_supplied_art.
pub(crate) const INTRO_LINE: Color32 = Color32::from_rgb(79, 209, 197); // #4FD1C5
/// v565 (card t_380a6329, UI sweep roll-style): the ONE ruler bar-number
/// style. The main grid ruler (`paint_grid*`) and the piano-roll ruler
/// band both painted a numeral per bar, at different sizes and tones
/// (roll 9 px gray150 vs main 10 px GRAY); both now read these two
/// tokens. Value = the main ruler's long-standing look (egui GRAY =
/// 160): 6.05:1 on the ruler bed (34,34,40) and 7.37:1 on the roll's
/// ruler band (the canvas under `SB_TRACK`) - both clear the 3:1 floor.
/// v599: 7.27:1 on the sample waveform bed; its light window resolves
/// this same tone through `legible` (see the sample-editor style pin).
pub(crate) const RULER_NUM: Color32 = Color32::GRAY;
pub(crate) const RULER_NUM_PX: f32 = 10.0;
/// v582 (card t_0346d1f4, UI sweep roll-align): the ONE caption-in-a-control-row
/// helper. A `.weak().small()` label in a row of body-size controls is centred on
/// the row, which leaves its BASELINE 1.5 px above the controls' (123.0 vs
/// 124.5 measured on the roll toolbar) - the label read as floating. This
/// allocates the row's full interact height and paints the small galley so its
/// baseline lands on the Body baseline. Same weak small look as before, only
/// the vertical anchor changes. `truncate` = the footer-hint behaviour (clip to
/// the room left in the row instead of widening it).
pub(crate) fn caption(ui: &mut Ui, text: impl Into<String>, truncate: bool) -> Response {
    caption_w(ui, text, truncate, 0.0)
}
/// v597 (card t_54e76c00, UI sweep automation-align): the ONE leading-caption
/// column. A row group that opens with a caption ("target", "name", "node 1",
/// "presets:", "save:", "search") lays the caption in a fixed-width cell so the
/// first CONTROL of every such row starts at the same x (the captions' natural
/// widths 22-32 px left the controls 12 px apart). Same baseline anchor as
/// `caption`; only the allocated width is `max(galley, CAPTION_COL_W)`.
pub(crate) fn caption_col(ui: &mut Ui, text: impl Into<String>) -> Response {
    caption_w(ui, text, false, CAPTION_COL_W)
}
/// Outer arrangement space left between dock reservations. It includes
/// panel margins and room for the scrolling toolbar, ruler and first lane.
pub(crate) const ARRANGE_DOCK_RESERVE: egui::Vec2 = egui::vec2(176.0, 176.0);

/// v597: width of the leading-caption column (widest manager caption "node 123"
/// = 43 px at the small style).
pub(crate) const CAPTION_COL_W: f32 = 44.0;
/// v1030 (card t_6ccb67dc, UI sweep sampleedit-align): leading caption in a
/// CALLER-SIZED cell (`caption_col` is fixed at CAPTION_COL_W). The Edit
/// sample window's six labelled rows (pitch / bend start / fade in / fade out
/// / attack skip / save as) lay their caption in one `SE_CAPTION_COL_W` cell so
/// every first control shares ONE x (natural widths 20-42 px left them 22 px
/// apart). Same baseline anchor as `caption`.
pub(crate) fn caption_cell(ui: &mut Ui, text: impl Into<String>, w: f32) -> Response {
    caption_w(ui, text, false, w)
}
/// v1030: width of the Edit-sample leading-caption cell (widest caption
/// "attack skip" = 47 px at the small style).
pub(crate) const SE_CAPTION_COL_W: f32 = 48.0;
/// Preferred width of the shared sample export name field.
pub(crate) const SE_EXPORT_NAME_W: f32 = 140.0;
fn caption_w(ui: &mut Ui, text: impl Into<String>, truncate: bool, min_w: f32) -> Response {
    let base = |g: &egui::Galley| g.rows.first().map_or(0.0, |r| r.pos.y + r.glyphs.first().map_or(0.0, |gl| gl.pos.y));
    let row_h = ui.spacing().interact_size.y;
    let wrap = if truncate { egui::TextWrapMode::Truncate } else { egui::TextWrapMode::Extend };
    let avail = ui.available_width();
    let galley = egui::WidgetText::from(egui::RichText::new(text.into()).weak().small())
        .into_galley(ui, Some(wrap), avail, TextStyle::Small);
    let body = ui
        .painter()
        .layout_no_wrap("x".to_owned(), TextStyle::Body.resolve(ui.style()), Color32::WHITE);
    let size = egui::vec2(galley.size().x.max(min_w), row_h.max(galley.size().y));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let y_base = rect.center().y - body.size().y * 0.5 + base(&body);
    ui.painter().galley(
        egui::pos2(rect.min.x, y_base - base(&galley)),
        galley,
        ui.visuals().weak_text_color(),
    );
    resp
}
/// v254 (card t_2408681d): the ONE manual-scrollbar chrome family — track
/// bed + thumb. Frozen at the piano roll's manual-bar values (the only
/// other hand-painted bars in the app), so a hand-painted bar looks the
/// same everywhere. The mixer's v254 vertical bar imports these; new
/// manual bars must too (egui ScrollAreas keep their themed style).
pub(crate) const SB_TRACK: Color32 = Color32::from_black_alpha(90);
pub(crate) const SB_THUMB: Color32 = Color32::from_gray(120);
/// v254: hover/press highlight for the manual scrollbar thumb (the
/// every-hover-has-feedback law; the piano-roll bars predate it).
pub(crate) const SB_THUMB_HI: Color32 = Color32::from_gray(155);
/// v1236: the main arranger's near-pointer floating scrollbar family.
pub(crate) const SCROLLBAR_W: f32 = 10.0;
pub(crate) const SCROLLBAR_IDLE_W: f32 = 2.0;

pub(crate) fn scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: SCROLLBAR_W,
        floating_width: SCROLLBAR_IDLE_W,
        // Keep the whole revealed/interactive band off the contents.
        // egui reserves this gutter only on overflowing axes, not on hover.
        floating_allocated_width: SCROLLBAR_W,
        ..egui::style::ScrollStyle::floating()
    }
}

/// v1236 (2026-12-22 UX intake, item 6): replaces the v89/v505 solid
/// chrome. Keep egui's native wheel, thumb drag and overflow detection.
pub(crate) fn floating_scroll<R>(
    ui: &mut Ui,
    shape: impl FnOnce(egui::ScrollArea) -> egui::ScrollArea,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let old = ui.spacing().scroll;
    ui.spacing_mut().scroll = scroll_style();
    let out = shape(egui::ScrollArea::both()).show(ui, body);
    ui.spacing_mut().scroll = old;
    out
}

/// v1490 (card t_d8d68e31): every pop-up menu and submenu body goes through
/// this adapter, so one that is taller than the window scrolls instead of
/// running off screen. Short menus keep their size (no bar, no gutter).
pub(crate) fn scrolled<R>(body: impl FnOnce(&mut Ui) -> R) -> impl FnOnce(&mut Ui) -> R {
    move |ui: &mut Ui| {
        let frame = egui::Frame::menu(ui.style()).total_margin().sum().y;
        // A popup only offers last frame's size (400 px on the first one):
        // re-open the whole window height before the ScrollArea measures.
        ui.set_max_height(ui.ctx().content_rect().height() - frame);
        menu_rows(ui, false, body)
    }
}

/// The scrolling rows of a menu. `to_top` starts them at the first row.
fn menu_rows<R>(ui: &mut Ui, to_top: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    let out = floating_scroll(
        ui,
        |a| {
            let a = a.hscroll(false);
            if to_top { a.vertical_scroll_offset(0.0) } else { a }
        },
        body,
    );
    let view = out.inner_rect;
    let bar = Rect::from_min_max(
        view.right_top(),
        egui::pos2(view.right() + SCROLLBAR_W, view.bottom()),
    );
    if out.content_size.y > view.height() && clicked_in(ui, bar) {
        keep_menu_open(ui);
    }
    out.inner
}

fn clicked_in(ui: &Ui, rect: Rect) -> bool {
    ui.input(|i| {
        i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
    })
}

/// v2970: the narrowest search box an open dropdown gets.
pub(crate) const MENU_SEARCH_W: f32 = 96.0;

/// v2970: what the user typed into an open dropdown's search box. The rows
/// closure of [`searchable`] skips each row whose label this does not show.
/// The default shows every row, for a list without a search box.
#[derive(Default)]
pub(crate) struct MenuFilter {
    needle: String,
    shown: std::cell::Cell<bool>,
}

impl MenuFilter {
    /// Whether the row with this full label belongs in the list. The case of
    /// letters does not matter.
    pub(crate) fn shows(&self, label: &str) -> bool {
        let hit = self.needle.is_empty() || label.to_lowercase().contains(&self.needle);
        self.shown.set(self.shown.get() || hit);
        hit
    }

    /// Say so when the search matches none of the rows. [`searchable`] does
    /// this after the last one; a list that ends in something else than a
    /// choice calls it before that (v3350).
    pub(crate) fn end_of_choices(&self, ui: &mut Ui) {
        if !self.needle.is_empty() && !self.shown.replace(true) {
            ui.weak("no matches");
        }
    }
}

/// One open dropdown's search, kept under that popup's own id.
#[derive(Clone, Default)]
struct MenuSearch {
    query: String,
    /// Size of the full list, held while the query narrows it: egui offers a
    /// popup only last frame's size, so a list that shrank could not grow back.
    full: egui::Vec2,
    last_pass: u64,
}

/// v2970: a dropdown body with a search box pinned above its rows. The box has
/// the keyboard as soon as the dropdown opens, and every opening starts with an
/// empty search. Wrap the rows closure, and keep picking by the row's own index
/// or id, never by its position in the narrowed list:
///
/// `combo.show_ui(ui, kit::searchable(|ui, find| ..))`
/// `ui.menu_button(name, kit::scrolled(kit::searchable(|ui, find| ..)))`
pub(crate) fn searchable<R>(
    rows: impl FnOnce(&mut Ui, &MenuFilter) -> R,
) -> impl FnOnce(&mut Ui) -> R {
    move |ui: &mut Ui| {
        let menu = egui::containers::menu::find_menu_root(ui).id;
        let id = menu.with("menu_search");
        let pass = ui.ctx().cumulative_pass_nr();
        // A search not drawn in the last pass belongs to an earlier opening.
        let kept = ui.data(|d| d.get_temp::<MenuSearch>(id)).filter(|s| s.last_pass + 1 >= pass);
        let opened = kept.is_none();
        let mut st = kept.unwrap_or_default();
        st.last_pass = pass;
        if opened {
            // Also forget the cursor and the undo steps of the last search.
            egui::TextEdit::store_state(ui.ctx(), id, Default::default());
        }
        // The first pass only measures: the box must not widen the menu then.
        let box_w = if ui.is_sizing_pass() { 0.0 } else { f32::INFINITY };
        let edit = ui
            .add(
                text_box(&mut st.query)
                    .id(id)
                    .hint_text("search")
                    .min_size(egui::vec2(MENU_SEARCH_W, 0.0))
                    .desired_width(box_w)
                    .return_key(None),
            )
            .on_hover_text("Type to show only the matching entries (Esc closes the list)");
        if opened {
            edit.request_focus();
        }
        if clicked_in(ui, edit.rect) {
            keep_menu_open(ui);
        }
        let find = MenuFilter {
            needle: st.query.trim().to_lowercase(),
            shown: Default::default(),
        };
        let searching = !find.needle.is_empty();
        let list = ui.scope(|ui| {
            if searching {
                ui.set_min_size(st.full);
            }
            menu_rows(ui, edit.changed(), |ui| {
                let out = rows(ui, &find);
                find.end_of_choices(ui);
                out
            })
        });
        if !searching {
            st.full = list.response.rect.size();
        }
        ui.data_mut(|d| d.insert_temp(id, st));
        // A press elsewhere drops the focus: on the button of a submenu that
        // opened on hover, or on a row that leaves the list open. Take it back,
        // unless a submenu with its own search is open.
        let free = ui.memory(|m| m.focused().is_none()) && !ui.input(|i| i.key_pressed(Key::Escape));
        if free && egui::containers::menu::MenuState::is_deepest_open_sub_menu(ui.ctx(), menu) {
            edit.request_focus();
        }
        list.inner
    }
}

/// The last frames in which a popup with its own open flag was drawn, and in
/// which Escape closed one. egui's popup memory has neither.
#[derive(Clone, Copy, Default)]
struct OwnPopup {
    drawn: Option<u64>,
    closed: Option<u64>,
}

fn own_popup_id() -> egui::Id {
    egui::Id::new("kit_own_popup")
}

/// v3340: every `Popup::open_bool` goes through here, so Escape finds it:
/// `show` draws the popup and clears the flag when the popup closes.
pub(crate) fn own_popup<R>(ctx: &egui::Context, open: &mut bool, show: impl FnOnce(&mut bool) -> R) -> R {
    let (id, now) = (own_popup_id(), ctx.cumulative_frame_nr());
    *open &= ctx.data(|d| d.get_temp::<OwnPopup>(id)).is_none_or(|p| p.closed != Some(now));
    let out = show(open);
    if *open {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<OwnPopup>(id).drawn = Some(now));
    }
    out
}

/// v3340: close the open dropdown or menu, before this frame draws any. One
/// that egui tracks goes first: it can be a dropdown inside an [`own_popup`].
pub(crate) fn close_popup(ctx: &egui::Context) -> bool {
    if egui::Popup::is_any_open(ctx) {
        egui::Popup::close_all(ctx);
        return true;
    }
    let now = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| {
        let own = d.get_temp_mut_or_default::<OwnPopup>(own_popup_id());
        let open = own.drawn.is_some_and(|last| now.saturating_sub(last) <= 1);
        if open {
            *own = OwnPopup { drawn: None, closed: Some(now) };
        }
        open
    })
}

/// egui's close-on-click menus treat a scrollbar click like a row pick. A
/// menu with an open submenu ignores clicks, so post a stand-in for one pass.
fn keep_menu_open(ui: &Ui) {
    use egui::containers::menu::MenuState;
    let ctx = ui.ctx();
    let menu = MenuState::from_ui(ui, |_, stack| stack.id);
    if MenuState::is_deepest_open_sub_menu(ctx, menu) {
        let stand_in = menu.with("scrollbar_click");
        MenuState::mark_shown(ctx, stand_in);
        MenuState::from_id(ctx, menu, |state| state.open_item = Some(stand_in));
    }
}

/// Paint-only twin of the arranger's egui floating style for drawn canvases.
/// `thumb` supplies only the along-axis extent; the caller owns scroll math.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_floating_scrollbar(
    ui: &Ui,
    id: egui::Id,
    painter: &Painter,
    hit: Rect,
    axis: usize,
    thumb: std::ops::Range<f32>,
    bar_hover: bool,
    area_hover: bool,
) {
    let style = scroll_style();
    let width_t = ui.ctx().animate_bool_responsive(id.with("bar_hover"), bar_hover);
    let area_t = ui.ctx().animate_bool_responsive(id.with("area_hover"), area_hover);
    let (track_a, thumb_a) = if bar_hover {
        (style.interact_background_opacity, style.interact_handle_opacity)
    } else if area_hover {
        (style.active_background_opacity, style.active_handle_opacity * area_t)
    } else {
        return;
    };
    let cross = 1 - axis;
    let width = egui::lerp(style.floating_width..=style.bar_width, width_t).min(hit.size()[cross]);
    let mut band = hit;
    band.min[cross] = band.max[cross] - width;
    let pal = active_palette();
    painter.rect_filled(band, 0.0, pal.sb_track.gamma_multiply(track_a));
    let inset = 1.5 * (width / style.bar_width);
    let mut handle = band;
    handle.min[cross] += inset;
    handle.max[cross] -= inset;
    handle.min[axis] = thumb.start.clamp(hit.min[axis], hit.max[axis]);
    handle.max[axis] = thumb.end.clamp(hit.min[axis], hit.max[axis]);
    let color = if bar_hover { pal.sb_thumb_hi } else { pal.sb_thumb };
    painter.rect_filled(handle, 3.0, color.gamma_multiply(thumb_a));
}

/// v513 (card t_44e4f08a, UI sweep main-style): the main GUI's shared
/// control-style tokens. Reference = the top bar's METRO toggle (the
/// bar's lit-while-on button): its sibling toggles (LOOP REC, COUNT-IN)
/// re-spelled its 58x20 / strong+small recipe as
/// four literals, and the count-in bars picker carried a 22 / 24 px twin
/// pair. Frozen at the historical values (zero visual drift): one text
/// constructor + one height + the narrow/wide/pick widths.
pub(crate) const TB_BTN_H: f32 = 20.0;
pub(crate) const TB_TOGGLE_W: f32 = 58.0;
/// The wide toggle width. No control uses it since v1720; the value stays
/// frozen (`v513_style_tokens_frozen`).
#[allow(dead_code)]
pub(crate) const TB_TOGGLE_WIDE_W: f32 = 84.0;
/// The 1 / 2 / 4 bars pick buttons (inline picker AND the More... twin).
pub(crate) const TB_PICK_W: f32 = 24.0;
/// Keep a dense row on one line without increasing its panel width. Never
/// expand gaps or padding a theme has already reduced.
pub(crate) fn compact_gap(ui: &mut Ui) {
    let gap = &mut ui.spacing_mut().item_spacing.x;
    *gap = gap.min(4.0);
}

pub(crate) fn compact_buttons(ui: &mut Ui) {
    compact_gap(ui);
    let pad = &mut ui.spacing_mut().button_padding.x;
    *pad = pad.min(3.0);
}

/// v3450: the default text sizes, each one point above egui's own. Heading,
/// monospace and every explicit `FontId` keep their size.
pub(crate) const TEXT_SMALL_PX: f32 = 10.0;
pub(crate) const TEXT_BODY_PX: f32 = 14.0;

/// v3450: give a style the default text sizes. `ThemeState::sync` calls it once
/// per context, before a theme's `text.scale` applies.
pub(crate) fn default_text_sizes(style: &mut egui::Style) {
    let defaults = egui::style::default_text_styles();
    for (text, px) in [
        (TextStyle::Small, TEXT_SMALL_PX),
        (TextStyle::Body, TEXT_BODY_PX),
        (TextStyle::Button, TEXT_BODY_PX),
    ] {
        if let Some(font) = style.text_styles.get_mut(&text) {
            // An embedding context can already have its own typography.
            if *font == defaults[&text] {
                font.size = px;
            }
        }
    }
}

/// v3450: the one-line text box. Its margin is 1 px less than egui's, so the
/// larger body text leaves the box at 19 px, in line with the buttons beside it.
pub(crate) fn text_box(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(egui::Margin { left: 4, right: 4, top: 1, bottom: 2 })
}

/// v3630: a list's search row, pinned above its scroll: caption, text box and
/// close button (the rack's, v1370). Returns (the text changed, close clicked).
pub(crate) fn search_row(
    ui: &mut Ui,
    id: egui::Id,
    query: &mut String,
    focus: bool,
    hint: &str,
    tip: &str,
) -> (bool, bool) {
    ui.horizontal(|ui| {
        caption_col(ui, "search");
        let box_w = (ui.available_width() - 40.0).max(40.0);
        let edit = ui
            .add(text_box(query).id(id).desired_width(box_w).hint_text(hint))
            .on_hover_text(tip);
        if focus {
            edit.request_focus();
        }
        let close = ui
            .small_button("\u{d7}")
            .on_hover_text("Clear and close the search (Esc)")
            .clicked();
        (edit.changed(), close)
    })
    .inner
}

/// The ONE top-bar toggle label: small (`TextStyle::Small`) bold caps.
pub(crate) fn tb_toggle(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).strong().small()
}
/// Play/Stop emphasis for the main transport and the sample audition.
/// The button itself keeps the current theme's normal padding, corners and states.
pub(crate) fn transport_label(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).strong()
}
/// v513: the clip-properties strip's slider cell (gain / fade in / fade
/// out). gain was 135 px and the fades 130 px - three twins of one slider
/// kind, five pixels apart; all three read this size now.
pub(crate) const CLIP_SLIDER_W: f32 = 130.0;
pub(crate) const CLIP_SLIDER_H: f32 = 18.0;
/// The main clip gain/fade slider's theme chrome, also used by native
/// instrument sliders. Width, range, label and gestures belong to the caller.
pub(crate) fn filled_slider<N: egui::emath::Numeric>(
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
) -> egui::Slider<'_> {
    egui::Slider::new(value, range).trailing_fill(true)
}
/// The drum transport reserves enough room for both play and stop labels.
pub(crate) const DRUM_TRANSPORT_W: f32 = 56.0;
/// Compact track-kit velocity cell; not a full-width parameter row.
pub(crate) const KIT_VELOCITY_W: f32 = 52.0;
/// v1066 (card t_82fc8c0e, UI sweep native-fx-align): the FX param-row slider's
/// value box width. egui sizes the box to its text (25..45 px), so each row's
/// caption started where ITS box ended (convolver: 179.0 vs 183.7 px). One
/// floor wider than the longest default readout (`14000` = 44.7 px measured)
/// puts every caption of every row on one left edge.
pub(crate) const FX_VALUE_BOX_W: f32 = 48.0;
/// v514: the clip-properties strip's ONE row height (the slider cell's value
/// box measures 18 px); `set_row_height` pins every cell's centre to one line
/// (was a 1.75 px drift label -> gain -> fade in -> fade out -> reset).
pub(crate) const CLIP_ROW_H: f32 = 18.0;
/// Existing sample-canvas fade grip radii, also used to keep targets separate.
pub(crate) const SAMPLE_FADE_RING_R: f32 = 6.5;
pub(crate) const SAMPLE_FADE_DOT_R: f32 = 3.0;
/// v513: the timeline lane captions ("T1 track" tag, the REC take readout,
/// the "original" length mark) were 9 / 9 / 8 px literals - one caption
/// size. (Clip names stay 10 px, the ruler tempo tag reads `RULER_NUM_PX`.)
pub(crate) const LANE_CAPTION_PX: f32 = 9.0;

/// v1292: widest a user's track name paints in a menu or dialog label. Four
/// times "Track 16", so the default labels never cut.
pub(crate) const TRACK_MENU_NAME_W: f32 = 160.0;

/// v1292: `name` cut to one `TRACK_MENU_NAME_W` line in `style`, with an
/// ellipsis. A name that fits comes back unchanged.
pub(crate) fn menu_name(ui: &Ui, name: &str, style: egui::TextStyle) -> String {
    let galley = egui::WidgetText::from(name).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        TRACK_MENU_NAME_W,
        style,
    );
    galley.rows.iter().flat_map(|r| r.row.glyphs.iter().map(|g| g.chr)).collect()
}

/// Bridge caption text (dark theme). Light mode resolves through `Kit`.
pub(crate) const TEXT: Color32 = Color32::from_gray(170);
pub(crate) const MUTED: Color32 = Color32::from_gray(110);
/// v80 (TS-005): the ONE danger/error text token — "this thing is broken
/// or bypassed" labels (not-loaded chain rows, dead plugin bridges).
/// Frozen at the historical chain-window error red; a local `from_rgb`
/// for error text is a drift bug, import this instead.
pub(crate) const DANGER: Color32 = Color32::from_rgb(220, 120, 120);
/// v176 (TS-028): the ONE destructive-action label red — button labels
/// that name an irreversible deletion ("delete file", "Delete"). Distinct
/// from `DANGER` (which reads "this thing is broken/bypassed"): DESTROY
/// marks "this button WILL remove something". Frozen at the rack's
/// historical (255,120,120) — zero visual drift when a surface adopts it.
/// Note the rack's AUTO kind-badge red coincides numerically but carries
/// the automation-CLIP identity (data palette, rack_kind_color home) —
/// do not "unify" them.
pub(crate) const DESTROY: Color32 = Color32::from_rgb(255, 120, 120);

/// v174 (TS-020): the indicator lamps of the mixer/master/monitor family,
/// frozen at the historical literals byte-for-byte — REC armed/idle button
/// text, the recording-region tint, the clip LED, and the amber warning
/// text (REC idle shares it). A local `from_rgb` for an indicator is a
/// drift bug, import these instead.
pub(crate) const REC_ON: Color32 = Color32::from_rgb(255, 90, 90);
pub(crate) const WARN: Color32 = Color32::from_rgb(220, 180, 120);
pub(crate) const CLIP_LED: Color32 = Color32::from_rgb(235, 60, 50);
/// v555 (card t_1d9ec2bf, UI sweep mixer-style): the ONE small-chip label -
/// the small (`TextStyle::Small`) text every width-budgeted mixer entry
/// button wears (strip FX / Route / SC / lane +-, master FX chip). The mix
/// COLUMN's FX and synth entries were 13 px `small_button`s - a twin of the
/// strip's chips that drifted a full text step; both now read this one
/// constructor (law 6/7). Tone = the widget's own (no colour here).
pub(crate) fn chip(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).small()
}
/// v1037 (card t_7132832b, UI sweep dialogs-misc-style): the ONE small-dialog
/// chrome. Measured on the painted frames: the file dialogs (SAVE PROJECT /
/// EXPORT / LOAD PROJECT) and the window menu title in 18 px STRONG, while the
/// small dialogs (Rename asset, New sub-folder, Set value, the value menu,
/// Learn knob, the command palette, the drums notice, Instance routing) wore
/// 18 px regular; their text boxes were 22 px tall monospace `add_sized` cells
/// against the 19 px proportional SAVE PROJECT name box; the Learn knob's
/// first hint was italic next to non-italic siblings.
/// Title = the file dialogs' look (text case is the dialog's own).
pub(crate) fn dialog_title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).strong()
}
/// v1037: the ONE dialog note / hint line (weak, small) - the look Rename /
/// New sub-folder / Set value / SAVE PROJECT already shared as a spelled-out
/// `.weak().small()` recipe. Tone = `weak_text_color` UNCHANGED (no new tone):
/// measured 2.70:1 on the dark dialog fill (pre-existing app-wide `.weak()`
/// shortfall vs law 8's 3:1, filed as its own card; v1037 pins the number).
pub(crate) fn dialog_note(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).weak().small()
}
/// v1064 (card t_b407654f, UI sweep settings-style): the monospace twin of
/// `dialog_note` - the weak small caption in the monospace family (SETTINGS port
/// paths / disabled-card ids). Same tone and size as `dialog_note`, only the
/// family differs; no new colour (law 8: weak tone UNCHANGED, 2.70:1 on the
/// dark panel - the shared pre-existing shortfall pinned by v1037).
pub(crate) fn note_mono(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).weak().small().monospace()
}
/// v1064: the ONE in-panel section title - `TextStyle::Body`, STRONG.
/// The SETTINGS section headings (`settings_sect`), the INPUTS / OUTPUTS port
/// lists and the MIDI DEVICES list each re-spelled `RichText::new(t).strong()`;
/// one constructor now (zero px / tone change: strong_text_color, body size).
pub(crate) fn section_title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).strong()
}
/// v1037: the ONE single-line text box of a small dialog - the SAVE PROJECT
/// name box recipe (default row height 19 px, desired width only). `mono` is
/// for exact NUMERIC entry (Set value, like the time-section boxes); names
/// stay proportional. Replaces the 22 px `add_sized` + Monospace twins.
pub(crate) fn dialog_field(
    ui: &mut Ui,
    text: &mut String,
    width: f32,
    mono: bool,
    hint: Option<&str>,
) -> Response {
    let mut te = if mono {
        egui::TextEdit::singleline(text).font(TextStyle::Monospace)
    } else {
        text_box(text)
    }
    .desired_width(width);
    if let Some(h) = hint {
        te = te.hint_text(h);
    }
    ui.add(te)
}
/// v1040 (card t_12ee2fae, UI sweep dialogs-file-style): width floor of a
/// dialog's PRIMARY action button. `kit::confirm`'s confirm button was 90 px
/// (strong), the Load project `Import` 110 px (strong), SAVE PROJECT `Save` and
/// EXPORT `Export` plain natural width: one action role, three looks.
pub(crate) const DIALOG_PRIMARY_MIN_W: f32 = 90.0;
/// v1040: the ONE dialog primary-action button (strong label, 90 px floor, the
/// theme's normal body text / 18 px-tall / 2 px-corner chrome). Callers test
/// `.clicked()` exactly as on a plain button; the hover text is a required
/// argument (every action says what it does - law of the v173 hover audit).
pub(crate) fn dialog_primary(ui: &mut Ui, label: &str, hover: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).strong())
            .min_size(egui::vec2(DIALOG_PRIMARY_MIN_W, 0.0)),
    )
    .on_hover_text(hover)
}
/// v1042 (card t_0b6e014d, UI sweep dialogs-file-align): the width of one
/// dialog's LABEL COLUMN = the widest of the captions its stacked rows paint
/// (measured with the body font, so it tracks the theme - no geometry const).
/// EXPORT's `Destination:` row and `Format:` row each laid out their caption at
/// natural width, so the path box began 25 px right of the format picker.
pub(crate) fn dialog_label_col(ui: &Ui, labels: &[&str]) -> f32 {
    let font = TextStyle::Body.resolve(ui.style());
    labels
        .iter()
        .map(|t| {
            ui.painter()
                .layout_no_wrap((*t).to_string(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}
/// v1042: one row caption in the shared label column - LEFT-aligned at the
/// column's left edge (`Ui::add_sized` would centre it), vertically centred in
/// the row, advancing the cursor by exactly `col_w` so the control that follows
/// starts on the column's right edge for every row of the group.
pub(crate) fn dialog_label(ui: &mut Ui, text: impl Into<egui::WidgetText>, col_w: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(col_w, ui.spacing().interact_size.y),
        egui::Sense::hover(),
    );
    // `new_child`, NOT `scope_builder`: a scope re-allocates its USED rect in
    // the parent, and the left-to-right placer then rewinds the cursor to the
    // label's own right edge - the column width would be lost (measured).
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.label(text);
}
/// v174: dim caption / bright readout header chrome of the MASTER OUT panel.
pub(crate) const CAPTION: Color32 = Color32::from_rgb(150, 150, 158);
pub(crate) const READOUT: Color32 = Color32::from_rgb(178, 178, 186);
/// v174: automation-active label tint (mixer strips + mix columns).
pub(crate) const AUTO: Color32 = Color32::from_rgb(120, 210, 140);
/// v174: the master meter + spectrum console chrome (paint_stereo_meters
/// and paint_spectrum — the MASTER OUT panel's painters).
pub(crate) const METER_BG: Color32 = Color32::from_rgb(30, 30, 34);
pub(crate) const METER_GREEN: Color32 = Color32::from_rgb(60, 200, 90);
pub(crate) const METER_YELLOW: Color32 = Color32::from_rgb(224, 204, 70);
pub(crate) const METER_HOT: Color32 = Color32::from_rgb(232, 84, 60);
pub(crate) const METER_TRACK: Color32 = Color32::from_rgb(20, 20, 24);
pub(crate) const METER_HOLD: Color32 = Color32::from_rgb(130, 130, 138);
/// v1284: the FM instrument's operator-routing diagram, above the output plots.
pub(crate) const FM_VIEW_H: f32 = 76.0;
/// v1302: the additive instrument's partial-level chart, in the same block.
pub(crate) const PARTIAL_VIEW_H: f32 = FM_VIEW_H;
/// v1303: the granular instrument's source waveform and grain window.
pub(crate) const GRAIN_VIEW_H: f32 = FM_VIEW_H;
/// v1304: tri_osc's oscillator-mix trace, in the same block.
pub(crate) const TRI_VIEW_H: f32 = FM_VIEW_H;
/// Its equal-width bars: one slot per harmonic, a 2 px gap between them.
pub(crate) const PARTIAL_BAR_PITCH: f32 = 10.0;
pub(crate) const PARTIAL_BAR_W: f32 = 8.0;
/// Extra default height for a window with one of these views: the view plus its caption.
pub(crate) const FM_BLOCK_H: f32 = FM_VIEW_H + 24.0;
/// Compact output plots in the native instrument's scroll body.
pub(crate) const OUTPUT_WAVE_H: f32 = 28.0;
pub(crate) const OUTPUT_SPECTRUM_H: f32 = 60.0;
/// Plot stack plus one Body caption and the standard inter-row spacing.
pub(crate) const OUTPUT_PLOTS_H: f32 = OUTPUT_WAVE_H + OUTPUT_SPECTRUM_H + 24.0;
pub(crate) const SPEC_BG: Color32 = Color32::from_rgb(24, 24, 29);
pub(crate) const SPEC_GRID: Color32 = Color32::from_rgb(58, 58, 66);
pub(crate) const SPEC_TXT: Color32 = Color32::from_rgb(120, 120, 128);
/// v176 (TS-028): the measured-trace overlay line in the MASTER OUT
/// spectrum panel (paint_trace_points / paint_trace_line). v174 swept
/// this painter's chrome but missed the trace color itself.
pub(crate) const SPEC_TRACE: Color32 = Color32::from_rgb(220, 220, 220);
/// v276 (card t_b79d33a3): the persistent peak-hold ("keep peaks")
/// trace in the MASTER OUT spectrum panel — amber, deliberately distinct
/// from the decaying SPEC_TRACE peak caps so the hold mode reads as its
/// own diagnostic layer. Palette home per TS-028 (kit.rs is the audit-
/// exempt color home; the design-audit tripwire never scans this file).
pub(crate) const SPEC_PK_HOLD: Color32 = Color32::from_rgb(255, 190, 80);
/// v390 (card t_3300c7c1, analog-overhaul S6): the built-in spectrum level
/// ramp's three stops — hoisted VERBATIM out of `ui::spec_color` (teal →
/// cyan → warm cream) so `Palette::BUILTIN` carries the ramp as data and
/// the compiled-in look stays byte-identical (v390 pins).
pub(crate) const SPEC_RAMP_LO: Color32 = Color32::from_rgb(46, 130, 120);
pub(crate) const SPEC_RAMP_MID: Color32 = Color32::from_rgb(70, 220, 200);
pub(crate) const SPEC_RAMP_HI: Color32 = Color32::from_rgb(240, 235, 170);
/// v390: the master meter's peak-hold line (was a bare `Color32::WHITE`
/// in `paint_stereo_meters`).
pub(crate) const METER_PEAK: Color32 = Color32::WHITE;

/// THEME-2 (v302): the themable CHROME palette — one field per `chrome.*`
/// theme token (docs/THEMING-DESIGN.md § 3.1). `Palette::BUILTIN` is built
/// FROM the consts above (no new literal anywhere but the four knob values
/// that `Kit::of` always owned), so the compiled-in look is the default of
/// every field and stays byte-identical when no theme is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub accent: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub danger: Color32,
    pub destroy: Color32,
    pub warn: Color32,
    pub rec_on: Color32,
    pub auto: Color32,
    pub caption: Color32,
    pub readout: Color32,
    pub sep: Color32,
    pub sep_soft: Color32,
    pub edge: Color32,
    pub sb_track: Color32,
    pub sb_thumb: Color32,
    pub sb_thumb_hi: Color32,
    pub knob_fill: Color32,
    pub knob_fill_hover: Color32,
    pub knob_ring: Color32,
    pub knob_ring_hover: Color32,
    // v390 (card t_3300c7c1, analog-overhaul S6): the `data.*` group — the
    // MASTER OUT spectrum + meter TONES (docs/themes/analog-overhaul.md
    // § 3.2). Tones only: the bar geometry, the dB/frequency mapping and the
    // band thresholds stay engine-owned.
    pub spec_bed: Color32,
    pub spec_grid: Color32,
    pub spec_txt: Color32,
    pub spec_lo: Color32,
    pub spec_mid: Color32,
    pub spec_hi: Color32,
    pub spec_trace: Color32,
    pub spec_hold: Color32,
    pub meter_bed: Color32,
    pub meter_track: Color32,
    pub meter_ok: Color32,
    pub meter_warn: Color32,
    pub meter_hot: Color32,
    pub meter_hold: Color32,
    pub meter_peak: Color32,
}

impl Palette {
    pub const BUILTIN: Palette = Palette {
        accent: ACCENT,
        text: TEXT,
        muted: MUTED,
        danger: DANGER,
        destroy: DESTROY,
        warn: WARN,
        rec_on: REC_ON,
        auto: AUTO,
        caption: CAPTION,
        readout: READOUT,
        sep: SEP,
        sep_soft: SEP_SOFT,
        edge: EDGE,
        sb_track: SB_TRACK,
        sb_thumb: SB_THUMB,
        sb_thumb_hi: SB_THUMB_HI,
        knob_fill: Color32::from_rgb(48, 52, 60),
        knob_fill_hover: Color32::from_rgb(60, 64, 74),
        knob_ring: MUTED,
        knob_ring_hover: TEXT,
        spec_bed: SPEC_BG,
        spec_grid: SPEC_GRID,
        spec_txt: SPEC_TXT,
        spec_lo: SPEC_RAMP_LO,
        spec_mid: SPEC_RAMP_MID,
        spec_hi: SPEC_RAMP_HI,
        spec_trace: SPEC_TRACE,
        spec_hold: SPEC_PK_HOLD,
        meter_bed: METER_BG,
        meter_track: METER_TRACK,
        meter_ok: METER_GREEN,
        meter_warn: METER_YELLOW,
        meter_hot: METER_HOT,
        meter_hold: METER_HOLD,
        meter_peak: METER_PEAK,
    };
}

/// The theme overlay currently installed for this (GUI) thread: the fully
/// resolved palette plus the `chrome.*` keys the theme actually SUPPLIED.
/// Rule (law 7): painters READ it, only `theme::install` WRITES it, and with
/// no theme the answer is `Palette::BUILTIN`.
struct ActivePalette {
    palette: Palette,
    supplied: Vec<&'static str>,
}

thread_local! {
    static ACTIVE: std::cell::RefCell<Option<ActivePalette>> =
        const { std::cell::RefCell::new(None) };
}

/// Install (`Some`) or clear (`None`) the active theme palette. Called by
/// the apply seam only.
pub(crate) fn set_active_palette(p: Option<(Palette, Vec<&'static str>)>) {
    ACTIVE.with(|a| {
        *a.borrow_mut() = p.map(|(palette, supplied)| ActivePalette { palette, supplied });
    });
}

/// A `Palette` = `BUILTIN` + the theme-supplied `chrome.*` / `data.*` overlay (law 7:
/// the consts stay the defaults; a theme value never becomes a second
/// constant anywhere). `chrome` maps token key → unmultiplied RGBA.
pub fn palette_from_chrome(chrome: &std::collections::BTreeMap<&'static str, [u8; 4]>) -> Palette {
    let c = |k: &str| chrome.get(k).map(|x| Color32::from_rgba_unmultiplied(x[0], x[1], x[2], x[3]));
    let mut p = Palette::BUILTIN;
    if let Some(v) = c("chrome.accent") {
        p.accent = v;
    }
    if let Some(v) = c("chrome.text") {
        p.text = v;
    }
    if let Some(v) = c("chrome.muted") {
        p.muted = v;
    }
    if let Some(v) = c("chrome.danger") {
        p.danger = v;
    }
    if let Some(v) = c("chrome.destroy") {
        p.destroy = v;
    }
    if let Some(v) = c("chrome.warn") {
        p.warn = v;
    }
    if let Some(v) = c("chrome.rec_on") {
        p.rec_on = v;
    }
    if let Some(v) = c("chrome.auto") {
        p.auto = v;
    }
    if let Some(v) = c("chrome.caption") {
        p.caption = v;
    }
    if let Some(v) = c("chrome.readout") {
        p.readout = v;
    }
    if let Some(v) = c("chrome.sep") {
        p.sep = v;
    }
    if let Some(v) = c("chrome.sep_soft") {
        p.sep_soft = v;
    }
    if let Some(v) = c("chrome.edge") {
        p.edge = v;
    }
    if let Some(v) = c("chrome.sb_track") {
        p.sb_track = v;
    }
    if let Some(v) = c("chrome.sb_thumb") {
        p.sb_thumb = v;
    }
    if let Some(v) = c("chrome.sb_thumb_hi") {
        p.sb_thumb_hi = v;
    }
    if let Some(v) = c("chrome.knob_fill") {
        p.knob_fill = v;
    }
    if let Some(v) = c("chrome.knob_fill_hover") {
        p.knob_fill_hover = v;
    }
    if let Some(v) = c("chrome.knob_ring") {
        p.knob_ring = v;
    }
    if let Some(v) = c("chrome.knob_ring_hover") {
        p.knob_ring_hover = v;
    }
    // v390: the `data.*` group rides the SAME map (keys are disjoint).
    let fields: [(&str, &mut Color32); 15] = [
        ("data.spec_bed", &mut p.spec_bed),
        ("data.spec_grid", &mut p.spec_grid),
        ("data.spec_txt", &mut p.spec_txt),
        ("data.spec_lo", &mut p.spec_lo),
        ("data.spec_mid", &mut p.spec_mid),
        ("data.spec_hi", &mut p.spec_hi),
        ("data.spec_trace", &mut p.spec_trace),
        ("data.spec_hold", &mut p.spec_hold),
        ("data.meter_bed", &mut p.meter_bed),
        ("data.meter_track", &mut p.meter_track),
        ("data.meter_ok", &mut p.meter_ok),
        ("data.meter_warn", &mut p.meter_warn),
        ("data.meter_hot", &mut p.meter_hot),
        ("data.meter_hold", &mut p.meter_hold),
        ("data.meter_peak", &mut p.meter_peak),
    ];
    for (k, slot) in fields {
        if let Some(v) = c(k) {
            *slot = v;
        }
    }
    p
}

/// The palette painters read: the active theme's, else `BUILTIN`.
/// The themable painter sites (ui.rs, ui/igraph_view.rs, fxgui.rs, ...)
/// read it; only [`set_active_palette`] writes it.
pub fn active_palette() -> Palette {
    ACTIVE.with(|a| a.borrow().as_ref().map_or(Palette::BUILTIN, |x| x.palette))
}

/// Did the active theme supply this `chrome.*` key itself?
fn active_supplied(key: &str) -> Option<Palette> {
    ACTIVE.with(|a| {
        a.borrow()
            .as_ref()
            .filter(|x| x.supplied.contains(&key))
            .map(|x| x.palette)
    })
}

/// WCAG 2.x relative luminance (sRGB-linearized, alpha ignored) — the ONE
/// luminance formula behind [`contrast_ratio`] and the v390 spectrum-ramp
/// monotonicity rule (`data.spec_lo < spec_mid < spec_hi`).
pub fn rel_luminance(c: Color32) -> f32 {
    let lin = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG 2.x contrast ratio between two opaque colors
/// ((L1+0.05)/(L2+0.05), sRGB-linearized; alpha is ignored). The ONE
/// luminance-level formula: law 8's 3:1 floor reaches it through
/// [`composited_contrast_ratio`] (which folds in the alpha a translucent
/// tone actually paints with), and the v280 pins + the user-facing
/// `contrast()` theme expression call it directly.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let (l1, l2) = (rel_luminance(a), rel_luminance(b));
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// The contrast ratio law 8's floor MUST measure: a translucent `fg` paints
/// COMPOSITED over its opaque `bg`, so the floor judges the pixel the screen
/// actually shows. egui 0.36 `Color32` stores PREMULTIPLIED alpha
/// (`from_rgba_unmultiplied` converts at construction — ecolor 0.36.2), so
/// the source-over blend on the stored color is `fg + bg*(1-a)` per channel
/// (the unmultiplied-space form `fg*a + bg*(1-a)` with fg already folded in).
/// A fully opaque `fg` (alpha 255) short-circuits to [`contrast_ratio`],
/// byte-identical.
///
/// (card t_4c2d282a: law 8 was bypassed by one documented function. Color32
/// stores PREMULTIPLIED alpha, so the alpha-blind check on stored bytes is
/// CONSERVATIVE on dark surfaces but PERMISSIVE on light ones: dark text
/// `alpha(#1b1c20, 0.2)` on a light panel stores (5,6,6), the raw floor passes
/// it at ~16.9:1, yet the pixel it paints measures ~1.5:1. All THREE law-8
/// floor sites measure through this: the resolver token pairs, the overlay
/// row-21 text floor, and `ensure_contrast`'s acceptance check.)
pub fn composited_contrast_ratio(fg: Color32, bg: Color32) -> f32 {
    let a = fg.a() as f32 / 255.0;
    if a >= 1.0 {
        return contrast_ratio(fg, bg);
    }
    let over = |f: u8, b: u8| (f as f32 + b as f32 * (1.0 - a)).round() as u8;
    let comp = Color32::from_rgb(
        over(fg.r(), bg.r()),
        over(fg.g(), bg.g()),
        over(fg.b(), bg.b()),
    );
    contrast_ratio(comp, bg)
}

/// v317 (card t_ec6abdf8): the LIGHT builtin/base visuals. Identical to
/// `Visuals::light()` except `weak_text_alpha` 0.6 -> 0.75: egui's default
/// dims gray80 text to gray147 on the gray248 panel (2.89:1) and gray174 on
/// the gray230 button (2.1:1) — below law 8's 3:1 floor. At 0.75 every
/// `.weak()` caption (rack hints, strip counter, version row) measures
/// 4.0:1 on the panel / 3.7:1 on a button / 3.5:1 on a hovered button
/// (pin `v317_light_theme_tones_clear_the_3to1_floor`). The ONE home — the
/// theme seam, `Base::Light` and the legacy no-theme path all call it;
/// dark visuals are untouched (law 9).
pub(crate) fn light_visuals() -> Visuals {
    let mut v = Visuals::light();
    v.weak_text_alpha = 0.75;
    v
}

/// The DARK builtin/base visuals: identical to `Visuals::dark()` except
/// `weak_text_alpha` 0.6 -> 0.85 (card t_6daab3c7). egui's default dims
/// gray140 text to (84,84,84)@0.6, which composites on the dialog window fill
/// (27,27,27) to 2.70:1 - below law 8's 3:1 floor for EVERY `.weak()` caption.
/// At 0.85 the tone measures 4.07:1 vs window_fill AND panel_fill, >=3:1 on the 9% strip tint of every swatch (pin
/// `v1037_dialog_note_tone_is_the_shared_weak_tone`). Paint-only; the ONE home
/// for dark visuals (theme seam, `Base::Dark`, legacy no-theme path).
pub(crate) const DARK_WEAK_TEXT_ALPHA: f32 = 0.85;
pub(crate) fn dark_visuals() -> Visuals {
    let mut v = Visuals::dark();
    v.weak_text_alpha = DARK_WEAK_TEXT_ALPHA;
    v
}

/// v317: the piano-roll preview button's two states, hoisted from ui.rs
/// literals (values byte-frozen; idle green / running red). Painters read
/// them through [`legible`] so light visuals stay >= 3:1.
pub(crate) const PREVIEW_GO: Color32 = Color32::from_rgb(120, 220, 160);
pub(crate) const PREVIEW_STOP: Color32 = Color32::from_rgb(240, 110, 90);

/// v317: dark-mode idle tone of top-bar glyph icons (the hamburger) — moved
/// here from a ui.rs literal, value byte-frozen (law 9).
pub(crate) const ICON_IDLE: Color32 = Color32::from_rgb(200, 200, 205);

/// v317: tone of a top-bar glyph icon (the hamburger's three bars). DARK keeps
/// the historical pair byte-for-byte (idle `ICON_IDLE`, hover unchanged,
/// active WHITE); LIGHT follows the visuals — idle = the normal text colour
/// (gray80 on gray248 = 6.7:1), hover/active = the hovered/strong text
/// colour (black, 17.5:1) — so the glyph can no longer vanish on the light
/// panel (the old fixed gray200 measured 1.57:1).
pub(crate) fn icon_tone(v: &Visuals, hovered: bool, active: bool) -> Color32 {
    if v.dark_mode {
        if active {
            Color32::WHITE
        } else {
            ICON_IDLE
        }
    } else if active {
        v.strong_text_color()
    } else if hovered {
        v.widgets.hovered.fg_stroke.color
    } else {
        v.widgets.noninteractive.fg_stroke.color
    }
}

/// A labeled vector icon in the existing button chrome, on one square
/// interact-height cell; the caller supplies only the glyph geometry.
/// `selected` (v1121, toggle actions such as Rack) adds the existing
/// selected-button fill, the `icon_tone` active tone and a toggled
/// accessibility flag - distinct from disabled and hidden.
pub(crate) fn square_icon_toggle(
    ui: &mut Ui, label: &str, selected: bool, hover: impl FnOnce(&mut Ui),
    paint: impl FnOnce(&Painter, Rect, Stroke),
) -> Response {
    let size = egui::Vec2::splat(ui.spacing().interact_size.y);
    let response = ui.add(egui::Button::new(()).min_size(size).selected(selected));
    let response = if response.enabled() {
        response.on_hover_ui(hover)
    } else {
        response.on_disabled_hover_ui(hover)
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, response.enabled(), selected, label)
    });
    if ui.is_rect_visible(response.rect) {
        let tone = icon_tone(ui.visuals(), response.hovered(), selected || response.is_pointer_button_down_on());
        paint(ui.painter(), response.rect, Stroke::new(1.0, legible(ui.visuals(), tone)));
    }
    response
}

/// v1370: the magnifier glyph for [`square_icon_toggle`] (the default fonts
/// have none).
pub(crate) fn paint_search_glyph(p: &Painter, r: Rect, s: Stroke) {
    let u = r.height() / 18.0;
    let c = r.center() - egui::vec2(1.5, 1.5) * u;
    p.circle_stroke(c, 4.0 * u, s);
    p.line_segment([c + egui::vec2(2.8, 2.8) * u, c + egui::vec2(6.5, 6.5) * u], s);
}

/// v317 (card t_ec6abdf8): theme-resolve a fixed dark-tuned TONE so it
/// clears law 8's 3:1 floor on a LIGHT surface. Dark visuals return `tone`
/// UNCHANGED (law 9: the dark palette is byte-identical, including its known
/// sub-3 captions). Light visuals darken the tone toward black — hue kept,
/// bisected to the smallest step that reaches `LEGIBLE_TARGET` (3.1, a hair
/// over the floor so rounding never lands under it) against EVERY light
/// surface a tone can sit on: the panel, the window, a button and a hovered
/// button. A tone that already clears the target is returned as is.
pub(crate) fn legible(v: &Visuals, tone: Color32) -> Color32 {
    legible_faded(v, tone, 1.0)
}

/// [`legible`] for text painted inside `ui.disable()`d scope, where egui
/// fades the whole painter by `fade` (= `disabled_alpha`): the button fill
/// fades toward the panel and the text toward that faded fill, so the
/// contrast that counts is of the EFFECTIVE colours. `fade == 1.0` is plain
/// `legible`.
pub(crate) fn legible_faded(v: &Visuals, tone: Color32, fade: f32) -> Color32 {
    const LEGIBLE_TARGET: f32 = 3.1;
    if v.dark_mode {
        return tone;
    }
    let panel = v.panel_fill;
    let surfaces = [
        v.panel_fill,
        v.window_fill,
        v.widgets.inactive.weak_bg_fill,
        v.widgets.hovered.weak_bg_fill,
    ];
    let ok = |c: Color32| {
        surfaces.iter().all(|&s| {
            let eff_s = if fade < 1.0 { panel.lerp_to_gamma(s, fade) } else { s };
            let eff_t = if fade < 1.0 { eff_s.lerp_to_gamma(c, fade) } else { c };
            contrast_ratio(eff_t, eff_s) >= LEGIBLE_TARGET
                && contrast_ratio(eff_t, panel) >= LEGIBLE_TARGET
        })
    };
    if ok(tone) {
        return tone;
    }
    let at = |t: f32| tone.lerp_to_gamma(Color32::BLACK, t);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..8 {
        let mid = (lo + hi) * 0.5;
        if ok(at(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    at(hi)
}

/// Theme-resolved kit chrome for the bridge widgets. Dark mode returns
/// the historical constants byte-for-byte (pins freeze them); light mode
/// derives from the active egui `Visuals`, so a light-themed host never
/// paints gray-170 captions or dark knob blobs onto white panels. An
/// installed theme overlays ONLY the keys it supplied (THEME-2).
pub(crate) struct Kit {
    /// Knob face fill, idle / hovered-or-dragged.
    pub knob_fill: Color32,
    pub knob_fill_hover: Color32,
    /// Knob ring stroke, idle / hovered-or-dragged.
    pub ring: Color32,
    pub ring_hover: Color32,
    /// Caption label text.
    pub text: Color32,
    /// Accent role (needle, live-value readout).
    pub accent: Color32,
}

impl Kit {
    pub(crate) fn of(v: &Visuals) -> Kit {
        let mut k = if v.dark_mode {
            let b = Palette::BUILTIN;
            Kit {
                knob_fill: b.knob_fill,
                knob_fill_hover: b.knob_fill_hover,
                ring: b.knob_ring,
                ring_hover: b.knob_ring_hover,
                text: b.text,
                accent: b.accent,
            }
        } else {
            // Light theme: the knob is a slightly-shaded disc on the
            // panel, the ring reads as its outline, captions use egui's
            // own text colors, and the accent follows egui's link blue so
            // the bridge matches the host window it sits in.
            Kit {
                knob_fill: Color32::from_gray(214),
                knob_fill_hover: Color32::from_gray(198),
                ring: Color32::from_gray(120),
                ring_hover: Color32::from_gray(60),
                text: v.weak_text_color(),
                accent: v.hyperlink_color,
            }
        };
        if let Some(p) = active_supplied("chrome.accent") {
            k.accent = p.accent;
        }
        if let Some(p) = active_supplied("chrome.text") {
            k.text = p.text;
        }
        if let Some(p) = active_supplied("chrome.knob_fill") {
            k.knob_fill = p.knob_fill;
        }
        if let Some(p) = active_supplied("chrome.knob_fill_hover") {
            k.knob_fill_hover = p.knob_fill_hover;
        }
        if let Some(p) = active_supplied("chrome.knob_ring") {
            k.ring = p.knob_ring;
        }
        if let Some(p) = active_supplied("chrome.knob_ring_hover") {
            k.ring_hover = p.knob_ring_hover;
        }
        k
    }
}

// ---------------------------------------------------------------------------
// v87 (TS-013): truncated-row detection — the ONE measurement home.
//
// A row counts as truncated only when its painted label actually loses
// glyphs: it runs past the container's right clip edge (a long unbreakable
// token — the v76 "70-char space-less filename" class), or wrapped rows
// exceed a FIXED row height (the ♪ picker's `add_sized([w, 24])` class).
// Never guess truncation from character counts, and never attach a
// full-identity tooltip to a row that is not truncated (TS-013).
// ---------------------------------------------------------------------------

/// Post-paint right-overflow test: the row painted wider than the enclosing
/// clip allows, so its tail is silently cropped by the container.
pub(crate) fn row_clipped(resp: &Response, ui: &Ui) -> bool {
    resp.rect.max.x > ui.clip_rect().max.x + 0.5
}

/// Pre-paint test for a row that will lay its label out inside
/// `avail_w` (and an optional fixed height `max_h`): is `text` truncated?
/// With `max_h` the row WRAPS: clipped means taller than the fixed row
/// (wrapped rows vanish below the clip; or a single glyph can't fit the
/// width). Without `max_h` the caller truncates to ONE line (the
/// combo-button class, v252): clipped means the label's natural
/// one-line width exceeds `avail_w`. Text that fits, or wraps into
/// fully-visible space, is NOT truncated: no tooltip grows for
/// it (TS-013 negative polarity).
///
/// v244 (opt-sweep #6): callers are per-row per-frame list paints, and
/// egui's OWN galley cache is flushed by every `begin_pass` (only
/// used-this-frame entries survive), so a naive probe re-shapes the label
/// EVERY frame. The verdict — a pure function of (text, resolved FontId,
/// avail_w, max_h, pixels_per_point) — therefore gets a cross-frame memo
/// in egui's per-Context store: steady frames pay a hash + field compare,
/// zero allocations. Bounded direct-mapped slots: key collisions and
/// resize sweeps simply evict (overwrite), never grow memory. Verdict
/// semantics are byte-identical to the pre-memo path (misses run the
/// unchanged `label_clipped_measure`).
pub(crate) fn label_clipped(ui: &Ui, text: &str, avail_w: f32, style: TextStyle, max_h: Option<f32>) -> bool {
    let fid = style.resolve(ui.style());
    // Correctness guard for the memo: an edo pack family can be RELOADED
    // at runtime (apply_edo_fonts: same FontId, different font bytes →
    // different metrics), so only the compile-time-CONSTANT enum families
    // (what every production call site resolves to — nothing writes
    // `style.text_styles`) may ever serve a cached verdict. A Name family
    // always re-measures.
    if matches!(fid.family, egui::FontFamily::Name(_)) {
        return label_clipped_measure(ui, text, avail_w, &fid, max_h);
    }
    let w_bits = avail_w.to_bits();
    // u32::MAX = the None sentinel; a real max_h would have to be the
    // f32 pattern 0xFFFFFFFF (-NaN), which is not a row height.
    let h_bits = max_h.map_or(u32::MAX, f32::to_bits);
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let slot = (clip_key_hash(text, &fid, w_bits, h_bits, ppp_bits) % LABEL_CLIP_SLOTS as u64) as usize;
    let raw = egui::util::id_type_map::RawKey::new::<LabelClipMemo>(egui::Id::new(LABEL_CLIP_MEMO));
    // Hit path: zero allocations — borrow the memo, compare every key
    // field EXACTLY (the hash only picks the slot; a collision misses).
    let hit = ui.ctx().data(|d| {
        d.get_temp_raw(raw)
            .and_then(|b| b.downcast_ref::<LabelClipMemo>())
            .and_then(|m| m.slots.get(slot)?.as_ref())
            .filter(|e| {
                e.text == text
                    && e.font == fid
                    && e.w_bits == w_bits
                    && e.h_bits == h_bits
                    && e.ppp_bits == ppp_bits
            })
            .map(|e| e.clipped)
    });
    if let Some(clipped) = hit {
        return clipped;
    }
    let verdict = label_clipped_measure(ui, text, avail_w, &fid, max_h);
    ui.ctx().data_mut(|d| {
        let m = d.get_temp_mut_or_insert_with::<LabelClipMemo>(egui::Id::new(LABEL_CLIP_MEMO), LabelClipMemo::default);
        if m.slots.is_empty() {
            m.slots.resize_with(LABEL_CLIP_SLOTS, || None);
        }
        m.slots[slot] = Some(LabelClipEntry {
            text: text.to_string(),
            font: fid.clone(),
            w_bits,
            h_bits,
            ppp_bits,
            clipped: verdict,
        });
    });
    verdict
}

/// The ONE layout fallback behind the memo. v252 (TS-013 GAP) splits the
/// two clip axes by what the calling widget ACTUALLY does with overflow:
/// - `max_h = Some` (fixed-height row, e.g. the ♪ picker's 24 px buttons):
///   unchanged v87 probe — wrap-enabled full `layout_job`, String alloc
///   included; the live arm is the height (wrapped tail hides below the
///   row), the width arm still catches the single-glyph-exceeds-slot class.
/// - `max_h = None` (single-line combo-button text slot): the OLD probe
///   was structurally dead — the SIMPLE wrapped job carries
///   `overflow_character: Some('\u{2026}')` and egui 0.36's line breaker
///   SPLITS over-long words into fitting rows, so no row ever exceeds
///   `avail_w` by more than a lone glyph (measured v252: a 60-char token
///   @ 8 px became 57 single-char rows). Combo buttons lay their selected
///   text with `TextWrapping::truncate_at_width(w)` — one line, '…' — so
///   the verdict measures THAT axis: lay the label out single-line with no
///   width bound and compare its natural width to the slot.
fn label_clipped_measure(ui: &Ui, text: &str, avail_w: f32, fid: &FontId, max_h: Option<f32>) -> bool {
    let col = ui.visuals().widgets.noninteractive.fg_stroke.color;
    ui.ctx().fonts_mut(|fb| match max_h {
        None => {
            // Clipped iff a truncate_at_width(avail_w) layout would drop
            // the ellipsis: natural one-line width past the slot.
            let mut j = egui::epaint::text::LayoutJob::simple(
                text.to_string(),
                fid.clone(),
                col,
                f32::INFINITY,
            );
            j.wrap.max_rows = 1;
            fb.layout_job(j).size().x > avail_w + 0.5
        }
        Some(hmax) => {
            let j =
                egui::epaint::text::LayoutJob::simple(text.to_string(), fid.clone(), col, avail_w);
            let g = fb.layout_job(j);
            g.rows.iter().any(|pr| pr.row.size.x > avail_w + 0.5) || g.size().y > hmax + 1.0
        }
    })
}

const LABEL_CLIP_SLOTS: usize = 256;
const LABEL_CLIP_MEMO: &str = "slooper/kit/label_clipped/memo/v244";

#[derive(Clone)]
struct LabelClipEntry {
    text: String,
    font: FontId,
    w_bits: u32,
    h_bits: u32,
    ppp_bits: u32,
    clipped: bool,
}

#[derive(Clone, Default)]
struct LabelClipMemo {
    slots: Vec<Option<LabelClipEntry>>,
}

/// Slot picker only — the entry's fields are compared exactly before a
/// cached verdict is trusted, so hasher collisions CANNOT leak verdicts.
fn clip_key_hash(text: &str, font: &FontId, w_bits: u32, h_bits: u32, ppp_bits: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    font.hash(&mut h);
    w_bits.hash(&mut h);
    h_bits.hash(&mut h);
    ppp_bits.hash(&mut h);
    h.finish()
}

/// v282 (card t_68076090): memoized natural single-line galley width for
/// text a layout DECISION compares against a rect (the spectrum caption
/// yield reads two of them per frame). Same v244 lesson as
/// [`label_clipped`]: egui's galley cache is flushed by every `begin_pass`
/// (only used-this-frame entries survive), so a naive probe re-shapes the
/// label EVERY frame and pays a String alloc per call — the width is a
/// pure function of (text, FontId, pixels_per_point) and gets the same
/// cross-frame memo: steady frames pay a hash + field compare, zero
/// allocations. Bounded direct-mapped slots: key collisions and resize
/// sweeps simply evict (overwrite), never grow memory. The miss path is
/// the unchanged single-line `layout_job` probe (color-invariant: the
/// verdict never reads color).
pub(crate) fn text_width(ui: &Ui, text: &str, fid: &FontId) -> f32 {
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let slot = (text_w_hash(text, fid, ppp_bits) % TEXT_W_SLOTS as u64) as usize;
    let raw = egui::util::id_type_map::RawKey::new::<TextWMemo>(egui::Id::new(TEXT_W_MEMO));
    // Hit path: zero allocations — borrow the memo, compare every key
    // field EXACTLY (the hash only picks the slot; a collision misses).
    let hit = ui.ctx().data(|d| {
        d.get_temp_raw(raw)
            .and_then(|b| b.downcast_ref::<TextWMemo>())
            .and_then(|m| m.slots.get(slot)?.as_ref())
            .filter(|e| e.text == text && e.font == *fid && e.ppp_bits == ppp_bits)
            .map(|e| e.w)
    });
    if let Some(w) = hit {
        return w;
    }
    let w = ui.ctx().fonts_mut(|fb| {
        let j = egui::epaint::text::LayoutJob::simple(
            text.to_string(),
            fid.clone(),
            egui::Color32::PLACEHOLDER,
            f32::INFINITY,
        );
        fb.layout_job(j).size().x
    });
    ui.ctx().data_mut(|d| {
        let m = d.get_temp_mut_or_insert_with::<TextWMemo>(
            egui::Id::new(TEXT_W_MEMO),
            TextWMemo::default,
        );
        if m.slots.is_empty() {
            m.slots.resize_with(TEXT_W_SLOTS, || None);
        }
        m.slots[slot] = Some(TextWEntry {
            text: text.to_string(),
            font: fid.clone(),
            ppp_bits,
            w,
        });
    });
    w
}

const TEXT_W_SLOTS: usize = 32;
const TEXT_W_MEMO: &str = "slooper/kit/text_width/memo/v282";

#[derive(Clone)]
struct TextWEntry {
    text: String,
    font: FontId,
    ppp_bits: u32,
    w: f32,
}

#[derive(Clone, Default)]
struct TextWMemo {
    slots: Vec<Option<TextWEntry>>,
}

/// Slot picker only — the entry's fields are compared exactly before a
/// cached width is trusted, so hasher collisions CANNOT leak widths.
fn text_w_hash(text: &str, font: &FontId, ppp_bits: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    font.hash(&mut h);
    ppp_bits.hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------------------
// v152 (t_5bd4fc33): the ONE armed-popup dismissal predicate.
//
// Three ad-hoc popup windows (automation value menu, command palette,
// window-slot menu) each hand-rolled the same "armed && click outside the
// rect" dismissal check, and the copies immediately drifted (palette keyed
// no Escape and forgave 6 px; the other two keyed Escape at 4 px). One
// predicate now; the per-surface differences are EXPLICIT parameters, never
// silent divergence.
//
// Contract (byte-identical to the three former copies):
//   - `armed` gates everything: on the frame that OPENED a menu, the press
//     that opened it must not also count as the click-away (all three
//     surfaces keep an `*_armed` field for this one-frame exclusion).
//   - A fresh primary press, secondary press, or (when `escape` is set) the
//     Escape key dismisses — Escape evaluated THIRD to preserve the
//     short-circuit order of the originals.
//   - "Outside" = the pointer hover position (fallback: the rect center, so
//     an Escape with no known hover never dismisses on its own) is not
//     inside rect.expand(pad) — the pad forgives the window border/shadow.
//
// Surfaces that own a DIFFERENT Escape close (the command palette closes
// unconditionally on Escape, modal: the query box owns typing, not gated by
// armed) pass `escape = false` — the key is consumed upstream and a second
// dismissal there would double-fire with different semantics.
// ---------------------------------------------------------------------------

/// `armed && (primary-click | secondary-click | (escape && Escape))` with the
/// hover point OUTSIDE `rect.expand(pad)` — see the section doc for the law.
pub(crate) fn armed_outside_click(ui: &Ui, armed: bool, rect: Rect, pad: f32, escape: bool) -> bool {
    armed
        && ui.ctx().input(|i| {
            (i.pointer.button_clicked(PointerButton::Primary)
                || i.pointer.button_clicked(PointerButton::Secondary)
                || (escape && i.key_pressed(Key::Escape)))
                && !rect
                    .expand(pad)
                    .contains(i.pointer.hover_pos().unwrap_or(rect.center()))
        })
}

// ---------------------------------------------------------------------------
// v170 (card t_3d0dfae8): the STANDARD confirm dialog — the ONE pattern
// for "are you sure?" popups.
//
// Before v170 every destructive confirmation hand-rolled its own
// egui::Window, copy and button row (`proj_confirm`, `rack_confirm_del`),
// so behavior drifted between surfaces and "don't ask me again" had
// nowhere to live. Rule going forward: every UX confirmation builds a
// `ConfirmAsk` (title, body, confirm label, optional *Never warn again*
// checkbox) and renders it through `confirm()`. The checkbox state is
// bound to a NAMED persisted Config key by the CALLER (kit has no App
// access — the helper stays stateless, like `armed_outside_click`
// above); the caller owns the pending request between frames and the
// persistence on confirm. First adopter: the child-track removal gate
// (App::request_lane_removal in ui.rs).
//
// Contract:
//   - Opens centered, non-collapsible, non-resizable. Only an outside
//     title-bar drop transfers the question to its own native window.
//   - Cancel is the safe default: the Cancel button OR an Escape key
//     press anywhere returns `No`; nothing else is touched.
//   - `never_warn_label = Some(..)` paints the checkbox UNCHECKED by
//     default; only the CONFIRM path may persist it (Checked + Cancel
//     persists nothing).
//   - The Yes/No verdict fires EXACTLY ONCE: the caller drops (or
//     persists) the pending request as soon as `confirm()` resolves.
// ---------------------------------------------------------------------------

/// Initial native geometry for both panels and dialogs. Don't follow the
/// root after handoff; on Wayland leave placement to the compositor.
#[derive(Clone, Copy)]
pub(crate) struct NativeHost {
    position: Option<egui::Pos2>,
    size: egui::Vec2,
}

impl NativeHost {
    pub(crate) fn new(ctx: &egui::Context, drop: Option<egui::Pos2>, size: egui::Vec2) -> Self {
        let position = drop.and_then(|p| ctx.input(|i| i.viewport().inner_rect.map(|r| r.min + p.to_vec2())));
        Self { position, size }
    }

    pub(crate) fn builder(self, title: impl Into<String>) -> egui::ViewportBuilder {
        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_active(true)
            .with_inner_size(self.size);
        match self.position {
            Some(p) => builder.with_position(p),
            None => builder,
        }
    }
}

/// One pending standard confirmation. `kind` is the stable window-id
/// source — one stable value per popup KIND, not per open.
pub(crate) struct ConfirmAsk {
    /// Stable machine id for this popup kind (window id source).
    pub kind: &'static str,
    /// Window title.
    pub title: &'static str,
    /// Primary copy: WHAT IS LOST (plain label).
    pub body: String,
    /// Secondary copy: WHAT SURVIVES (weak type). Optional.
    pub note: Option<String>,
    /// Destructive action button label, e.g. "Remove", "Delete".
    pub confirm_label: &'static str,
    /// v181 (TS-025): optional escape-hatch button between the confirm
    /// and Cancel slots — for confirmations where the safe path is a
    /// THIRD action, e.g. "Save current & load" on the project-load
    /// gate. Some(label) paints it; the verdict is `Confirm::Alt`.
    pub alt_label: Option<&'static str>,
    /// Hover copy for the Alt slot (dynamic — may name the file the
    /// hatch writes). Only read when `alt_label` is Some.
    pub alt_hover: Option<String>,
    /// Some(text) draws a Never-warn checkbox with this label;
    /// None = a plain confirm/cancel pair.
    pub never_warn_label: Option<&'static str>,
    /// Cross-frame checkbox state. The caller seeds it false per open and
    /// persists it (into its named Config key) only on `Confirm::Yes`.
    pub never_warn: bool,
}

/// One-frame verdict from `confirm()`.
pub(crate) enum Confirm {
    /// Still open — the caller keeps the pending request.
    Open,
    /// Destructive action accepted (read `ask.never_warn` NOW).
    Yes,
    /// v181: the escape-hatch button was pressed (read `ask.alt_label`
    /// for which hatch). Fires exactly once, like the other verdicts.
    Alt,
    /// Cancelled — button, window close, or Escape. Safe default.
    No,
}

/// Render one frame of the standard confirmation (see the section doc
/// for the law). Returns the verdict; `Open` keeps the dialog up.
pub(crate) fn confirm(ui: &Ui, ask: &mut ConfirmAsk) -> Confirm {
    confirm_with(ui, ask, |_| {})
}

/// [`confirm`] with `detail` drawn between the body and the note.
pub(crate) fn confirm_with(ui: &Ui, ask: &mut ConfirmAsk, mut detail: impl FnMut(&mut Ui)) -> Confirm {
    let ctx = ui.ctx();
    let id = egui::Id::new(("v170-confirm", ask.kind));
    let title = ask.title;
    let mut verdict = Confirm::Open;
    let mut body = |ui: &mut Ui| {
        ui.label(&ask.body);
        detail(ui);
        if let Some(note) = &ask.note {
            ui.label(egui::RichText::new(note.clone()).weak().small());
        }
        if let Some(label) = ask.never_warn_label {
            ui.checkbox(&mut ask.never_warn, label);
        }
        ui.separator();
        ui.horizontal(|ui| {
            // These are in the undo history.
            let hover = match ask.kind {
                "sample_reset" | "env_apply_all" | "bindings_reset" | "lane_rm" => "do it now",
                "script_run" => "run it on the open project",
                _ => "do it now \u{2014} this cannot be undone",
            };
            if dialog_primary(ui, ask.confirm_label, hover)
                .clicked()
            {
                verdict = Confirm::Yes;
            }
            // v181: optional escape hatch between the destructive
            // button and Cancel — same slot law, same chrome.
            if let Some(alt) = ask.alt_label {
                let resp = ui.button(alt);
                let resp = match ask.alt_hover.as_deref() {
                    Some(h) => resp.on_hover_text(h),
                    None => resp,
                };
                if resp.clicked() {
                    verdict = Confirm::Alt;
                }
            }
            if ui
                .button("Cancel")
                .on_hover_text("go back \u{2014} nothing changes")
                .clicked()
            {
                verdict = Confirm::No;
            }
        });
    };

    // Keep a modal hit target in the owner even when the only copy of
    // the question is on another display. No extra chrome or dimming.
    let shield = id.with("backdrop");
    let backdrop = egui::Modal::new(shield)
        .backdrop_color(Color32::TRANSPARENT)
        .frame(egui::Frame::NONE)
        .show(ctx, |_| {});
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    if let Some(host) = ctx.data(|d| d.get_temp::<NativeHost>(id)) {
        let child = egui::ViewportId::from_hash_of(id);
        if backdrop.backdrop_response.clicked() {
            ctx.send_viewport_cmd_to(child, egui::ViewportCommand::Focus);
        }
        let mut cancel = escape;
        ctx.show_viewport_immediate(child, host.builder(title).with_resizable(false), |ui, _| {
            cancel |= ui.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape));
            if !cancel {
                let frame = egui::Frame::central_panel(ui.style())
                    .inner_margin(ui.spacing().window_margin).fill(ui.visuals().window_fill());
                egui::CentralPanel::default().frame(frame).show(ui, &mut body);
            }
        });
        if cancel {
            verdict = Confirm::No;
        }
        if !matches!(verdict, Confirm::Open) {
            ctx.data_mut(|d| d.remove::<NativeHost>(id));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    } else if escape {
        return Confirm::No;
    } else {
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        ctx.set_sublayer(backdrop.response.layer_id, layer);
        let mut window = egui::Window::new(title).id(id).order(layer.order)
            .pivot(egui::Align2::CENTER_CENTER)
            .drag_area(egui::WindowDrag::TitleBar)
            .collapsible(false).resizable(false);
        if !ctx.memory(|m| m.areas().visible_last_frame(&layer)) {
            window = window.current_pos(ctx.content_rect().center());
        }
        let shown = window.show(ctx, body);
        // Use egui's actual title hit, not a second overlapping drag widget.
        let drop = ctx.pointer_interact_pos().filter(|&p| !ctx.input(|i| i.viewport_rect().contains(p)));
        let bar = ctx.read_response(id.with("__title_click"))
            .filter(|r| r.drag_stopped_by(PointerButton::Primary));
        if let (false, Confirm::Open, Some(shown), Some(bar), Some(pt)) =
            (ctx.embed_viewports(), &verdict, shown, bar, drop)
        {
            let rect = shown.response.rect;
            let host = NativeHost::new(ctx, Some(pt - (bar.rect.center() - rect.min)), rect.size());
            ctx.data_mut(|d| d.insert_temp(id, host));
            ctx.request_repaint();
        }
    }
    verdict
}

/// v209 (card t_f3198621): the ONE destination stroke for drag-move drop
/// targets. While a move drag is in flight, untouched candidate rows paint
/// NOTHING (the retired paint-all pattern bordered every folder in ACCENT,
/// so the real destination was unknowable mid-pick); only the row that will
/// actually receive the drop wears this — and callers gate on the SAME
/// `contains_pointer()` rect their release handler uses, so paint == landing
/// by construction. `DND_DEST_STROKE` distinguishes it from the retired 1px
/// candidate border and the 1.2px marquee band.
pub(crate) const DND_DEST_STROKE: f32 = 2.0;
pub(crate) fn dnd_destination(painter: &Painter, rect: Rect) {
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(DND_DEST_STROKE, ACCENT),
        StrokeKind::Inside,
    );
}

/// v209: the explicit affordance beside [`dnd_destination`] — a vector
/// right-arrow (the '→' glyph is tofu in the default fonts) plus a "here"
/// label, ACCENT-tinted, ANCHORED TO THE RIGHT EDGE of `rect` (the
/// destination convention: the arrow points the drop inward). Crowded rows
/// degrade to ARROW-ONLY, and if even the arrow has no room it paints
/// NOTHING rather than covering the row's own content.
pub(crate) fn dnd_here_hint(painter: &Painter, rect: Rect) {
    let galley = painter.layout_no_wrap("here".to_owned(), FontId::proportional(10.0), ACCENT);
    let total = galley.size().x + 12.0; // arrow (6) + gap (6)
    let roomy = rect.width() >= total + 4.0;
    if !roomy && rect.width() < 14.0 {
        return;
    }
    let cy = rect.center().y;
    let x0 = if roomy {
        rect.max.x - 6.0 - total
    } else {
        rect.max.x - 12.0
    };
    painter.add(Shape::convex_polygon(
        vec![
            egui::pos2(x0, cy - 3.5),
            egui::pos2(x0, cy + 3.5),
            egui::pos2(x0 + 6.0, cy),
        ],
        ACCENT,
        Stroke::NONE,
    ));
    if roomy {
        painter.galley(egui::pos2(x0 + 9.0, cy), galley, ACCENT);
    }
}

/// v220 (card t_b15d5f14): the OS-file drop arm — a file-manager drag
/// hovering the window (winit feeds `raw.hovered_files`). True while any
/// such file hovers; drop sites arm their OS affordance on this instead
/// of the inner-app `DragAndDrop::has_payload_of_type` gate, so the two
/// payload arms keep distinct paint (solid frame = inner-app move,
/// dashed = incoming file; v54 token law: no new color for this —
/// red is error-only, and the dash carries the arm).
pub(crate) fn dnd_os_armed(ctx: &egui::Context) -> bool {
    ctx.input(|i| !i.raw.hovered_files.is_empty())
}

/// Dash length of the OS-file destination frame (v220).
pub(crate) const DND_OS_DASH: f32 = 5.0;

/// v220: OS-file variant of [`dnd_destination`] — the SAME destination
/// geometry and ACCENT weight, dashed, so an incoming file-manager drag
/// reads as "an external file lands here" rather than an inner-app move.
/// Like the solid variant, callers gate on the SAME rect their OS landing
/// hit-test uses (pointer hover position against the row rect), so paint
/// == landing by construction. The [`dnd_here_hint`] stays rack-only by
/// design: the v220 surfaces (kit pad rows, sampler-map lanes/keys) all
/// carry controls or geometry at the right edge the hint would cover.
pub(crate) fn dnd_destination_os(painter: &Painter, rect: Rect) {
    let stroke = Stroke::new(DND_DEST_STROKE, ACCENT);
    let r = rect.shrink(DND_DEST_STROKE / 2.0);
    let pts = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    for sh in Shape::dashed_line(&pts, stroke, DND_OS_DASH, DND_OS_DASH * 0.7) {
        painter.add(sh);
    }
}

// ---------------------------------------------------------------------------
// v1320 (card t_59548fe7): tool cursors. One home for the glyph strokes, so a
// selected tool's pointer is the same drawing as its toolbar icon. Bitmaps,
// because the stock set cannot do it: Windows shows the plain arrow for
// `Cell`, and no stock shape is left free for the velocity curve.
// ---------------------------------------------------------------------------

/// Polylines of one icon, around its centre, in icon points.
pub(crate) type IconStrokes = &'static [&'static [(f32, f32)]];

/// Brush (arranger Paint): handle up-right, bristle tip down-left.
pub(crate) const BRUSH_STROKES: IconStrokes = &[
    &[(6.0, -6.0), (0.5, -0.5)],
    &[(-1.5, -1.5), (1.5, 1.5), (-1.5, 4.5), (-6.0, 6.0), (-4.5, 1.5), (-1.5, -1.5)],
];

/// Pencil (roll Paint notes), point down-left.
pub(crate) const PENCIL_STROKES: IconStrokes = &[
    &[(-5.0, 5.0), (-4.0, 1.0), (2.5, -5.5), (5.5, -2.5), (-1.0, 4.0), (-5.0, 5.0)],
    &[(0.5, -3.5), (3.5, -0.5)],
];

/// Three velocity bars under one freehand stroke (Velocity curve).
pub(crate) const VEL_CURVE_STROKES: IconStrokes = &[
    &[(-4.0, 6.0), (-4.0, 1.0)],
    &[(0.0, 6.0), (0.0, -1.0)],
    &[(4.0, 6.0), (4.0, 1.0)],
    &[(-6.0, -1.0), (-3.0, -4.0), (0.0, -5.0), (3.0, -4.0), (6.0, -1.0)],
];

/// Box-select corners with an arrow pointer (roll Select).
pub(crate) const SELECT_STROKES: IconStrokes = &[
    &[(-6.0, -3.0), (-6.0, -6.0), (-3.0, -6.0)],
    &[(1.0, -6.0), (4.0, -6.0), (4.0, -3.0)],
    &[(-6.0, 1.0), (-6.0, 4.0), (-3.0, 4.0)],
    &[(0.0, 0.0), (6.0, 2.5), (3.2, 3.4), (2.2, 6.0), (0.0, 0.0)],
];

/// Tilted eraser on a base line (roll Erase), working end down-left.
pub(crate) const ERASER_STROKES: IconStrokes = &[
    &[(-6.0, 2.0), (1.0, -5.0), (5.0, -1.0), (-2.0, 6.0), (-6.0, 2.0)],
    &[(-3.0, -1.0), (1.0, 3.0)],
    &[(1.5, 6.0), (6.0, 6.0)],
];

/// A bend between two control points (roll Pitch curve).
pub(crate) const PITCH_CURVE_STROKES: IconStrokes = &[
    &[(-6.0, 3.0), (-3.0, 3.0), (-3.0, 6.0), (-6.0, 6.0), (-6.0, 3.0)],
    &[(-3.0, 4.5), (-1.0, 3.5), (0.0, 0.0), (1.0, -3.5), (3.0, -4.5)],
    &[(3.0, -6.0), (6.0, -6.0), (6.0, -3.0), (3.0, -3.0), (3.0, -6.0)],
];

/// The curve pointer's aiming cross (the hotspot is its centre).
const AIM_STROKES: IconStrokes = &[&[(-5.0, 0.0), (5.0, 0.0)], &[(0.0, -5.0), (0.0, 5.0)]];

/// Side of the square cursor bitmap (the Windows cursor size).
const CURSOR_SIDE: usize = 32;

/// One drawing of a cursor: its strokes, where their centre lands, the scale.
type CursorLayer = (IconStrokes, (f32, f32), f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToolCursor {
    ArrangerPaint,
    RollPaint,
    VelCurve,
    RollSelect,
    RollErase,
    PitchCurve,
}

impl ToolCursor {
    /// The bitmap, built once: the integration dedupes on the `Arc` pointer.
    pub(crate) fn image(self) -> egui::CustomCursorImage {
        static IMAGES: [std::sync::OnceLock<egui::CustomCursorImage>; 6] =
            [const { std::sync::OnceLock::new() }; 6];
        IMAGES[self as usize].get_or_init(|| self.draw()).clone()
    }

    fn draw(self) -> egui::CustomCursorImage {
        let (layers, hotspot): (&[CursorLayer], [u16; 2]) = match self {
            Self::ArrangerPaint => (&[(BRUSH_STROKES, (14.0, 17.0), 1.8)], [3, 28]),
            Self::RollPaint => (&[(PENCIL_STROKES, (13.0, 18.0), 2.0)], [3, 28]),
            Self::VelCurve => (
                &[(AIM_STROKES, (8.0, 8.0), 1.2), (VEL_CURVE_STROKES, (20.5, 20.5), 1.4)],
                [8, 8],
            ),
            Self::RollSelect => (
                &[(AIM_STROKES, (8.0, 8.0), 1.2), (SELECT_STROKES, (20.5, 20.5), 1.4)],
                [8, 8],
            ),
            Self::RollErase => (&[(ERASER_STROKES, (13.0, 17.0), 1.8)], [5, 24]),
            Self::PitchCurve => (
                &[(AIM_STROKES, (8.0, 8.0), 1.2), (PITCH_CURVE_STROKES, (20.5, 20.5), 1.4)],
                [8, 8],
            ),
        };
        let mut segments = Vec::new();
        for &(strokes, (cx, cy), k) in layers {
            let at = |(x, y): (f32, f32)| egui::pos2(cx + x * k, cy + y * k);
            for line in strokes {
                segments.extend(line.windows(2).map(|e| (at(e[0]), at(e[1]))));
            }
        }
        // White ink inside a black rim reads on any surface and either theme.
        let mut rgba = Vec::with_capacity(CURSOR_SIDE * CURSOR_SIDE * 4);
        for y in 0..CURSOR_SIDE {
            for x in 0..CURSOR_SIDE {
                let p = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                let d = segments.iter().fold(f32::MAX, |d, &(a, b)| {
                    let ab = b - a;
                    let t = ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0);
                    d.min(p.distance(a + ab * t))
                });
                let ink = ((1.5 - d).clamp(0.0, 1.0) * 255.0) as u8;
                let alpha = ((2.8 - d).clamp(0.0, 1.0) * 255.0) as u8;
                rgba.extend_from_slice(&[ink, ink, ink, alpha]);
            }
        }
        egui::CustomCursorImage {
            rgba: rgba.into(),
            size: [CURSOR_SIDE as u16; 2],
            hotspot,
        }
    }
}

// ---------------------------------------------------------------------------
// v334 (card t_d06cda58): modifier-key cursor registry — the ONE mapping home.
//
// The user ask: "modifier keys which actually do something in the window the
// user is currently selected change the cursor icon to some alternate, so the
// user is aware that the functionality is different." This module owns the
// surface x modifier -> icon mapping (laws 6/7: ONE registry, kit-level);
// `ui.rs::modifier_cursor_pass` is the ONE arbiter that decides WHEN it may
// paint (claim check + focus + drag suppression). The full inventory of every
// modifier-conditioned handler site, the icon justifications, and the
// exclusions live in the card comment (t_d06cda58); the user-facing table is
// docs/USAGE.md "Modifier cursors".
//
// Icons (egui 0.36 CursorIcon set — no custom glyphs):
//   ZoomIn     ctrl/cmd+wheel time zoom (arrangement + roll); alt+wheel row
//              zoom shares it — egui has no axis-specific zoom glyph (the
//              ZoomIn/ZoomOut pair encodes wheel DIRECTION, unknowable at
//              hover time). Documented gap, not faked with a resize glyph
//              (that vocabulary belongs to the law-5 separator family).
//   AllScroll  shift+wheel horizontal pan/scroll (arrangement, mixer, mix
//              page) — one "sideways mode" meaning on all three surfaces.
//   Crosshair  automation-canvas alt (snap bypass = fine placement) — extends
//              the v38 roll vocabulary (Crosshair = precision placement).
// ---------------------------------------------------------------------------

/// v334: the surface family a held-modifier hint keys on — the surface under
/// the pointer (card req 1). Priority (most specific first) is the arbiter's:
/// PianoRoll -> Automation -> Mixer -> MixPage -> Arrangement.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ModSurface {
    /// The timeline lane area (grid_vis): ctrl/cmd+wheel = time zoom,
    /// shift+wheel = horizontal pan. Alt has NO entry here — the snap
    /// bypass lives on the curve canvas (Automation), and a clip edge shows its
    /// own stretch cursor (`lane_row`, v3710). The ruler band above
    /// keeps its own v35 owner cursor (PointingHand / ResizeHorizontal).
    Arrangement,
    /// The roll canvas (canvas_rect): ctrl/cmd+wheel = time zoom, alt+wheel
    /// = row zoom. The v38 hover modes own the grid cursor and keep winning.
    PianoRoll,
    /// The docked/floating mixer strip (mix_panel_rect): shift+wheel =
    /// horizontal scroll (the v184 MIX-SCR-1 law).
    Mixer,
    /// The mixer window's column view (v335, card t_a4c0609e):
    /// shift+wheel = horizontal scroll. The strip view shares the
    /// mapping below (the arbiter keys the view inside the panel rect).
    MixPage,
    /// The automation curve canvas (auto_canvas_rect): alt = snap bypass
    /// (freehand placement) — the precision vocabulary.
    Automation,
}

/// v334: THE registry — the only home of the surface x modifier -> cursor
/// mapping. `None` = the modifier does nothing on this surface (the arbiter
/// then leaves the cursor alone: the negative controls fall out of this).
/// Mirrors the real handlers' modifier tests: the wheel routers use
/// `(modifiers.command || modifiers.ctrl)` (`ui_root`'s wheel router and
/// `roll_pass`'s wheel loop), the mix laws use `modifiers.shift`
/// (`mixer_body` / `mix_page` wheel readers), and the automation canvas'
/// snap bypass is `modifiers.alt` (`auto_inner`'s `snap_beat`). No line
/// numbers are cited (ui.rs moves); the pins are the `v334_*` family.
pub fn modifier_cursor(
    surface: ModSurface,
    modifiers: egui::Modifiers,
) -> Option<egui::CursorIcon> {
    use egui::CursorIcon as C;
    match surface {
        ModSurface::Arrangement => {
            if modifiers.command || modifiers.ctrl {
                Some(C::ZoomIn) // wheel = timeline time zoom (ui_root router)
            } else if modifiers.shift {
                Some(C::AllScroll) // wheel = horizontal pan (ui_root router)
            } else {
                None
            }
        }
        ModSurface::PianoRoll => {
            if modifiers.command || modifiers.ctrl {
                Some(C::ZoomIn) // wheel = time zoom (roll_pass, v305 pointer-anchored)
            } else if modifiers.alt {
                // wheel = row zoom (roll_pass) — one glyph for both zoom axes;
                // egui's gap, documented above (not faked).
                Some(C::ZoomIn)
            } else {
                None
            }
        }
        ModSurface::Mixer | ModSurface::MixPage => {
            if modifiers.shift {
                Some(C::AllScroll) // wheel = horizontal scroll (mixer_body / mix_page)
            } else {
                None
            }
        }
        ModSurface::Automation => {
            if modifiers.alt {
                Some(C::Crosshair) // snap bypass = fine placement (auto_inner snap_beat)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod menu_search_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v54_kit_token_values() {
        // Frozen on purpose: pins in ui::tests filter painted shapes by
        // these colors, and the dock-ghost pins were retargeted to
        // ACCENT. Changing a value here MUST be a deliberate design
        // decision, never a drive-by edit.
        assert_eq!(ACCENT, Color32::from_rgb(150, 200, 255));
        assert_eq!(KIT_BG, Color32::from_rgb(21, 23, 28));
        assert_eq!(EDGE, Color32::from_gray(58));
        assert_eq!(TEXT, Color32::from_gray(170));
        assert_eq!(MUTED, Color32::from_gray(110));
        assert_eq!(DANGER, Color32::from_rgb(220, 120, 120));
        assert_eq!(DESTROY, Color32::from_rgb(255, 120, 120));
        assert_eq!(REC_ON, Color32::from_rgb(255, 90, 90));
        assert_eq!(WARN, Color32::from_rgb(220, 180, 120));
        assert_eq!(CLIP_LED, Color32::from_rgb(235, 60, 50));
        assert_eq!(CAPTION, Color32::from_rgb(150, 150, 158));
        assert_eq!(READOUT, Color32::from_rgb(178, 178, 186));
        assert_eq!(AUTO, Color32::from_rgb(120, 210, 140));
        assert_eq!(METER_BG, Color32::from_rgb(30, 30, 34));
        assert_eq!(METER_GREEN, Color32::from_rgb(60, 200, 90));
        assert_eq!(METER_YELLOW, Color32::from_rgb(224, 204, 70));
        assert_eq!(METER_HOT, Color32::from_rgb(232, 84, 60));
        assert_eq!(METER_TRACK, Color32::from_rgb(20, 20, 24));
        assert_eq!(METER_HOLD, Color32::from_rgb(130, 130, 138));
        assert_eq!(SPEC_BG, Color32::from_rgb(24, 24, 29));
        assert_eq!(SPEC_GRID, Color32::from_rgb(58, 58, 66));
        assert_eq!(SPEC_TXT, Color32::from_rgb(120, 120, 128));
        assert_eq!(SPEC_TRACE, Color32::from_rgb(220, 220, 220));
        assert_eq!(SPEC_PK_HOLD, Color32::from_rgb(255, 190, 80));
    }

    #[test]
    fn v1018_composited_contrast_ratio_measures_the_painted_pixel() {
        // card t_4c2d282a (law 8): a translucent tone paints COMPOSITED over
        // its surface, so the floor must judge `fg*a + bg*(1-a)`, not raw RGB.
        // The hello palette: fg #d6d8de on panel #1b1c20.
        let fg = Color32::from_rgb(0xd6, 0xd8, 0xde);
        let bg = Color32::from_rgb(0x1b, 0x1c, 0x20);
        // Opaque is byte-identical to the raw WCAG ratio (~11.95): the fix is
        // not over-broad.
        let opaque = Color32::from_rgba_unmultiplied(0xd6, 0xd8, 0xde, 255);
        let v_opaque = composited_contrast_ratio(opaque, bg);
        let v_raw = contrast_ratio(fg, bg);
        assert!(
            (v_opaque - v_raw).abs() < f32::EPSILON,
            "opaque short-circuit must be exact: {v_opaque} != {v_raw}"
        );
        assert!((v_raw - 11.95).abs() < 0.02, "raw ratio drifted: {v_raw}");
        // alpha 0.2 paints at ~1.69:1 — under the floor. (The raw check on
        // these stored premultiplied bytes judges 1.21 here: on DARK surfaces
        // the alpha-blind check is already conservative; the bypass lives on
        // LIGHT surfaces, asserted below.)
        let a20 = Color32::from_rgba_unmultiplied(0xd6, 0xd8, 0xde, 51);
        let v20 = composited_contrast_ratio(a20, bg);
        assert!((v20 - 1.69).abs() < 0.02, "alpha-0.2 composited: {v20}");
        assert!(v20 < 3.0, "the 20%-alpha tone must fall under the floor");
        // alpha 0.5 paints at ~3.97:1 — above the floor, kept.
        let a50 = Color32::from_rgba_unmultiplied(0xd6, 0xd8, 0xde, 128);
        let v50 = composited_contrast_ratio(a50, bg);
        assert!((v50 - 3.97).abs() < 0.03, "alpha-0.5 composited: {v50}");
        assert!(v50 >= 3.0, "the 50%-alpha tone clears the floor");
        // The REAL bypass (light surfaces): dark text `alpha(#1b1c20, 0.2)`
        // stores premultiplied (5,6,6); the alpha-blind check PASSES it at
        // ~16.9:1 on the light panel, while the composited pixel measures
        // ~1.5:1. The floor must reject what the raw check misses.
        let dark_txt = Color32::from_rgba_unmultiplied(0x1b, 0x1c, 0x20, 51);
        let light_panel = Color32::from_rgb(0xe8, 0xea, 0xef);
        let v_raw_light = contrast_ratio(dark_txt, light_panel);
        let v_comp_light = composited_contrast_ratio(dark_txt, light_panel);
        assert!(
            v_raw_light >= 3.0,
            "the alpha-blind check must PASS this tone (that is the bypass): {v_raw_light}"
        );
        assert!(
            (v_comp_light - 1.5).abs() < 0.06,
            "light-surface composited ratio: {v_comp_light}"
        );
        assert!(v_comp_light < 3.0, "the floor must REJECT what the raw check passed");
        // Monotone in alpha: more transparency -> lower painted contrast.
        assert!(v20 < v50 && v50 < v_opaque, "{v20} < {v50} < {v_opaque}");
    }

    #[test]
    fn v54_kit_dark_freezes_history_light_follows_visuals() {
        let dark = Kit::of(&Visuals::dark());
        // The exact knob colors the bridge painted before v54.
        assert_eq!(dark.knob_fill, Color32::from_rgb(48, 52, 60));
        assert_eq!(dark.knob_fill_hover, Color32::from_rgb(60, 64, 74));
        assert_eq!(dark.ring, Color32::from_gray(110));
        assert_eq!(dark.ring_hover, Color32::from_gray(170));
        assert_eq!(dark.text, Color32::from_gray(170));
        assert_eq!(dark.accent, ACCENT);

        let light = Kit::of(&Visuals::light());
        // Readable on white: caption + ring must be DARK, knob face LIGHT.
        let lum =
            |c: Color32| (c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114) / 1000;
        assert!(lum(light.text) < 128, "light caption must be dark");
        assert!(lum(light.ring) < 190, "light ring must read on white");
        assert!(lum(light.knob_fill) > 150, "light knob stays light");
        assert!(lum(light.accent) < 190, "light accent keeps contrast");
        // and it must actually be the theme's own colors
        let v = Visuals::light();
        assert_eq!(light.text, v.weak_text_color());
        assert_eq!(light.accent, v.hyperlink_color);
    }

    /// v317 (card t_ec6abdf8): `legible` is the identity on dark visuals
    /// (law 9) and lifts EVERY dark-tuned tone to >= 3:1 on all four light
    /// surfaces; `icon_tone`'s dark pair is frozen; `light_visuals` only
    /// changes weak_text_alpha.
    #[test]
    fn v317_legible_identity_dark_and_floor_light() {
        let (dark, light) = (Visuals::dark(), light_visuals());
        let tones = [
            WARN, REC_ON, DANGER, DESTROY, ACCENT, AUTO, CAPTION, PREVIEW_GO, PREVIEW_STOP,
            Color32::from_rgb(210, 175, 120),
            Color32::from_rgb(190, 150, 255),
            Color32::from_rgb(255, 120, 120),
        ];
        for t in tones {
            assert_eq!(legible(&dark, t), t, "dark tone {t:?} must be untouched");
            let l = legible(&light, t);
            for (n, s) in [
                ("panel", light.panel_fill),
                ("window", light.window_fill),
                ("button", light.widgets.inactive.weak_bg_fill),
                ("hovered", light.widgets.hovered.weak_bg_fill),
            ] {
                let r = contrast_ratio(l, s);
                assert!(r >= 3.0, "{t:?} -> {l:?} on {n} {s:?} = {r:.2} < 3:1");
            }
        }
        assert_eq!(icon_tone(&dark, false, false), Color32::from_rgb(200, 200, 205));
        assert_eq!(icon_tone(&dark, true, false), Color32::from_rgb(200, 200, 205));
        assert_eq!(icon_tone(&dark, false, true), Color32::WHITE);
        for (h, a) in [(false, false), (true, false), (false, true)] {
            assert!(contrast_ratio(icon_tone(&light, h, a), light.panel_fill) >= 3.0);
        }
        let mut stock = Visuals::light();
        stock.weak_text_alpha = light.weak_text_alpha;
        assert_eq!(format!("{stock:?}"), format!("{light:?}"), "only weak_text_alpha differs");
        assert_eq!(light.weak_text_alpha, 0.75);
    }

    // ---- v152: the ONE armed-popup dismissal predicate (t_5bd4fc33) ----
    //
    // Driven through a REAL egui Context: events are injected as RawInput,
    // the helper runs inside a live Area's Ui, and the verdict is read back.
    // Semantics are pinned as the UNION of the three former hand-rolled
    // copies (value/win menus: escape=true pad=4; palette: escape=false pad=6).

    /// The rect the dismissal test runs against; `probe` renders one frame
    /// with `events` injected and asks the seam for its verdict.
    fn v152_verdict(
        events: Vec<egui::Event>,
        armed: bool,
        pad: f32,
        escape: bool,
    ) -> bool {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(120.0, 80.0));
        let ctx = egui::Context::default();
        let raw = egui::RawInput { events, ..Default::default() };
        // egui 0.36: run_ui takes FnOnce(&mut Context) and returns FullOutput.
        // The FullOutput MUST be consumed — the first run installs the font
        // atlas and dropping an un-cleared TexturesDelta panics (0.36 trap).
        let mut got = false;
        let mut out = ctx.run_ui(raw, |ctx| {
            egui::Area::new(egui::Id::new("v152_probe"))
                .fixed_pos(egui::pos2(10.0, 10.0))
                .show(ctx, |ui| {
                    got = armed_outside_click(ui, armed, rect, pad, escape);
                });
        });
        out.textures_delta.clear();
        got
    }

    fn v152_click(pos: egui::Pos2, btn: egui::PointerButton) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerButton { pos, button: btn, pressed: true, modifiers: Default::default() },
            egui::Event::PointerButton { pos, button: btn, pressed: false, modifiers: Default::default() },
        ]
    }

    fn v152_escape(hover: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(hover),
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            },
        ]
    }

    const OUT: egui::Pos2 = egui::pos2(500.0, 400.0);
    const IN: egui::Pos2 = egui::pos2(140.0, 130.0);

    #[test]
    fn v152_kit_dismiss_press_semantics() {
        // A fresh press OUTSIDE (either button) dismisses; inside does not.
        assert!(v152_verdict(v152_click(OUT, egui::PointerButton::Primary), true, 4.0, true));
        assert!(v152_verdict(v152_click(OUT, egui::PointerButton::Secondary), true, 4.0, true));
        assert!(!v152_verdict(v152_click(IN, egui::PointerButton::Primary), true, 4.0, true));
        // No press this frame at all: never dismisses.
        assert!(!v152_verdict(vec![egui::Event::PointerMoved(OUT)], true, 4.0, true));
    }

    #[test]
    fn v152_kit_dismiss_armed_gate() {
        // The opening frame is EXCLUDED: same outside press, unarmed = no dismissal.
        assert!(!v152_verdict(v152_click(OUT, egui::PointerButton::Primary), false, 4.0, true));
        assert!(!v152_verdict(v152_escape(OUT), false, 4.0, true));
    }

    #[test]
    fn v152_kit_dismiss_escape_policy() {
        // escape=true (value/win menus): Escape dismisses when the hover is
        // outside; escape=false (palette shape — its Escape is an
        // unconditional global handler upstream): the key never fires here.
        assert!(v152_verdict(v152_escape(OUT), true, 4.0, true));
        assert!(!v152_verdict(v152_escape(OUT), true, 4.0, false));
        // Quirk frozen from ALL three originals: Escape AND'd with the
        // outside test — hover INSIDE the menu means no dismissal.
        assert!(!v152_verdict(v152_escape(IN), true, 4.0, true));
        // Escape with no known hover falls back to the rect center = inside.
        assert!(!v152_verdict(
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            true,
            4.0,
            true
        ));
    }

    #[test]
    fn v152_kit_dismiss_pad_knob() {
        // 5 px past the rect edge: the 4 px forgiveness (menus) is crossed
        // and dismisses; the palette's 6 px band still protects it. The pad
        // parameter IS the documented drift — a knob, not an accident.
        let near = egui::pos2(225.0, 130.0); // rect max.x = 220
        assert!(v152_verdict(v152_click(near, egui::PointerButton::Primary), true, 4.0, true));
        assert!(!v152_verdict(v152_click(near, egui::PointerButton::Primary), true, 6.0, true));
    }

    // ---- v170 (card t_3d0dfae8): the STANDARD confirm dialog ----
    //
    // Driven through a REAL egui Context like the v152 family: one frame
    // per probe, FullOutput consumed, painted galleys read back. Button
    // clicks (which need painted coordinates) are pinned end-to-end in
    // ui::tests against the real mixer strip; here the coordinate-free
    // contract — Escape, copy rendering, checkbox polarity — is frozen.

    /// Host `confirm()` over three frames (warm-up + settle + read);
    /// return (resolved?, painted galley strings of the LAST frame).
    /// The multi-frame run is load-bearing twice: fonts install only on
    /// the first `run` (0.36), and a Window spawned this frame paints its
    /// CONTENT only from the NEXT frame (frame 0 shows zero window
    /// galleys — the v82 settle family). Events feed the first real
    /// frame; a verdict there (Escape) is still captured.
    fn v170_probe(ask: &mut ConfirmAsk, events: Vec<egui::Event>) -> (bool, Vec<String>) {
        let ctx = egui::Context::default();
        // A RawInput WITHOUT screen_rect makes the viewport 0x0 and the
        // whole Ui invisible — always feed a real screen_rect.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0));
        let mut resolved = false;
        let mut texts: Vec<String> = Vec::new();
        for i in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events: if i == 0 { events.clone() } else { vec![] },
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ctx| {
                egui::Area::new(egui::Id::new("v170_host"))
                    .fixed_pos(egui::pos2(4.0, 4.0))
                    .show(ctx, |ui| match confirm(ui, ask) {
                        Confirm::Yes | Confirm::Alt | Confirm::No => resolved = true,
                        Confirm::Open => {}
                    });
            });
            texts = out
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect();
            out.textures_delta.clear();
        }
        (resolved, texts)
    }

    fn v170_ask(never_warn_label: Option<&'static str>) -> ConfirmAsk {
        ConfirmAsk {
            kind: "probe",
            title: "Remove child track?",
            body: "It holds 2 clips \u{2014} they are lost.".into(),
            note: Some("The assets stay saved in the asset rack.".into()),
            confirm_label: "Remove",
            alt_label: None,
            alt_hover: None,
            never_warn_label,
            never_warn: false,
        }
    }

    #[test]
    fn v170_kit_confirm_esc_is_cancel() {
        // AC R2: Escape anywhere resolves the modal as Cancel (safe
        // default) — the verdict arrives in the SAME frame the key does.
        let mut ask = v170_ask(Some("Never warn again"));
        let (resolved, _) = v170_probe(
            &mut ask,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(resolved, "Escape cancels the standard confirm");
        assert!(!ask.never_warn, "cancelling never latches the checkbox");
    }

    #[test]
    fn v170_kit_confirm_painted_contract() {
        // AC R1/R5: every slot of the ask is painted — title (window
        // chrome), body (what is lost), note (what survives), both button
        // labels, and the checkbox ONLY when never_warn_label is Some.
        let mut ask = v170_ask(Some("Never warn again"));
        let (_, texts) = v170_probe(&mut ask, vec![]);
        for needle in [
            "Remove child track?",
            "It holds 2 clips",
            "asset rack",
            "Remove",
            "Cancel",
            "Never warn again",
        ] {
            assert!(
                texts.iter().any(|t| t.contains(needle)),
                "standard confirm must paint {needle:?}, got {texts:?}"
            );
        }
        // Negative polarity: no label => no checkbox galley.
        let mut plain = v170_ask(None);
        let (_, t2) = v170_probe(&mut plain, vec![]);
        assert!(
            !t2.iter().any(|t| t.contains("Never warn again")),
            "checkbox must not paint without a label"
        );
    }

    #[test]
    fn v181_kit_confirm_alt_painted() {
        // v181 (TS-025 R1): the optional escape-hatch slot. Some(label)
        // paints it between the confirm button and Cancel; None paints
        // nothing (negative polarity — the lane_rm shape must not grow
        // a phantom third button).
        let mut ask = v170_ask(None);
        ask.alt_label = Some("Save current & load");
        ask.alt_hover = Some("save as \"demo\" first, then load".into());
        let (_, texts) = v170_probe(&mut ask, vec![]);
        assert!(
            texts.iter().any(|t| t.contains("Save current & load")),
            "Some(alt_label) must paint the hatch; galleys {texts:?}"
        );
        let mut plain = v170_ask(None);
        let (_, t2) = v170_probe(&mut plain, vec![]);
        assert!(
            !t2.iter().any(|t| t.contains("Save current & load")),
            "None(alt_label) must paint no hatch"
        );
    }

    // ==== v244 (opt-sweep #6): the cross-frame label-clipped memo ====
    //
    // The verdict is a pure function of (text, resolved FontId, avail_w,
    // max_h, pixels_per_point); the memo must never serve a stale one.
    // Every pin probes the SAME calls in-frame and across frames — frame 1
    // exercises miss+insert, frame 2+ exercises the hit path.

    type V244Call = (String, f32, TextStyle, Option<f32>);

    /// One real frame of `label_clipped` calls in order — mirrors the
    /// production per-row list paints (per call: text, avail_w, style, max_h).
    fn v244_probe(ctx: &egui::Context, area: &str, calls: &[V244Call]) -> Vec<bool> {
        let mut out = Vec::new();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 853.0),
            )),
            ..Default::default()
        };
        let mut fout = ctx.run_ui(raw, |ctx| {
            egui::Area::new(egui::Id::new(area.to_string())).show(ctx, |ui| {
                for (t, w, st, h) in calls {
                    out.push(label_clipped(ui, t, *w, st.clone(), *h));
                }
            });
        });
        // Latent-drop law (v252): the first pass on a fresh Context always
        // carries the font-atlas delta; a bare drop debug-asserts in
        // solo/filtered runs (measured: set=1 on frame 1, 0 after).
        fout.textures_delta.clear();
        out
    }

    /// Probe NOTE on semantics (v252 REVISED — see label_clipped_measure):
    /// the `max_h = Some` arm of the verdict is the height of a WRAPPED
    /// layout (the fixed-height list surfaces' live class); the
    /// `max_h = None` arm is the single-line combo/truncate axis — a
    /// label whose natural one-line width passes `avail_w` is clipped
    /// there EVEN when it would have wrapped neatly under the old
    /// (dead) width probe. Pins encode THIS truth.
    #[test]
    fn v244_memo_width_polarity() {
        let ctx = egui::Context::default();
        let tok = "TS244NOCENTERBREAK-0123456789-ABCDEFGHIJKLMNOPQRSTUVWXYZ-9999".to_string();
        let calls = vec![
            (tok.clone(), 700.0, TextStyle::Small, None), // fits ONE line: no tooltip
            (tok.clone(), 2.0, TextStyle::Small, None),   // past the slot -> clipped
            (tok.clone(), 700.0, TextStyle::Small, None), // fits AGAIN — a
            // same-slot collision must not leak the clipped verdict
        ];
        assert_eq!(v244_probe(&ctx, "v244w1", &calls), vec![false, true, false], "frame 1");
        assert_eq!(v244_probe(&ctx, "v244w2", &calls), vec![false, true, false], "frame 2 (memo hits)");
        let one = vec![(tok.clone(), 2.0, TextStyle::Small, None)];
        for _ in 0..3 {
            assert_eq!(v244_probe(&ctx, "v244w3", &one), vec![true], "cross-frame repeat stays clipped");
        }
    }

    #[test]
    fn v244_memo_font_polarity() {
        // The resolved FontId MUST be part of the memo key. Same text, same
        // width, same max_h: at Small the line fits one row (h <= 25); at
        // Heading the SAME string wraps to two rows (~42 pt tall) and the
        // fixed 25 pt row hides the tail — the two styles MUST disagree.
        let ctx = egui::Context::default();
        let t = "0123456789ABCDEFGHIJ".to_string();
        let small = (t.clone(), 200.0, TextStyle::Small, Some(25.0));
        let head = (t.clone(), 200.0, TextStyle::Heading, Some(25.0));
        assert_eq!(v244_probe(&ctx, "v244f1", &[small.clone(), head.clone()]), vec![false, true], "polarity");
        assert_eq!(v244_probe(&ctx, "v244f2", &[small.clone(), head.clone()]), vec![false, true], "memo agrees cross-frame");
        assert_eq!(v244_probe(&ctx, "v244f3", &[head.clone(), small.clone()]), vec![true, false], "order must not matter");
    }

    #[test]
    fn v244_memo_maxheight_polarity() {
        // Wrap-visible rows (each word fits 60 px) at Some(max_h): no clip
        // unless the wrapped stack passes the fixed height — the ♪-picker
        // class. v252 NOTE: the SAME label at max_h=None now reads as
        // clipped on the single-line combo axis (its one-line width is
        // well past 60 px) — the None/Some arms intentionally DISAGREE.
        let ctx = egui::Context::default();
        let w = "alpha bravo charlie".to_string();
        let combo = (w.clone(), 60.0, TextStyle::Body, None);
        let tight = (w.clone(), 60.0, TextStyle::Body, Some(24.0));
        let roomy = (w.clone(), 60.0, TextStyle::Body, Some(100.0));
        assert_eq!(
            v244_probe(&ctx, "v244h1", &[combo.clone(), tight.clone(), roomy.clone()]),
            vec![true, true, false],
            "combo-axis 1-line-past-slot=true, 24px-capped=true, roomy=false"
        );
        assert_eq!(
            v244_probe(&ctx, "v244h2", &[tight.clone(), roomy.clone(), combo.clone()]),
            vec![true, false, true],
            "cross-frame order must not matter"
        );
    }

    /// v252 (TS-013 GAP, kit pad combo): the POSITIVE polarity the dead
    /// width arm never had — a pad stem wider than the combo's text slot
    /// reports clipped on the single-line axis (what a
    /// `truncate_at_width` combo layout ellipsizes), stays clipped across
    /// frames (memo hit path), while a short stem and a wrap-fits-at-
    /// max_h label stay false. The 84.0/400.0 pair mirrors the production
    /// slot math (110 px cell − 2×button padding − arrow chrome).
    #[test]
    fn v252_combo_axis_singleline_polarity() {
        let ctx = egui::Context::default();
        let long = "TS252LONGPADSTEM-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_string();
        let calls = vec![
            (long.clone(), 84.0, TextStyle::Button, None), // one line past slot -> clipped
            ("kick".to_string(), 84.0, TextStyle::Button, None), // fits -> plain
            (long.clone(), 84.0, TextStyle::Button, Some(400.0)), // max_h arm: wraps, fits tall row
            (long.clone(), 1000.0, TextStyle::Button, None), // roomy slot: fits one line
            ("kick".to_string(), 84.0, TextStyle::Button, Some(24.0)), // short row, max_h arm
        ];
        assert_eq!(
            v244_probe(&ctx, "v252ca1", &calls),
            vec![true, false, false, false, false],
            "frame 1 (miss + insert)"
        );
        assert_eq!(
            v244_probe(&ctx, "v252ca2", &calls),
            vec![true, false, false, false, false],
            "frame 2 (memo hits agree cross-frame)"
        );
    }

    #[test]
    fn v244_name_family_bypasses_memo() {
        // edo pack families are reloadable at runtime (same FontId, new
        // bytes), so under a FontFamily::Name the memo must never serve a
        // verdict. Behavior half: correct verdicts under an alias family,
        // across frames, AND across a live reload that swaps the family's
        // font data. The structural half (guard PRECEDES the lookup) lives
        // in v244_clip_memo_source_law.
        let ctx = egui::Context::default();
        // Fonts exist only after the first run — warm one default frame
        // first (which doubles as the pre-alias baseline probe).
        let base = v244_probe(
            &ctx,
            "v244edobase",
            &[("kick".to_string(), 500.0, TextStyle::Small, None)],
        );
        assert_eq!(base, vec![false], "baseline before the alias family");
        let mut fd = ctx.fonts(|f| f.definitions().clone());
        let mut keys: Vec<String> = fd.font_data.keys().cloned().collect();
        keys.sort(); // stable choice across runs
        assert!(keys.len() >= 2, "default definitions carry multiple font_data keys");
        fd.families.insert(egui::FontFamily::Name("v244-edo".into()), vec![keys[0].clone()]);
        ctx.set_fonts(fd);
        let fid = egui::FontId::new(16.0, egui::FontFamily::Name("v244-edo".into()));
        let probe = |ctx: &egui::Context| {
            let mut out = Vec::new();
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 853.0),
                )),
                ..Default::default()
            };
            let mut fout2 = ctx.run_ui(raw, |ctx| {
                egui::Area::new(egui::Id::new("v244edo")).show(ctx, |ui| {
                    ui.style_mut().text_styles.insert(TextStyle::Small, fid.clone());
                    out.push(label_clipped(
                        ui,
                        "v244-edo-token-that-cannot-break-here",
                        2.0,
                        TextStyle::Small,
                        None,
                    ));
                    out.push(label_clipped(ui, "kick", 500.0, TextStyle::Small, None));
                });
            });
            // Latent-drop law (v252): every FullOutput from a fresh-context
            // probe carries the font-atlas delta on its FIRST pass — a bare
            // drop debug-asserts when the test runs before any other shaper
            // in the process (solo/filtered runs). Consume it, always.
            fout2.textures_delta.clear();
            out
        };
        assert_eq!(probe(&ctx), vec![true, false], "alias-family verdicts correct");
        assert_eq!(probe(&ctx), vec![true, false], "stable across frames (re-measured, never cached)");
        // Live edo-style reload: SAME family name, different font bytes.
        let mut fd2 = ctx.fonts(|f| f.definitions().clone());
        fd2.families.insert(egui::FontFamily::Name("v244-edo".into()), vec![keys[1].clone()]);
        ctx.set_fonts(fd2);
        assert_eq!(probe(&ctx), vec![true, false], "correct after a same-name reload");
    }

    /// Source law: the memo has ONE home in kit.rs, the layout fallback
    /// survives exactly once, the Name-family guard PRECEDES every memo
    /// lookup, and no surface may call the fallback directly (that would
    /// re-grow per-frame layout outside the memo). Needles are concat!-
    /// split: this very file is the scanned source.
    #[test]
    fn v244_clip_memo_source_law() {
        let srcs = include_str!("kit.rs");
        let prod = match srcs.find("\nmod tests") {
            Some(i) => &srcs[..i],
            None => panic!("mod tests anchor vanished — scan would eat its own literals"),
        };
        assert_eq!(prod.matches(concat!("fn label_clipped", "_measure(")).count(), 1, "one layout fallback definition");
        assert_eq!(prod.matches(concat!("label_clipped", "_measure(ui, text")).count(), 2, "bypass + miss are its ONLY callers");
        assert_eq!(prod.matches(concat!("get_temp", "_raw(")).count(), 2, "one allocation-free lookup PER memo home — v244 clip memo + v282 (card t_68076090) width memo; a THIRD home must extend this roster, never fork a lookup");
        assert_eq!(prod.matches("get_temp_mut_or_insert_with").count(), 2, "one insert site per memo home (v244 clip + v282 width)");
        assert_eq!(prod.matches(concat!("FontFamily::Name(", "_)")).count(), 1, "the reloadable-atlas guard appears once");
        assert_eq!(prod.matches("LayoutJob::simple").count(), 3, "the glyph-layout fallbacks stay single-homed in kit; v252 gave the clip memo its two axes one constructor each (None: one-line width, Some: wrapped height) INSIDE label_clipped_measure, and v282 (card t_68076090) added the width memo's single-line probe — a fourth probe must extend this roster");
        // Order law: the guard precedes the lookup (a reorder would let
        // Name families consult the cache again).
        let guard = prod.find(concat!("FontFamily::Name(", "_)")).unwrap();
        let lookup = prod.find(concat!("get_temp", "_raw(")).unwrap();
        assert!(guard < lookup, "Name-family guard must precede the memo lookup");
        // ui.rs call sites keep using the memoized home, never the fallback.
        let uis = crate::ui::ui_src();
        let uiprod = &uis[..uis.find("\nmod tests").expect("ui.rs tests anchor")];
        assert_eq!(uiprod.matches(concat!("label_clipped", "_measure")).count(), 0, "the fallback is kit-private");
        assert_eq!(uiprod.matches("kit::label_clipped(").count(), 3, "three pre-paint call sites (v87 roster) unchanged");
    }
}
