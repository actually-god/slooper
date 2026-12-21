//! Shared per-recording envelope controls for Edit sample and the clip header.

use crate::sample_edit::SampleEdit;
use crate::xfcurve::XfCurve;
use egui::{Response, RichText, Ui};

pub(super) fn ads(ui: &mut Ui, ed: &mut SampleEdit, auto_attack: f64) {
    for (value, fallback, label, units, max, speed, decimals, help) in [
        (&mut ed.env_attack_ms, auto_attack as f32, "attack ", " ms", crate::synth::ENV_MAX_MS, 0.1, 1,
            "amplitude attack ramp at each note start (sampler playback only \u{b7} clips unaffected); auto = the shortest ramp that hides a start click and keeps a sharp attack; NOT attack skip"),
        (&mut ed.env_decay_ms, 0.0, "decay ", " ms", crate::synth::ENV_MAX_MS, 0.5, 1,
            "time from the attack peak down to the sustain level (auto = 0: no decay stage)"),
        (&mut ed.env_sustain, 1.0, "sustain ", "", 1.0, 0.005, 2,
            "level held after the decay, 0..1 (auto = 1: full level, no audible decay)"),
    ] {
        time_or_level(ui, value, fallback, label, units, max, speed, decimals, help);
    }
}

pub(super) fn release(ui: &mut Ui, ed: &mut SampleEdit, auto_release: f64) {
    time_or_level(ui, &mut ed.env_release_ms, auto_release as f32, "release ", " ms", crate::synth::ENV_MAX_MS, 0.5, 1,
        "ramp-out on note-off, tail cut and sample end (sampler playback only); auto = the shortest end-click ramp");
}

#[expect(clippy::too_many_arguments, reason = "DragValue range, formatting and hover are explicit in each field spec")]
fn time_or_level(ui: &mut Ui, value: &mut Option<f32>, fallback: f32, label: &str, units: &str, max: f32, speed: f64, decimals: usize, help: &str) {
    let before = value.unwrap_or(fallback);
    let mut next = before;
    let suffix = if value.is_some() { units.to_owned() } else { format!("{units} (auto)") };
    let response = ui.add(egui::DragValue::new(&mut next)
        .range(0.0..=max).speed(speed).max_decimals(decimals).prefix(label).suffix(suffix))
        .on_hover_text(help);
    if super::p_changed(&response, before, &mut next) {
        *value = Some(next);
    }
}

pub(super) fn curve(ui: &mut Ui, ed: &mut SampleEdit) -> Response {
    let cur_id = ed.env_curve.unwrap_or(0);
    let suffix = if ed.env_curve.is_none() { " (auto)" } else { "" };
    let mut picked = None;
    let mut response = egui::ComboBox::from_id_salt("se_env_curve")
        .selected_text(format!("curve: {}{suffix}", XfCurve::from_id(cur_id).label()))
        .show_ui(ui, |ui| {
            for k in [XfCurve::Linear, XfCurve::Sine, XfCurve::Cosine, XfCurve::ExpIn, XfCurve::ExpOut, XfCurve::Log] {
                if ui.selectable_label(cur_id == k.id(), RichText::new(k.label()).small())
                    .on_hover_text("envelope curve shape: how the attack / decay / release ramps move")
                    .clicked()
                {
                    picked = Some(k.id());
                }
            }
        })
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
