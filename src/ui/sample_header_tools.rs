//! v1105 (card t_f5effa73): the configurable "sample" tool group in the
//! selected-clip header strip (`clip_props_strip`). A registry of sample-editor
//! controls with STABLE ids; the user right-clicks the group to show/hide
//! each one. Membership is pure visibility (the checklist never edits a
//! value); every tool draws through the SAME renderer the editor window
//! uses. Edits commit through `App::se_commit`; audition uses the existing
//! preview action, and export shares the editor's per-asset draft and save action.

use super::App;
use crate::sample_edit::{Curve, SampleEdit};
use egui::{Popup, PopupCloseBehavior, Response, SetOpenCommand, Ui};

pub(super) struct Tool {
    /// Stable preference key, independent of label and order.
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Width to reserve before drawing a composite control. A single widget
    /// can report its own width to the wrapping row (`None`).
    width: Option<f32>,
    draw: ToolDraw,
}

enum ToolDraw {
    /// Draw against the edit record; changes go through the shared commit path.
    Edit(fn(&mut Ui, &mut SampleEdit) -> Response),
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
        width: Some(crate::kit::CLIP_SLIDER_W),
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
        draw: ToolDraw::Edit(header_stretch_ratio),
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
        help: "Fade up at the start of the sample (not a clip fade)",
        width: Some(crate::kit::SAMPLE_FADE_TOOL_W),
        draw: ToolDraw::Edit(|ui, ed| fade_in(ui, ed, "sample fade in")),
    },
    Tool {
        id: "fade-out",
        label: "Sample fade out",
        help: "Fade down at the end of the sample (not a clip fade)",
        width: Some(crate::kit::SAMPLE_FADE_TOOL_W),
        draw: ToolDraw::Edit(|ui, ed| fade_out(ui, ed, "sample fade out")),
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
        width: Some(crate::kit::CLIP_SLIDER_W),
        draw: ToolDraw::Edit(attack_skip),
    },
    Tool {
        id: "tail-cut",
        label: "Tail cut",
        help: "Cut the end of the sample in sampler voices only",
        width: Some(crate::kit::CLIP_SLIDER_W),
        draw: ToolDraw::Edit(tail_cut),
    },
    Tool {
        id: "reset",
        label: "Reset sample",
        help: RESET_HELP,
        width: None,
        draw: ToolDraw::Reset,
    },
];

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

fn header_export(ui: &mut Ui, app: &mut App, key: &str, asset_name: &str, fence: egui::Rect) -> bool {
    let sp = ui.spacing();
    let button_text = ui.painter().layout_no_wrap(
        EXPORT_LABEL.to_owned(), egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color(),
    );
    let button_w = (button_text.size().x.ceil() + 2.0 * sp.button_padding.x).max(sp.interact_size.x);
    let width = crate::kit::SE_EXPORT_NAME_W + sp.item_spacing.x + button_w;
    let name = app.se_export_name(key, asset_name);
    let (field, button) = ui.allocate_ui_with_layout(
        egui::vec2(width.min(fence.width()), crate::kit::CLIP_ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| export_controls(ui, key, name),
    ).inner;
    if button.clicked() {
        app.se_save_draft(key);
    }
    field.secondary_clicked() || button.secondary_clicked()
}

/// The editor and header use the same value-entry widget and limits.
pub(super) fn stretch_ratio(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let caption = crate::kit::caption(ui, STRETCH, false).on_hover_text(STRETCH_HELP);
    let before = ed.stretch;
    let slider = ui.add_sized(
        [crate::kit::CLIP_SLIDER_W, crate::kit::CLIP_SLIDER_H],
        crate::kit::filled_slider(&mut ed.stretch, STRETCH_RANGE)
            .logarithmic(true)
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

fn header_stretch_ratio(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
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

// Hover-only captions and the drag-only ratio rail do not report a
// secondary click. Hit-test their visible rects without claiming clicks
// over the value field or stealing its primary click-to-type gesture.
fn secondary_on(ui: &Ui, response: &Response) -> bool {
    ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary))
        && ui.rect_contains_pointer(response.rect)
}

const PITCH_HELP: &str = "whole-sample pitch offset in cents (100 ct = 1 semitone; + raises, \u{2212} lowers)";
const BEND_HELP: &str = "Edit the start and end pitch offsets, choose a curve and preview the sweep";

fn cents(ui: &mut Ui, value: &mut f32, help: &str) -> Response {
    let before = *value;
    let response = ui.add(
        egui::DragValue::new(value)
            .range(-2400.0..=2400.0)
            .speed(5.0)
            .custom_formatter(|v, decimals| format!("{v:+.*}", *decimals.start()))
            .suffix(" ct"),
    ).on_hover_text(help);
    // Secondary drag must not edit the value while reaching for the picker.
    let _ = super::p_changed(&response, before, value);
    response
}

pub(super) fn pitch_control(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let caption = crate::kit::caption_cell(ui, "pitch", crate::kit::SE_CAPTION_COL_W)
        .interact(egui::Sense::click()).on_hover_text(PITCH_HELP);
    caption | cents(ui, &mut ed.pitch_cents, PITCH_HELP)
}

/// Render the editor's existing bend row, including its effective curve and
/// fixed-scale preview. Report whether the curve menu owned the input at the
/// start of this frame (used only by the compact popup's dismissal policy).
pub(super) fn bend_controls(ui: &mut Ui, ed: &mut SampleEdit) -> bool {
    crate::kit::caption_cell(ui, "start", crate::kit::SE_CAPTION_COL_W);
    cents(ui, &mut ed.bend_start_cents,
        "pitch-bend offset at the START of the sample, in cents (100 ct = 1 semitone; the preview's left end)");
    crate::kit::caption(ui, "end", false);
    cents(ui, &mut ed.bend_end_cents,
        "pitch-bend offset at the END of the sample, in cents (the preview's right end)");
    crate::kit::caption(ui, "curve", false);
    let curve_id = "se_bend_curve";
    let menu_was_open = egui::ComboBox::is_open(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(curve_id)));
    egui::ComboBox::from_id_salt(curve_id)
        .selected_text(super::se_bend_shape_name(ed.bend_shape))
        .show_ui(ui, |ui| {
            // Flat is fade-only; legacy Flat bends render and read as Linear.
            for k in Curve::ALL.into_iter().filter(|k| *k != Curve::Flat) {
                if ui.selectable_label(super::se_bend_shape_name(ed.bend_shape) == k.name(), k.name())
                    .on_hover_text("how the pitch offset travels from start to end")
                    .clicked()
                {
                    ed.bend_shape = k;
                }
            }
        })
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
    let popup = Popup::from_response(&button)
        .id(id)
        .open_bool(&mut open)
        .close_behavior(PopupCloseBehavior::IgnoreClicks)
        .show(|ui| ui.horizontal_wrapped(|ui| bend_controls(ui, ed)).inner);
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

pub(super) fn fade_in(ui: &mut Ui, ed: &mut SampleEdit, label: &str) -> Response {
    fade(ui, label, &mut ed.fade_in_ms, &mut ed.fade_in)
}

pub(super) fn fade_out(ui: &mut Ui, ed: &mut SampleEdit, label: &str) -> Response {
    fade(ui, label, &mut ed.fade_out_ms, &mut ed.fade_out)
}

/// One sample fade renderer for the editor and the header. The caption is
/// surface-specific; the asset values and both controls are not.
fn fade(ui: &mut Ui, label: &str, ms: &mut f32, curve: &mut Curve) -> Response {
    let caption = crate::kit::caption_cell(ui, label, crate::kit::SE_CAPTION_COL_W)
        .interact(egui::Sense::click())
        .on_hover_text("Edits the sample itself, not this clip's fade");
    let before_ms = *ms;
    let time = ui.add(egui::DragValue::new(ms).range(0.0..=60_000.0).speed(1.0).suffix(" ms"))
        .on_hover_text("Sample fade length (drag the matching handle in the sample editor for the same edit)");
    // DragValue also reacts to secondary drags. Those must never edit the sample.
    let edited_time = super::p_changed(&time, before_ms, ms);
    let before_curve = *curve;
    let picker = egui::ComboBox::from_id_salt(("se-curve", label))
        // Keep the existing ComboBox geometry; use the kit's compact label
        // text so the closed readout fits even in the docked header.
        .selected_text(egui::RichText::new(format!("curve: {}", curve.name())).small())
        .wrap_mode(egui::TextWrapMode::Extend)
        .show_ui(ui, |ui| {
            for k in Curve::ALL {
                if ui.selectable_label(*curve == k, k.name()).on_hover_text("fade curve shape: how the gain ramps").clicked() {
                    *curve = k;
                }
            }
        })
        .response
        .on_hover_text("fade curve shape: how the gain ramps");
    // ComboBox does not mark its button changed for a menu selection. Also
    // don't fold in the raw DragValue's changed flag if p_changed rejected it.
    let mut response = caption | picker;
    if time.secondary_clicked() {
        response |= time;
    }
    if edited_time || *curve != before_curve {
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
        .show_ui(ui, |ui| {
            for a in [XfCurve::Linear, XfCurve::Sine, XfCurve::Cosine, XfCurve::ExpIn, XfCurve::ExpOut, XfCurve::Custom] {
                if ui.selectable_label(ed.loop_xf_curve == a.id(), egui::RichText::new(a.label()).small())
                    .on_hover_text("crossfade shape at the loop wrap (tail blends into head across the seam span); inert while the loop is off")
                    .clicked()
                {
                    ed.loop_xf_curve = a.id();
                }
            }
        })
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

pub(super) fn attack_skip(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let cap = crate::kit::caption_cell(ui, "attack skip", crate::kit::SE_CAPTION_COL_W)
        .interact(egui::Sense::click());
    cap | loop_trim_ms(ui, &mut ed.attack_offset_ms,
        "skip leading silence or click: sampler voices START here, and the loop region can never begin earlier; clips are unaffected")
}

pub(super) fn tail_cut(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let cap = crate::kit::caption(ui, "tail cut", false).interact(egui::Sense::click());
    cap | loop_trim_ms(ui, &mut ed.tail_cut_ms,
        "cut this much off the end: voices STOP here and the loop wraps before it (the loop can never reach into the cut tail); clips are unaffected")
}

fn loop_trim_ms(ui: &mut Ui, ms: &mut f32, help: &str) -> Response {
    let before = *ms;
    let r = ui.add(egui::DragValue::new(ms).range(0.0..=60_000.0).speed(1.0).suffix(" ms"))
        .on_hover_text(help);
    // Secondary dragging must never edit the sample on the way to its
    // toolbar menu. The same primary/keyboard rule applies in the editor.
    let _ = super::p_changed(&r, before, ms);
    r
}

/// Config ids -> the live set: unknown/duplicate ids drop (an id from a
/// newer build or a hand edit never errors); `[]` stays empty.
pub(super) fn load_ids(ids: &[String]) -> std::collections::BTreeSet<String> {
    ids.iter()
        .filter(|i| TOOLS.iter().any(|t| t.id == i.as_str()))
        .cloned()
        .collect()
}

pub(super) fn is_enabled(app: &App, id: &str) -> bool {
    app.sample_header_tools.contains(id)
}

/// Draw the enabled tools for this asset. Edits commit through `se_commit`;
/// audition and export use their own actions. A right-click opens the checklist.
pub(super) fn draw_enabled(ui: &mut Ui, app: &mut App, asset: usize, key: &str, asset_name: &str, fence: egui::Rect) -> bool {
    let mut right = false;
    for tool in tools(ui) {
        if !is_enabled(app, tool.id) {
            continue;
        }
        let stretch = tool.id == STRETCH;
        let (r, edit) = match tool.draw {
            ToolDraw::Edit(draw) => {
                let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
                // Reserve a composite's cell so it wraps as a unit before drawing.
                let r = if let Some(width) = tool.width {
                    let size = egui::vec2(width.min(fence.width()), crate::kit::CLIP_ROW_H);
                    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        draw(ui, &mut ed)
                    }).inner
                } else {
                    draw(ui, &mut ed)
                };
                (r, Some(ed))
            }
            ToolDraw::EnvelopeAdsr => {
                let mut ed = app.sample_edits.get(key).cloned().unwrap_or_default();
                let r = adsr_popup(ui, &mut ed, &app.assets[asset].data, app.sample_rate, key);
                (r, Some(ed))
            }
            ToolDraw::EnvelopeApplyAll => {
                let targets = app.env_apply_targets(&app.assets[asset].path).count();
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
                right |= header_export(ui, app, key, asset_name, fence);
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
        // Stretch's rail and captions, and disabled buttons such as Auto,
        // can open the checklist without a secondary-click response.
        right |= r.secondary_clicked() || (stretch && secondary_on(ui, &r))
            || (!r.enabled() && r.contains_pointer()
                && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary)));
        if let Some(ed) = edit.filter(|_| r.changed()) {
            app.se_commit(key, ed, false);
        }
        // Readouts flow as their own cells, rather than forcing the whole
        // stretch group onto one wide row. Read the buffer after the commit.
        if !stretch {
            continue;
        }
        if let Some(asset) = app.assets.iter().find(|a| a.path.to_string_lossy() == key) {
            let (source, edited) = app.se_duration_captions(key, asset.data.len());
            let source = crate::kit::caption(ui, source, false).on_hover_text("Original sample duration");
            let edited = crate::kit::caption(ui, edited, false).on_hover_text("Rendered sample duration, after all edits");
            right |= secondary_on(ui, &source) || secondary_on(ui, &edited);
        }
    }
    right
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
            sample_envelope_controls::ads(ui, ed, attack);
            sample_envelope_controls::release(ui, ed, release);
        }));
    if *ed != before {
        r.mark_changed();
    }
    r
}

/// The right-click checklist. Anchored on the group's caption (always
/// present, so it opens with zero tools enabled); `right_clicked` is any
/// group member's secondary click this frame.
pub(super) fn picker(app: &mut App, anchor: &Response, right_clicked: bool) {
    let open = right_clicked.then_some(SetOpenCommand::Bool(true));
    Popup::menu(anchor)
        .id(egui::Id::new("sample_header_tool_picker"))
        .open_memory(open)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(crate::kit::scrolled(|ui| {
            crate::kit::caption(ui, "sample tools", false);
            for tool in TOOLS {
                let mut on = is_enabled(app, tool.id);
                if ui
                    .checkbox(&mut on, tool.label)
                    .on_hover_text(format!(
                        "Show or hide this tool in the header. Does not change the sample \
                         \u{b7} {}",
                        tool.help
                    ))
                    .changed()
                {
                    if on {
                        app.sample_header_tools.insert(tool.id.to_owned());
                    } else {
                        app.sample_header_tools.remove(tool.id);
                    }
                    app.save_config();
                    app.status = format!(
                        "Sample tools: {} {}",
                        tool.label,
                        if on { "shown" } else { "hidden" }
                    );
                }
            }
        }));
}

#[test]
fn v1105_sample_tool_ids_are_unique() {
    let mut ids = std::collections::HashSet::new();
    for t in TOOLS {
        assert!(!t.id.is_empty() && ids.insert(t.id), "bad/duplicate tool id {}", t.id);
    }
}
