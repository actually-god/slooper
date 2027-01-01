//! Shared per-recording envelope controls for Edit sample and the clip header.

use super::sample_header_tools::Number;
use crate::sample_edit::SampleEdit;
use crate::xfcurve::XfCurve;
use egui::{Response, RichText, Ui};

pub(super) fn attack_decay(ui: &mut Ui, ed: &mut SampleEdit, auto_attack: f64) {
    time(ui, &mut ed.env_attack_ms, auto_attack as f32, "attack", 0.1,
        "amplitude attack ramp at each note start (sampler playback only \u{b7} clips unaffected); auto = the shortest ramp that hides a start click and keeps a sharp attack; NOT attack skip");
    time(ui, &mut ed.env_decay_ms, 0.0, "decay", 0.5,
        "time from the attack peak down to the sustain level (auto = 0: no decay stage)");
}

pub(super) fn sustain_release(ui: &mut Ui, ed: &mut SampleEdit, auto_release: f64) {
    let level = Number { rail: 0.0..=1.0, typed: 0.0..=1.0, finest: None, decimals: 2, widest: WIDEST };
    field(ui, &mut ed.env_sustain, 1.0, "sustain", "", &level, 0.005,
        "level held after the decay, 0..1 (auto = 1: full level, no audible decay)");
    time(ui, &mut ed.env_release_ms, auto_release as f32, "release", 0.5,
        "ramp-out on note-off, tail cut and sample end (sampler playback only); auto = the shortest end-click ramp");
}

/// Longest usual readout: the automatic release tops out at 10 ms.
const WIDEST: &str = "10.0 ms (auto)";

fn time(ui: &mut Ui, value: &mut Option<f32>, fallback: f32, label: &str, speed: f64, help: &str) {
    let range = 0.0..=crate::synth::ENV_MAX_MS;
    let ms = Number { rail: range.clone(), typed: range, finest: Some(0.1), decimals: 1, widest: WIDEST };
    field(ui, value, fallback, label, " ms", &ms, speed, help);
}

/// An unset value shows the automatic one, marked "(auto)", until it is edited.
#[expect(clippy::too_many_arguments, reason = "the unit, box speed and hover are explicit in each field")]
fn field(ui: &mut Ui, value: &mut Option<f32>, fallback: f32, label: &str, units: &str, number: &Number, speed: f64, help: &str) {
    let mut next = value.unwrap_or(fallback);
    let suffix = if value.is_some() { units.to_owned() } else { format!("{units} (auto)") };
    let edited = number.cell(ui, crate::kit::SE_CAPTION_COL_W, |ui| {
        crate::kit::caption_cell(ui, label, crate::kit::SE_CAPTION_COL_W).on_hover_text(help);
        number.show(ui, &mut next, help, |b| b.speed(speed).max_decimals(number.decimals).suffix(suffix)).1
    });
    if edited {
        *value = Some(next);
    }
}

pub(super) fn curve(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let cur_id = ed.env_curve.unwrap_or(0);
    let suffix = if ed.env_curve.is_none() { " (auto)" } else { "" };
    let mut picked = None;
    let mut response = egui::ComboBox::from_id_salt("se_env_curve")
        .selected_text(format!("curve: {}{suffix}", XfCurve::from_id(cur_id).label()))
        .show_ui(ui, crate::kit::searchable(|ui, find| {
            for k in [XfCurve::Linear, XfCurve::Sine, XfCurve::Cosine, XfCurve::ExpIn, XfCurve::ExpOut, XfCurve::Log] {
                if find.shows(k.label())
                    && ui.selectable_label(cur_id == k.id(), RichText::new(k.label()).small())
                        .on_hover_text("envelope curve shape: how the attack / decay / release ramps move")
                        .clicked()
                {
                    picked = Some(k.id());
                }
            }
        }))
        .response
        .on_hover_text("envelope curve shape for the attack, decay and release ramps (auto = linear)");
    // ComboBox's button does not report a selection as a value change.
    if let Some(id) = picked.filter(|id| Some(*id) != ed.env_curve) {
        ed.env_curve = Some(id);
        response.mark_changed();
    }
    response
}

pub(super) fn auto(ui: &mut Ui, ed: &mut SampleEdit, label: &str) -> Response {
    let explicit = ed.env_attack_ms.is_some() || ed.env_decay_ms.is_some()
        || ed.env_sustain.is_some() || ed.env_release_ms.is_some() || ed.env_curve.is_some();
    let mut response = ui.add_enabled(explicit, egui::Button::new(label).small())
        .on_hover_text("return all five envelope controls to the automatic declick values")
        .on_disabled_hover_text("the envelope already follows the automatic declick values");
    if response.clicked() {
        ed.env_attack_ms = None;
        ed.env_decay_ms = None;
        ed.env_sustain = None;
        ed.env_release_ms = None;
        ed.env_curve = None;
        response.mark_changed();
    }
    response
}
