//! v1304: one cycle of `tri_osc`'s mixed oscillators, built from the live
//! settings the way `synths/tri_osc.rs` builds its mix.
use crate::{kit, synth};
use std::f64::consts::{PI, TAU};

/// (param index, start of its label) of the controls the mix depends on. A
/// replaced `tri_osc.rs` with another layout gets no trace rather than a wrong
/// one; a copy from before the pickers ("waveform (0sine ...") still matches.
const PARAMS: [(usize, &str); 3] = [(1, "waveform"), (3, "sub"), (4, "detune cents")];

/// Mix level at the top of the bed: above the peak of any slider setting, so
/// the trace grows with the sub level instead of being rescaled.
const FULL: f64 = 3.2;

/// `osc` of `tri_osc.rs`: the harmonic-limited waveforms.
fn osc(p: f64, mode: i32) -> f64 {
    let odd = || (0..5).map(|n| (n, f64::from(2 * n + 1)));
    match mode {
        0 => p.sin(),
        1 => {
            let s: f64 = odd().map(|(n, k)| (if n % 2 == 0 { 1.0 } else { -1.0 }) * (k * p).sin() / (k * k)).sum();
            s * 8.0 / (PI * PI) * 1.25
        }
        2 => (1..=8).map(|k| (f64::from(k) * p).sin() / f64::from(k)).sum::<f64>() * 2.0 / PI * 1.05,
        _ => odd().map(|(_, k)| (k * p).sin() / k).sum::<f64>() * 4.0 / PI * 0.95,
    }
}

pub(super) fn show(ui: &mut egui::Ui, desc: &synth::SynthDesc, values: &[f32]) {
    if values.len() < desc.params.len() || PARAMS.iter().any(|&(k, l)| desc.params.get(k).is_none_or(|p| !p.label.starts_with(l))) {
        return;
    }
    let [waveform, sub, detune] = PARAMS.map(|(k, _)| values[k].clamp(desc.params[k].min, desc.params[k].max));
    let mode = (waveform + 0.5) as i32;
    let cents = (f64::from(detune) / 1200.0).exp2();

    ui.label(kit::section_title("Oscillator mix \u{b7} one sub cycle"));
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), kit::TRI_VIEW_H), egui::Sense::hover());
    response.on_hover_text(
        "The oscillators as a new note starts them, before the filter and gain: main, detuned twin and sub. \
         One sub cycle is two of the main oscillator. The twin drifts further out as the note holds.",
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = kit::active_palette();
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 2.0, pal.spec_bed);
    let mid = rect.center().y;
    p.hline(rect.x_range(), mid, egui::Stroke::new(1.0, pal.muted));

    let half = f64::from(rect.height() * 0.5 - 3.0);
    let points = (0..=512).map(|i| {
        let u = f64::from(i) / 512.0;
        let phase = u * 2.0 * TAU; // the main oscillator's
        let mix = osc(phase, mode) + 0.7 * osc(phase * cents, mode) + f64::from(sub) * (phase * 0.5).sin();
        egui::pos2(rect.left() + u as f32 * rect.width(), mid - (mix / FULL * half) as f32)
    });
    p.add(egui::Shape::line(points.collect(), egui::Stroke::new(1.5, pal.spec_trace)));
}
