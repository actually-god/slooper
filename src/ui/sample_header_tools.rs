//! v1105 (card t_f5effa73): the configurable "sample" tool group in the
//! selected-clip header strip (`clip_props_strip`). A registry of sample-editor
//! controls with STABLE ids; the user right-clicks the strip to show/hide
//! each one, and the clip's own controls (`CLIP_TOOLS`). Membership is pure visibility (the checklist never edits a
//! value); every tool draws through the SAME renderer the editor window
//! uses. Edits commit through `App::se_commit`; audition uses the existing
//! preview action, and export shares the editor's per-asset draft and save action.

mod fade_curves;

use super::App;
use crate::sample_edit::{Curve, FadeShape, SampleEdit};
use egui::{Popup, PopupCloseBehavior, Response, Ui};

pub(super) struct Tool {
    /// Stable preference key, independent of label and order.
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Width to reserve before drawing a composite control. A single widget
    /// or a `Number` cell reports its own width to the wrapping row (`None`).
    width: Option<f32>,
    draw: ToolDraw,
}

enum ToolDraw {
    /// Draw against the edit record; changes go through the shared commit path.
    Edit(fn(&mut Ui, &mut SampleEdit) -> Response),
    /// Same, for times whose slider ends at the sample's length (in ms).
    Timed(fn(&mut Ui, &mut SampleEdit, f32) -> Response),
    EnvelopeAdsr,
    EnvelopeApplyAll,
    /// Playback is an action, not a sample edit.
    Audition,
    Export,
    Reset,
}

pub(super) const RESET_HELP: &str = "Restore the source sound \u{b7} asks before clearing sampler settings \u{b7} the source file and clip gain/fades stay unchanged";

const EXPORT_LABEL: &str = "save as new asset";
const EXPORT_HELP: &str = "Rendered into the WAV: reverse, ping-pong, pitch, pitch bend, stretch, and fades.\n\
    Only in the project: sampler loop, attack skip, tail cut, and envelope.\n\
    Saves to the recordings folder (right-click a folder to set it). Existing files are kept.";
const STRETCH: &str = "stretch";
pub(super) const STRETCH_RANGE: std::ops::RangeInclusive<f32> = 0.25..=4.0;
const STRETCH_HELP: &str = "Stretch ratio: below \u{d7}1.00 shortens, above lengthens, \u{d7}1.00 applies no stretch";
const KEEP_PITCH_HELP: &str = "On: WSOLA time stretch (pitch preserved); off: resample (pitch changes with duration)";

pub(super) const TOOLS: &[Tool] = &[
    Tool {
        id: "reverse",
        label: "Reverse",
        help: "Play the sample backwards",
        width: None,
        draw: ToolDraw::Edit(reverse_toggle),
    },
    Tool {
        id: "pitch",
        label: "Pitch",
        help: PITCH_HELP,
        width: None,
        draw: ToolDraw::Edit(pitch_control),
    },
    Tool {
        id: "pitch_bend",
        label: "Pitch bend",
        help: BEND_HELP,
        width: None,
        draw: ToolDraw::Edit(bend_popup),
    },
    Tool {
        id: STRETCH,
        label: "Stretch",
        help: STRETCH_HELP,
        width: None,
        draw: ToolDraw::Edit(stretch_cell),
    },
    Tool {
        id: "keep-pitch",
        label: "Keep pitch",
        help: KEEP_PITCH_HELP,
        width: None,
        draw: ToolDraw::Edit(keep_pitch_toggle),
    },
    Tool {
        id: "fade-in",
        label: "Sample fade in",
        help: "Fade up at the start of the sample \u{b7} shown beside gain",
        width: None,
        draw: ToolDraw::Timed(|ui, ed, len_ms| fade_in(ui, ed, "fade in", len_ms)),
    },
    Tool {
        id: "fade-out",
        label: "Sample fade out",
        help: "Fade down at the end of the sample \u{b7} shown beside gain",
        width: None,
        draw: ToolDraw::Timed(|ui, ed, len_ms| fade_out(ui, ed, "fade out", len_ms)),
    },
    Tool {
        id: "envelope_adsr",
        label: "ADSR",
        help: "Edit the recording's attack, decay, sustain and release in a popup",
        width: None,
        draw: ToolDraw::EnvelopeAdsr,
    },
    Tool {
        id: "envelope_curve",
        label: "Curve",
        help: "Choose the recording's envelope ramp shape",
        width: Some(crate::kit::CLIP_SLIDER_W),
        draw: ToolDraw::Edit(super::sample_envelope_controls::curve),
    },
    Tool {
        id: "envelope_auto",
        label: "Auto",
        help: "Restore the recording's automatic envelope",
        width: None,
        draw: ToolDraw::Edit(|ui, ed| super::sample_envelope_controls::auto(ui, ed, "env auto")),
    },
    Tool {
        id: "envelope_apply_all",
        label: "Apply to all",
        help: super::ENV_APPLY_ALL_HELP,
        width: None,
        draw: ToolDraw::EnvelopeApplyAll,
    },
    Tool {
        id: "audition",
        label: "Audition",
        help: "Play or stop a preview of the sample",
        width: None,
        draw: ToolDraw::Audition,
    },
    Tool {
        id: "ping-pong",
        label: "Ping-pong",
        help: "Play forward, then the mirror, back-to-back",
        width: None,
        draw: ToolDraw::Edit(pingpong_toggle),
    },
    Tool {
        id: "save-as-new-asset",
        label: "Save as new asset",
        help: EXPORT_HELP,
        width: None,
        draw: ToolDraw::Export,
    },
    Tool {
        id: "loop",
        label: "Loop",
        help: "Loop this sample in sampler voices only",
        width: None,
        draw: ToolDraw::Edit(loop_toggle),
    },
    Tool {
        id: "loop-seam-curve",
        label: "Seam curve",
        help: "Shape the crossfade at the sampler loop wrap",
        // Caption, picker and the existing shape preview wrap as one tool.
        width: Some(2.25 * crate::kit::CLIP_SLIDER_W),
        draw: ToolDraw::Edit(loop_seam_curve),
    },
    Tool {
        id: "attack-skip",
        label: "Attack skip",
        help: "Skip the start of the sample in sampler voices only",
        width: None,
        draw: ToolDraw::Timed(attack_skip),
    },
    Tool {
        id: "tail-cut",
        label: "Tail cut",
        help: "Cut the end of the sample in sampler voices only",
        width: None,
        draw: ToolDraw::Timed(tail_cut),
    },
    Tool {
        id: "reset",
        label: "Reset sample",
        help: RESET_HELP,
        width: None,
        draw: ToolDraw::Reset,
    },
];

/// v2740 (card t_4b242b68): the clip's own controls, which `clip_props_strip`
/// draws itself, as (id, label, help). Saved in the same list as `TOOLS`.
pub(super) const CLIP_AUDITION: &str = "clip-audition";
pub(super) const GAIN: &str = "gain";
pub(super) const CLIP_RESET: &str = "clip-reset";
const CLIP_TOOLS: &[(&str, &str, &str)] = &[
    (GAIN, "Gain", "This clip's own gain"),
    ("clip-fade-in", "Clip fade in", "This clip's own fade, on top of the sample's"),
    ("clip-fade-out", "Clip fade out", "This clip's own fade, on top of the sample's"),
    ("plain-fade-in", "Clip fade in", "Fade up at the start of this clip"),
    ("plain-fade-out", "Clip fade out", "Fade down at the end of this clip"),
    (CLIP_RESET, "Reset clip", "Appears once the clip has a gain or fade of its own"),
    (CLIP_AUDITION, "Play clip from playhead", "Hear only the selected audio clip from the playhead"),
];

/// A clip without a sample has no other fades, so its own start visible. The
/// two kinds of clip keep separate choices.
pub(super) fn clip_fade_ids(has_sample: bool) -> [&'static str; 2] {
    if has_sample { ["clip-fade-in", "clip-fade-out"] } else { ["plain-fade-in", "plain-fade-out"] }
}

#[cfg(test)]
pub(super) fn wrap_test_tools(ctx: &egui::Context) -> &'static [Tool] {
    use egui::Id;
    fn fixture(ui: &mut Ui, label: &str, value: &str) -> Response {
        ui.horizontal(|ui| {
            ui.add(egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend))
                | ui.add(egui::Button::new(value).wrap_mode(egui::TextWrapMode::Extend))
        }).inner
    }
    // Composite controls model the upcoming value/picker pairs. Tool ids
    // are intentionally not in lexical order.
    const FIXTURE_W: f32 = 2.25 * crate::kit::CLIP_SLIDER_W;
    let tools: &'static [Tool] = &[
        Tool { id: "wrap-z", label: "Fixture sample control one", help: "Fixture value one", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control one", "Fixture value one")) },
        Tool { id: "wrap-y", label: "Fixture sample control two", help: "Fixture value two", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control two", "Fixture value two")) },
        Tool { id: "wrap-x", label: "Fixture sample control three", help: "Fixture value three", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control three", "Fixture value three")) },
        Tool { id: "wrap-w", label: "Fixture sample control four", help: "Fixture value four", width: Some(FIXTURE_W), draw: ToolDraw::Edit(|ui, _| fixture(ui, "Fixture sample control four", "Fixture value four")) },
    ];
    ctx.data_mut(|d| d.insert_temp(Id::new("sample-header-wrap-fixture"), tools));
    tools
}

fn tools(ui: &Ui) -> impl Iterator<Item = &'static Tool> {
    #[cfg(test)]
    if let Some(extra) = ui.ctx().data(|d| d.get_temp::<&'static [Tool]>(egui::Id::new("sample-header-wrap-fixture"))) {
        return TOOLS.iter().chain(extra);
    }
    let _ = ui;
    TOOLS.iter().chain(&[])
}

/// THE reverse control: the sample editor window and the header tool both
/// call this (shared renderer, law 6).
pub(super) fn reverse_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.reverse, "reverse")
        .on_hover_text("play the sample backwards")
}

pub(super) fn export_default_name(asset_name: &str) -> String {
    format!("{asset_name} (edit)")
}

/// The editor and header use the same input and action (law 6).
pub(super) fn export_controls(ui: &mut Ui, key: &str, name: &mut String) -> (Response, Response) {
    let name = ui.add(egui::TextEdit::singleline(name)
        .id_salt(("sample-export-name", key))
        .desired_width(crate::kit::SE_EXPORT_NAME_W))
        .on_hover_text("new asset name (empty = original name + \" (edit)\")");
    let save = ui.button(EXPORT_LABEL).on_hover_text(EXPORT_HELP);
    (name, save)
}

fn header_export(ui: &mut Ui, app: &mut App, key: &str, asset_name: &str, fence: egui::Rect) {
    let sp = ui.spacing();
    let button_text = ui.painter().layout_no_wrap(
        EXPORT_LABEL.to_owned(), egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color(),
    );
    let button_w = (button_text.size().x.ceil() + 2.0 * sp.button_padding.x).max(sp.interact_size.x);
    let width = crate::kit::SE_EXPORT_NAME_W + sp.item_spacing.x + button_w;
    let name = app.se_export_name(key, asset_name);
    let (_, button) = ui.allocate_ui_with_layout(
        egui::vec2(width.min(fence.width()), crate::kit::CLIP_ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| export_controls(ui, key, name),
    ).inner;
    if button.clicked() {
        app.se_save_draft(key);
    }
}

/// The editor and header use the same value-entry widget and limits.
fn stretch_ratio(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let caption = crate::kit::caption(ui, STRETCH, false).on_hover_text(STRETCH_HELP);
    let before = ed.stretch;
    let slider = ui.add_sized(
        [crate::kit::CLIP_SLIDER_W, crate::kit::CLIP_SLIDER_H],
        crate::kit::filled_slider(&mut ed.stretch, STRETCH_RANGE)
            .logarithmic(true)
            // An out-of-range ratio from a project file stays until edited.
            .clamping(egui::SliderClamping::Edits)
            .text("\u{d7}")
            .custom_formatter(|v, _| format!("{v:.2}")),
    ).on_hover_text(STRETCH_HELP);
    // The slider rail senses drags from every button. Do not let a
    // context-menu gesture change the ratio on press, move, or release.
    if slider.drag_stopped() && !slider.drag_stopped_by(egui::PointerButton::Primary) {
        ed.stretch = before;
    }
    let _ = super::p_changed(&slider, before, &mut ed.stretch);
    slider | caption
}

pub(super) fn keep_pitch_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.preserve_pitch, "keep pitch")
        .on_hover_text(KEEP_PITCH_HELP)
}

fn text_width(ui: &Ui, text: &str, style: egui::TextStyle) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), style.resolve(ui.style()), ui.visuals().text_color()).size().x
}

/// Stretch as one cell of a wrapping row (editor and header).
pub(super) fn stretch_cell(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let sp = ui.spacing();
    let value_w = text_width(ui, "4.00", egui::TextStyle::Button) + 2.0 * sp.button_padding.x;
    let slider_w = sp.slider_width + value_w.max(sp.interact_size.x)
        + text_width(ui, "\u{d7}", egui::TextStyle::Body) + 2.0 * sp.item_spacing.x;
    let width = text_width(ui, STRETCH, egui::TextStyle::Small) + sp.item_spacing.x
        + slider_w.max(crate::kit::CLIP_SLIDER_W);
    // Reserve the caption, rail, value box, and unit as one wrapping cell.
    let size = egui::vec2(width.min(ui.clip_rect().width()), crate::kit::CLIP_ROW_H);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        stretch_ratio(ui, ed)
    }).inner
}

/// One number in the sample editor: a slider rail for quick changes and a box
/// for typing, both bound to the same value.
pub(super) struct Number {
    /// What the rail spans. The box accepts everything in `typed`.
    pub rail: std::ops::RangeInclusive<f32>,
    pub typed: std::ops::RangeInclusive<f32>,
    /// Finest nonzero value of a logarithmic rail (0 stays at its left end);
    /// `None` = linear.
    pub finest: Option<f32>,
    /// The rail rounds to what the box can show, so the two always agree.
    pub decimals: usize,
    /// Longest usual readout. The box keeps this width, so neither the
    /// controls after it nor the wrapping move while the value changes.
    pub widest: &'static str,
}

fn row_width(ui: &Ui) -> f32 {
    ui.max_rect().width().min(ui.clip_rect().width())
}

/// Reserve `width` as ONE cell of a wrapping row, then draw into it.
fn cell<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = width.min(row_width(ui));
    let size = egui::vec2(width, crate::kit::CLIP_ROW_H);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        // Use up what was reserved: a pop-up is offered last frame's size.
        ui.set_min_width(width);
        add(ui)
    }).inner
}

/// Pitch and time boxes share one width, which keeps the editor's columns.
const NUMBER_WIDEST: &str = "60000 ms";

impl Number {
    fn cents() -> Self {
        let range = -2400.0..=2400.0;
        Self { rail: range.clone(), typed: range, finest: None, decimals: 0, widest: NUMBER_WIDEST }
    }

    /// Milliseconds within a sample `len_ms` long. Logarithmic, so short
    /// times get as much of the rail on a long sample as on a short one.
    fn within_sample(len_ms: f32) -> Self {
        Self {
            rail: 0.0..=len_ms,
            typed: 0.0..=60_000.0,
            finest: Some((len_ms / 100.0).min(1.0)),
            decimals: 1,
            widest: NUMBER_WIDEST,
        }
    }

    /// v3050: percent of a sample `len_ms` long. Logarithmic like the times,
    /// so the shortest fades stay within reach on a long sample.
    pub fn percent_of_sample(len_ms: f32) -> Self {
        Self {
            rail: 0.0..=100.0,
            typed: 0.0..=100.0,
            finest: Some((100.0 / len_ms.max(1.0)).clamp(0.001, 1.0)),
            decimals: percent_decimals(len_ms),
            widest: NUMBER_WIDEST,
        }
    }

    fn box_w(&self, ui: &Ui) -> f32 {
        let sp = ui.spacing();
        (text_width(ui, self.widest, egui::TextStyle::Button) + 2.0 * sp.button_padding.x).ceil().max(sp.interact_size.x)
    }

    fn width(&self, ui: &Ui, caption_w: f32) -> f32 {
        let sp = ui.spacing();
        caption_w + sp.slider_width + self.box_w(ui) + 2.0 * sp.item_spacing.x
    }

    /// Keep caption, rail and box together. A row narrower than all three
    /// shortens the rail instead of clipping the box.
    pub fn cell<R>(&self, ui: &mut Ui, caption_w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
        let width = self.width(ui, caption_w);
        let over = (width - row_width(ui)).max(0.0);
        cell(ui, width, |ui| {
            let rail = &mut ui.spacing_mut().slider_width;
            *rail = (*rail - over).max(crate::kit::CLIP_SLIDER_H);
            add(ui)
        })
    }

    /// Draw the rail and the box. True only when the user edited the value:
    /// a value outside the rail (or the box) is shown, never clamped, and a
    /// secondary drag on its way to a menu changes nothing.
    pub fn show(&self, ui: &mut Ui, value: &mut f32, help: &str, look: impl FnOnce(egui::DragValue<'_>) -> egui::DragValue<'_>) -> (Response, bool) {
        let before = *value;
        let mut slider = crate::kit::filled_slider(value, self.rail.clone())
            .clamping(egui::SliderClamping::Edits)
            .max_decimals(self.decimals)
            .show_value(false);
        if let Some(finest) = self.finest {
            slider = slider.logarithmic(true).smallest_positive(finest as f64);
        }
        let rail = ui.add(slider).on_hover_text(help);
        let railed = super::p_changed(&rail, before, value);
        let before = *value;
        let box_w = self.box_w(ui);
        let min_w = std::mem::replace(&mut ui.spacing_mut().interact_size.x, box_w);
        let field = ui.add(look(egui::DragValue::new(value).range(self.typed.clone()).clamp_existing_to_range(false)))
            .on_hover_text(help);
        ui.spacing_mut().interact_size.x = min_w;
        let typed = super::p_changed(&field, before, value);
        (rail | field, railed || typed)
    }
}

const PITCH_HELP: &str = "whole-sample pitch offset in cents (100 ct = 1 semitone; + raises, \u{2212} lowers)";
const BEND_HELP: &str = "Edit the start and end pitch offsets, choose a curve and preview the sweep";

fn cents(ui: &mut Ui, value: &mut f32, help: &str) -> Response {
    Number::cents().show(ui, value, help, |b| {
        b.speed(5.0)
            .custom_formatter(|v, decimals| format!("{v:+.*}", *decimals.start()))
            .suffix(" ct")
    }).0
}

pub(super) fn pitch_control(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    Number::cents().cell(ui, crate::kit::SE_CAPTION_COL_W, |ui| {
        let caption = crate::kit::caption_cell(ui, "pitch", crate::kit::SE_CAPTION_COL_W)
            .interact(egui::Sense::click()).on_hover_text(PITCH_HELP);
        caption | cents(ui, &mut ed.pitch_cents, PITCH_HELP)
    })
}

/// Render the editor's existing bend row, including its effective curve and
/// fixed-scale preview. Report whether the curve menu owned the input at the
/// start of this frame (used only by the compact popup's dismissal policy).
pub(super) fn bend_controls(ui: &mut Ui, ed: &mut SampleEdit) -> bool {
    Number::cents().cell(ui, crate::kit::SE_CAPTION_COL_W, |ui| {
        crate::kit::caption_cell(ui, "start", crate::kit::SE_CAPTION_COL_W);
        cents(ui, &mut ed.bend_start_cents,
            "pitch-bend offset at the START of the sample, in cents (100 ct = 1 semitone; the preview's left end)");
    });
    let end_w = text_width(ui, "end", egui::TextStyle::Small);
    Number::cents().cell(ui, end_w, |ui| {
        crate::kit::caption(ui, "end", false);
        cents(ui, &mut ed.bend_end_cents,
            "pitch-bend offset at the END of the sample, in cents (the preview's right end)");
    });
    // The curve and its preview stay together on the next line.
    ui.end_row();
    crate::kit::caption_cell(ui, "curve", crate::kit::SE_CAPTION_COL_W);
    let curve_id = "se_bend_curve";
    let menu_was_open = egui::ComboBox::is_open(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(curve_id)));
    egui::ComboBox::from_id_salt(curve_id)
        .selected_text(super::se_bend_shape_name(ed.bend_shape))
        .show_ui(ui, crate::kit::searchable(|ui, find| {
            // Flat is fade-only; legacy Flat bends render and read as Linear.
            for k in Curve::ALL.into_iter().filter(|k| *k != Curve::Flat && find.shows(k.name())) {
                if ui.selectable_label(super::se_bend_shape_name(ed.bend_shape) == k.name(), k.name())
                    .on_hover_text("how the pitch offset travels from start to end")
                    .clicked()
                {
                    ed.bend_shape = k;
                }
            }
        }))
        .response
        .on_hover_text("the shape of the pitch sweep between start and end (linear = straight)");
    super::se_paint_bend_preview(ui, ed);
    menu_was_open
}

fn bend_popup(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let id = ui.id().with("sample_header_bend");
    let frame = ui.ctx().cumulative_frame_nr();
    // Only continue a popup drawn on this asset last frame. Hiding the tool
    // or switching selection must discard the popup, not transfer its focus.
    let mut open = ui.data(|d| d.get_temp::<u64>(id))
        .is_some_and(|last| frame.saturating_sub(last) <= 1);
    let mut button = ui.add(egui::Button::new("Pitch bend").selected(open)).on_hover_text(BEND_HELP);
    let opening = button.clicked() && !open;
    if button.clicked() {
        open = !open;
    } else if button.secondary_clicked() {
        open = false;
    }
    let before = (ed.bend_start_cents, ed.bend_end_cents, ed.bend_shape);
    // egui grants only one memory-backed popup per viewport; let the EXISTING
    // ComboBox own it. Ignore clicks in the parent while the combo handles a
    // choice or an outside click, instead of closing the parent on the pick.
    let popup = crate::kit::own_popup(ui.ctx(), &mut open, |open| {
        Popup::from_response(&button)
            .id(id)
            .open_bool(open)
            .close_behavior(PopupCloseBehavior::IgnoreClicks)
            .show(|ui| ui.horizontal_wrapped(|ui| bend_controls(ui, ed)).inner)
    });
    if !opening && popup.is_some_and(|popup| !popup.inner && popup.response.clicked_elsewhere()) {
        open = false;
    }
    ui.data_mut(|d| {
        if open {
            d.insert_temp(id, frame);
        } else {
            d.remove_temp::<u64>(id);
        }
    });
    if before != (ed.bend_start_cents, ed.bend_end_cents, ed.bend_shape) {
        button.mark_changed();
    }
    button
}

/// The controls that show until the user hides them. Of `TOOLS` that is the
/// two fades (v2290), which the strip draws beside gain, in `draw_fades`.
fn default_on(id: &str) -> bool {
    matches!(id, "fade-in" | "fade-out" | CLIP_AUDITION | GAIN | CLIP_RESET) || clip_fade_ids(false).contains(&id)
}

/// Saved in place of an id to record that a default tool is hidden, so an
/// empty list still means "the defaults".
fn hidden_id(id: &str) -> String {
    format!("hide:{id}")
}

/// The strip's two fades ARE the editor's rows, on the same edit record.
pub(super) fn draw_fades(ui: &mut Ui, app: &mut App, asset: usize, key: &str) {
    for tool in TOOLS.iter().filter(|t| default_on(t.id)) {
        let ToolDraw::Timed(draw) = tool.draw else { continue };
        if !is_enabled(app, tool.id) {
            continue;
        }
        let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
        let len_ms = app.se_len_ms(app.assets[asset].data.len());
        if draw(ui, &mut ed, len_ms).changed() {
            app.se_user_commit(ui.ctx(), key, ed, false);
        }
    }
    echo_fade_curves(app, ui.ctx());
}

/// Put what the fades' curve menus had to say on the status line.
pub(super) fn echo_fade_curves(app: &mut App, ctx: &egui::Context) {
    if let Some(text) = fade_curves::take_echo(ctx) {
        app.status = text;
    }
}

/// Enough decimals for steps of about a millisecond, up to three.
fn percent_decimals(len_ms: f32) -> usize {
    (len_ms / 100.0).log10().ceil().clamp(1.0, 3.0) as usize
}

/// v3050: a fade of `ms` as a share of a sample `len_ms` long. A longer fade
/// plays over the whole sample, so it reads 100. Rounded just enough that a
/// percentage survives being stored in milliseconds.
pub(super) fn fade_percent(ms: f32, len_ms: f32) -> f32 {
    if ms > 0.0 && len_ms > 0.0 {
        egui::emath::round_to_decimals((f64::from(ms) / f64::from(len_ms) * 100.0).min(100.0), 4) as f32
    } else {
        0.0
    }
}

/// The percentage as its box shows it.
pub(super) fn fade_percent_shown(ms: f32, len_ms: f32) -> f32 {
    egui::emath::round_to_decimals(f64::from(fade_percent(ms, len_ms)), percent_decimals(len_ms)) as f32
}

/// A fade as its box shows it, then how long that is.
pub(super) fn fade_length(ms: f32, len_ms: f32) -> String {
    format!("{} % ({} ms)", fade_percent_shown(ms, len_ms), (ms * 10.0).round() / 10.0)
}

const FADE_HELP: &str = "Sample fade length, in percent of the sample \u{b7} affects every clip that uses this sample \u{b7} \
    the ring in the sample editor is the same fade";
const FADE_CURVE_HELP: &str = "fade curve shape: how the gain ramps \u{b7} affects every clip that uses this sample \u{b7} \
    drag the dot on the curve in the sample editor for a custom shape, then save it here by name";

pub(super) fn fade_in(ui: &mut Ui, ed: &mut SampleEdit, label: &str, len_ms: f32) -> Response {
    let shape = ed.fade_in_shape();
    fade(ui, label, true, len_ms, &mut ed.fade_in_ms, shape, |s| store(s, &mut ed.fade_in, &mut ed.fade_in_curvature))
}

pub(super) fn fade_out(ui: &mut Ui, ed: &mut SampleEdit, label: &str, len_ms: f32) -> Response {
    let shape = ed.fade_out_shape();
    fade(ui, label, false, len_ms, &mut ed.fade_out_ms, shape, |s| store(s, &mut ed.fade_out, &mut ed.fade_out_curvature))
}

/// A picked preset ends a custom shape; a saved curve is one.
fn store(shape: FadeShape, preset: &mut Curve, curvature: &mut Option<f32>) {
    match shape {
        FadeShape::Preset(curve) => (*preset, *curvature) = (curve, None),
        FadeShape::Custom(c) => *curvature = Some(c),
    }
}

/// One sample fade renderer for the editor and the header. The number and its
/// curve picker share a line whenever the row has room for both.
/// `pick` stores the shape chosen in the menu.
fn fade(ui: &mut Ui, label: &str, is_in: bool, len_ms: f32, ms: &mut f32, shape: FadeShape, pick: impl FnOnce(FadeShape)) -> Response {
    let number = Number::percent_of_sample(len_ms);
    let before = fade_percent(*ms, len_ms);
    let mut percent = before;
    let caption_w = text_width(ui, label, egui::TextStyle::Small).max(crate::kit::SE_CAPTION_COL_W);
    let width = number.width(ui, caption_w) + ui.spacing().item_spacing.x + picker_width(ui);
    let response = if width <= row_width(ui) {
        cell(ui, width, |ui| fade_parts(ui, label, is_in, &number, caption_w, &mut percent, shape, pick))
    } else {
        fade_parts(ui, label, is_in, &number, caption_w, &mut percent, shape, pick)
    };
    // Projects keep milliseconds. Leaving the box without typing hands back
    // its rounded text, which is not an edit.
    if percent != before && percent != fade_percent_shown(*ms, len_ms) {
        *ms = (f64::from(percent) / 100.0 * f64::from(len_ms)) as f32;
    }
    response
}

/// The picture of a fade's curve beside its picker.
const FADE_PICTURE: egui::Vec2 = egui::vec2(2.0 * crate::kit::CLIP_SLIDER_H, crate::kit::CLIP_SLIDER_H);

/// A curve picker and its picture, which stay together.
fn picker_width(ui: &Ui) -> f32 {
    ui.spacing().combo_width + ui.spacing().item_spacing.x + FADE_PICTURE.x
}

/// v2600: the fade's curve, drawn by the sample editor's own fade painter.
fn fade_picture(ui: &mut Ui, shape: FadeShape, is_in: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(FADE_PICTURE, egui::Sense::click());
    ui.painter().rect_filled(rect, 0.0, super::COL_SE_CANVAS);
    let tone = if is_in { super::COL_SE_FI } else { super::COL_SE_FO };
    super::se_paint_fade(ui, rect, rect.min.x, rect.max.x, shape, is_in, tone);
    response
}

#[allow(clippy::too_many_arguments)]
fn fade_parts(ui: &mut Ui, label: &str, is_in: bool, number: &Number, caption_w: f32, percent: &mut f32, shape: FadeShape, pick: impl FnOnce(FadeShape)) -> Response {
    let length = number.cell(ui, caption_w, |ui| {
        let caption = crate::kit::caption_cell(ui, label, crate::kit::SE_CAPTION_COL_W)
            .interact(egui::Sense::click())
            .on_hover_text(FADE_HELP);
        caption | number.show(ui, percent, FADE_HELP, |b| b.speed(1.0).max_decimals(number.decimals).suffix(" %")).0
    });
    let mut picked = None;
    let picker_w = picker_width(ui);
    let picker = cell(ui, picker_w, |ui| egui::ComboBox::from_id_salt(("se-curve", label))
        // Keep the existing ComboBox geometry; use the kit's compact label
        // text so the closed readout fits even in the docked header.
        .selected_text(egui::RichText::new(format!("curve: {}", shape.name())).small())
        .wrap_mode(egui::TextWrapMode::Extend)
        // Room for the presets, some saved curves and the save row.
        .height(2.0 * ui.spacing().combo_height)
        // Typing a name must not close the menu; a pick closes it itself.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, crate::kit::searchable(|ui, find| {
            for k in Curve::ALL.map(FadeShape::Preset).into_iter().filter(|k| find.shows(k.name())) {
                if ui.selectable_label(shape == k, k.name()).on_hover_text("fade curve shape: how the gain ramps").clicked() {
                    picked = Some(k);
                    ui.close();
                }
            }
            picked = picked.or(fade_curves::menu(ui, find, label, shape));
        }))
        .response | fade_picture(ui, shape, is_in))
        .on_hover_text(format!("{} \u{b7} {FADE_CURVE_HELP}", shape.label()));
    let mut response = length | picker;
    // ComboBox does not mark its button changed for a menu selection.
    if let Some(k) = picked.filter(|k| shape != *k) {
        pick(k);
        response.mark_changed();
    }
    response
}

pub(super) fn pingpong_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.pingpong, "ping-pong")
        .on_hover_text("play forward, then the mirror, back-to-back")
}

pub(super) fn audition_button(ui: &mut Ui, app: &App, asset: usize, key: &str) -> Response {
    let playing = app.preview_playing.as_deref() == Some(key);
    let unavailable = if app.sample_rate == 0 {
        Some("Audio engine is not ready to audition this sample")
    } else if !app.preview_enabled {
        Some("Asset preview is disabled in Settings")
    } else {
        None
    };
    let r = ui.add_enabled(unavailable.is_none(), egui::Button::new(
        crate::kit::transport_label(if playing { "stop" } else { "play" }),
    ));
    if let Some(reason) = unavailable {
        r.on_disabled_hover_text(reason)
    } else if playing {
        r.on_hover_text("Stop auditioning this sample")
    } else if app.assets[asset].data.len() > app.preview_frame_cap() {
        let secs = app.preview_secs_f();
        if secs.is_nan() {
            // Preserve the playback cap's one-frame floor for this input.
            r.on_hover_text("Plays only the first audio frame (invalid preview length in Settings)")
        } else {
            let unit = if secs == 1.0 { "second" } else { "seconds" };
            r.on_hover_text(format!("Plays the first {secs} {unit} at the master output (click again to stop)"))
        }
    } else {
        r.on_hover_text("audition this sample at the master output (click again to stop)")
    }
}

/// The sampler-only controls are editable even with Loop off, just as in
/// the editor: only the seam's playback effect depends on the loop switch.
pub(super) fn loop_toggle(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    ui.checkbox(&mut ed.loop_on, "loop")
        .on_hover_text("loop this sample while a sampler voice lives (sampler playback only \u{b7} clips keep playing one-shot); the looped region is everything between the attack skip and the tail cut")
}

pub(super) fn loop_seam_curve(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    use crate::xfcurve::XfCurve;
    let cap = crate::kit::caption(ui, "seam curve \u{b7}", false).interact(egui::Sense::click());
    let before = ed.loop_xf_curve;
    let mut combo = egui::ComboBox::from_id_salt("se_loop_xfcurve")
        .selected_text(XfCurve::from_id(ed.loop_xf_curve).label())
        .show_ui(ui, crate::kit::searchable(|ui, find| {
            for a in [XfCurve::Linear, XfCurve::Sine, XfCurve::Cosine, XfCurve::ExpIn, XfCurve::ExpOut, XfCurve::Custom] {
                if !find.shows(a.label()) {
                    continue;
                }
                if ui.selectable_label(ed.loop_xf_curve == a.id(), egui::RichText::new(a.label()).small())
                    .on_hover_text("crossfade shape at the loop wrap (tail blends into head across the seam span); inert while the loop is off")
                    .clicked()
                {
                    ed.loop_xf_curve = a.id();
                }
            }
        }))
        .response
        .on_hover_text("how the loop tail fades into the head at each wrap; drawn in the preview at right, live from the next loop turn");
    // `show_ui` only reports the trigger response; the popup pick is the edit.
    if ed.loop_xf_curve != before {
        combo.mark_changed();
    }
    // Both surfaces are asset-side: Custom previews the linear fallback,
    // while the sampler uses the playing track's selected preset, if any.
    let preview = super::xf_shape_preview(ui, ed.loop_xf_curve, &[])
        .interact(egui::Sense::click())
        .on_hover_text("loop-seam shape \u{b7} left = the loop tail leaving the wrap, right = the head coming back in; curve height = the head's level at each point \u{b7} custom = the track's selected crossfade preset at play (linear while none is)");
    combo | cap | preview
}

pub(super) fn attack_skip(ui: &mut Ui, ed: &mut SampleEdit, len_ms: f32) -> Response {
    Number::within_sample(len_ms).cell(ui, crate::kit::SE_CAPTION_COL_W, |ui| {
        let cap = crate::kit::caption_cell(ui, "attack skip", crate::kit::SE_CAPTION_COL_W)
            .interact(egui::Sense::click());
        cap | loop_trim_ms(ui, &mut ed.attack_offset_ms, len_ms,
            "skip leading silence or click: sampler voices START here, and the loop region can never begin earlier; clips are unaffected")
    })
}

pub(super) fn tail_cut(ui: &mut Ui, ed: &mut SampleEdit, len_ms: f32) -> Response {
    let caption_w = text_width(ui, "tail cut", egui::TextStyle::Small);
    Number::within_sample(len_ms).cell(ui, caption_w, |ui| {
        let cap = crate::kit::caption(ui, "tail cut", false).interact(egui::Sense::click());
        cap | loop_trim_ms(ui, &mut ed.tail_cut_ms, len_ms,
            "cut this much off the end: voices STOP here and the loop wraps before it (the loop can never reach into the cut tail); clips are unaffected")
    })
}

fn loop_trim_ms(ui: &mut Ui, ms: &mut f32, len_ms: f32, help: &str) -> Response {
    Number::within_sample(len_ms).show(ui, ms, help, |b| b.speed(1.0).suffix(" ms")).0
}

/// Config ids -> the live set: unknown/duplicate ids drop (an id from a
/// newer build or a hand edit never errors); `[]` stays empty.
pub(super) fn load_ids(ids: &[String]) -> std::collections::BTreeSet<String> {
    let known = || TOOLS.iter().map(|t| t.id).chain(CLIP_TOOLS.iter().map(|t| t.0));
    ids.iter()
        .filter(|i| known().any(|id| id == i.as_str() || (default_on(id) && **i == hidden_id(id))))
        .cloned()
        .collect()
}

pub(super) fn is_shown(ids: &std::collections::BTreeSet<String>, id: &str) -> bool {
    if default_on(id) {
        !ids.contains(&hidden_id(id))
    } else {
        ids.contains(id)
    }
}

pub(super) fn is_enabled(app: &App, id: &str) -> bool {
    is_shown(&app.sample_header_tools, id)
}

/// Draw the enabled tools for this asset. Edits commit through `se_commit`;
/// audition and export use their own actions.
pub(super) fn draw_enabled(ui: &mut Ui, app: &mut App, asset: usize, key: &str, asset_name: &str, fence: egui::Rect) {
    for tool in tools(ui) {
        if default_on(tool.id) || !is_enabled(app, tool.id) {
            continue;
        }
        let stretch = tool.id == STRETCH;
        let (r, edit) = match tool.draw {
            ToolDraw::Edit(_) | ToolDraw::Timed(_) => {
                let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
                let len_ms = app.se_len_ms(app.assets[asset].data.len());
                let mut draw = |ui: &mut Ui| match tool.draw {
                    ToolDraw::Timed(draw) => draw(ui, &mut ed, len_ms),
                    ToolDraw::Edit(draw) => draw(ui, &mut ed),
                    _ => unreachable!("matched above"),
                };
                // Reserve a composite's cell so it wraps as a unit before drawing.
                let r = if let Some(width) = tool.width {
                    let size = egui::vec2(width.min(fence.width()), crate::kit::CLIP_ROW_H);
                    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), draw).inner
                } else {
                    draw(ui)
                };
                (r, Some(ed))
            }
            ToolDraw::EnvelopeAdsr => {
                let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
                let r = adsr_popup(ui, &mut ed, &app.assets[asset].data, app.sample_rate, key);
                (r, Some(ed))
            }
            ToolDraw::EnvelopeApplyAll => {
                let targets = app.env_apply_targets(key).count();
                let r = super::env_apply_all_button(ui, targets > 0);
                if r.clicked() {
                    app.request_env_apply_all(key, asset_name, targets);
                }
                (r, None)
            }
            ToolDraw::Audition => {
                let r = audition_button(ui, app, asset, key);
                if r.clicked() {
                    app.preview_asset(asset);
                }
                (r, None)
            }
            ToolDraw::Export => {
                header_export(ui, app, key, asset_name, fence);
                continue;
            }
            ToolDraw::Reset => {
                let r = super::sample_reset_button(ui, tool.label, app.sample_edits.get(key));
                if r.clicked() {
                    app.se_commit(key, SampleEdit::default(), true);
                }
                (r, None)
            }
        };
        if let Some(ed) = edit.filter(|_| r.changed()) {
            app.se_user_commit(ui.ctx(), key, ed, false);
        }
        // Readouts flow as their own cells, rather than forcing the whole
        // stretch group onto one wide row. Read the buffer after the commit.
        if !stretch {
            continue;
        }
        if let Some(asset) = app.se_asset(key).map(|i| &app.assets[i]) {
            let (source, edited) = app.se_duration_captions(key, asset.data.len());
            crate::kit::caption(ui, source, false).on_hover_text("Original sample duration");
            crate::kit::caption(ui, edited, false).on_hover_text("Rendered sample duration, after all edits");
        }
    }
}

fn adsr_popup(ui: &mut Ui, ed: &mut SampleEdit, data: &[f32], sample_rate: u32, key: &str) -> Response {
    use super::sample_envelope_controls;
    let mut r = ui.button("ADSR").on_hover_text("Edit attack, decay, sustain and release for this recording");
    let before = ed.clone();
    Popup::menu(&r)
        .id(r.id.with(key))
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(crate::kit::scrolled(|ui| {
            let (attack, release) = super::se_auto_env(data, sample_rate.max(48_000) as f64, ed);
            sample_envelope_controls::attack_decay(ui, ed, attack);
            sample_envelope_controls::sustain_release(ui, ed, release);
        }));
    if *ed != before {
        r.mark_changed();
    }
    r
}

/// The strip's right-click checklist. `band` is the whole strip, so it opens
/// from empty space and with every control hidden.
pub(super) fn picker(app: &mut App, band: &Response, over_strip: bool, has_sample: bool) {
    super::main_toolbar::checklist(band, over_strip, "sample_header_tool_picker", |ui| {
        crate::kit::caption(ui, "clip controls", false);
        let other_kind = clip_fade_ids(!has_sample);
        for (id, label, help) in CLIP_TOOLS.iter().filter(|t| !other_kind.contains(&t.0)) {
            let help = format!("Show or hide this control in the clip row. Does not change the clip \u{b7} {help}");
            choice(ui, app, "Clip row", id, label, help);
        }
        if has_sample {
            crate::kit::caption(ui, "sample tools", false);
            for tool in TOOLS {
                let help = format!("Show or hide this tool in the clip row. Does not change the sample \u{b7} {}", tool.help);
                choice(ui, app, "Sample tools", tool.id, tool.label, help);
            }
        }
    });
}

/// One checklist row. Only a choice that differs from the default is saved.
fn choice(ui: &mut Ui, app: &mut App, group: &str, id: &str, label: &str, help: String) {
    let mut on = is_enabled(app, id);
    if !ui.checkbox(&mut on, label).on_hover_text(help).changed() {
        return;
    }
    app.sample_header_tools.remove(id);
    app.sample_header_tools.remove(&hidden_id(id));
    if on != default_on(id) {
        app.sample_header_tools.insert(if on { id.to_owned() } else { hidden_id(id) });
    }
    app.save_config();
    app.status = format!("{group}: {label} {}", if on { "shown" } else { "hidden" });
}

#[test]
fn v1105_sample_tool_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for id in TOOLS.iter().map(|t| t.id).chain(CLIP_TOOLS.iter().map(|t| t.0)) {
        assert!(!id.is_empty() && ids.insert(id), "bad/duplicate tool id {id}");
    }
}
