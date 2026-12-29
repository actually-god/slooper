//! v1303: the granular instrument's source sample with one grain's window,
//! placed and sized from the live sliders the way `synths/granular.rs` does.
use super::{asset_wave, App};
use crate::{kit, midi, synth, tune};

/// (param index, label) of the sliders the window depends on. A replaced
/// `granular.rs` with another layout gets no view rather than a wrong one.
const PARAMS: [(usize, &str); 6] =
    [(0, "asset"), (2, "grain ms"), (4, "spray ms"), (5, "pitch st"), (7, "scan speed"), (8, "window shape")];

/// Looked up apart from `PARAMS`: an edited copy of the older script lacks it.
pub(super) const START: (usize, &str) = (9, "start %");

/// The key picks the start position and `START` moves it: show middle C.
const KEY: u8 = 60;

/// A grain that loops the sample more often than this is drawn as flat lines.
const MAX_LAPS: f64 = 12.0;

/// The frame range `a..b` of a looping `len`-frame buffer as on-screen pieces.
fn wrapped(a: f64, b: f64, len: f64) -> Vec<(f64, f64)> {
    if b - a >= len {
        return vec![(0.0, len)];
    }
    let start = a.rem_euclid(len);
    let end = start + (b - a);
    if end <= len {
        vec![(start, end)]
    } else {
        vec![(start, len), (0.0, end - len)]
    }
}

/// The grain envelope of `granular.rs` at `t` (0..1 of a `secs`-long grain):
/// Hann mixed by `shape` with a square that has 1 ms ramps, shorter in a grain
/// too short for them.
fn envelope(t: f64, secs: f64, shape: f64) -> f64 {
    let hann = 0.5 * (1.0 - (std::f64::consts::TAU * t).cos());
    let square = (t.min(1.0 - t) / (0.001 / secs).min(0.001 / 0.0014)).min(1.0);
    shape * hann + (1.0 - shape) * square
}

/// Hover text for a slider whose name does not say enough.
pub(super) fn slider_note(stem: &str, label: &str) -> Option<&'static str> {
    if stem != "granular" {
        return None;
    }
    match label {
        l if l == START.1 => Some(
            "Moves where grains start reading the sample, counted from the spot each key picks and wrapping at \
             both ends. Held notes follow it: their next grains start at the new spot.",
        ),
        "grain ms" | "density Hz" => Some(
            "With grains over 200 ms or density over 120 Hz, dense clouds are turned down to keep the volume \
             in check, and at most 512 grains sound at once: held notes share them by starting fewer each.",
        ),
        "scan speed" => Some("How fast a held note moves through the sample. Below 0 it moves backwards."),
        _ => None,
    }
}

pub(super) fn show(app: &mut App, ui: &mut egui::Ui, desc: &synth::SynthDesc, values: &[f32]) {
    if values.len() < desc.params.len() || PARAMS.iter().any(|&(k, l)| desc.params.get(k).is_none_or(|p| p.label != l)) {
        return;
    }
    let [asset, size_ms, spray_ms, pitch, scan, shape] =
        PARAMS.map(|(k, _)| f64::from(values[k].clamp(desc.params[k].min, desc.params[k].max)));
    let offset = match desc.params.get(START.0) {
        Some(p) if p.label == START.1 => f64::from(values[START.0].clamp(p.min, p.max)) / 100.0,
        _ => 0.0,
    };

    ui.label(kit::section_title(format!("Grain window \u{b7} key {}", midi::note_name(KEY))));
    let w = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, kit::GRAIN_VIEW_H), egui::Sense::hover());
    response.on_hover_text(
        "Where this key's grains read the sample; other keys start elsewhere, and start % moves them all. \
         Outline: one grain (size, pitch and window shape; grains vary around it by 30% in length and by \
         scatter). Shaded: where spray can put its start. Bottom bar: how far scan moves that start in one second, \
         left of it when scan is negative. Flat lines: the grain runs through the whole sample many times.",
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = kit::active_palette();
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 2.0, pal.spec_bed);

    // Asset ids are table indices; the DSP truncates the slider value.
    let asset = asset as usize;
    let len = app.assets.get(asset).map_or(0, |a| a.data.len()) as f64;
    let cols = (rect.width() as usize).clamp(1, 4096);
    let wave = if len > 0.0 { asset_wave(app, asset as u32, cols) } else { None };
    let Some(wave) = wave else {
        p.text(rect.center(), egui::Align2::CENTER_CENTER, "no sample",
            egui::FontId::proportional(10.0), pal.spec_txt);
        return;
    };
    let mid = rect.center().y;
    let half = rect.height() * 0.5 - 3.0;
    for (i, [lo, hi]) in wave.iter().enumerate() {
        let x = rect.left() + (i as f32 + 0.5) * rect.width() / wave.len() as f32;
        let top = mid - hi.clamp(-1.0, 1.0) * half;
        p.vline(x, top..=(mid - lo.clamp(-1.0, 1.0) * half).max(top + 1.0), egui::Stroke::new(1.0, pal.spec_txt));
    }

    // All positions below are frames of the sample, which is at engine rate.
    let rate = match app.backend.engine.sample_rate() {
        0 => 48_000.0,
        sr => f64::from(sr),
    };
    let picked = (tune::tune_key(KEY) + 69.0).clamp(0.0, 127.0) / 127.0 * len * 0.999;
    let start = (picked + offset * len).rem_euclid(len);
    let secs = size_ms / 1000.0;
    let span = secs * rate * (pitch / 12.0).exp2();
    let x = |frame: f64| rect.left() + (frame / len) as f32 * rect.width();

    let spray = spray_ms / 1000.0 * rate;
    if spray > 0.0 {
        for (a, b) in wrapped(start - spray, start + spray, len) {
            let band = egui::Rect::from_x_y_ranges(x(a)..=x(b), rect.y_range());
            p.rect_filled(band, 0.0, pal.accent.gamma_multiply(0.25));
            // The wash alone is faint; a top edge marks the range at full tone.
            p.hline(band.x_range(), rect.top() + 1.0, egui::Stroke::new(2.0, pal.accent));
        }
    }
    if scan != 0.0 {
        let to = start + scan * rate;
        for (a, b) in wrapped(start.min(to), start.max(to), len) {
            p.hline(x(a)..=x(b), rect.bottom() - 1.5, egui::Stroke::new(3.0, pal.warn));
        }
    }

    let y = |t: f64| rect.bottom() - 3.0 - envelope(t, secs, shape) as f32 * (rect.height() - 6.0);
    let stroke = egui::Stroke::new(1.5, pal.accent);
    p.vline(x(start), rect.y_range(), egui::Stroke::new(1.0, pal.accent));
    if span > MAX_LAPS * len {
        // Each pass is level across the sample; the second half repeats the first.
        for i in 0..12 {
            p.hline(rect.x_range(), y((f64::from(i) + 0.5) / 24.0), stroke);
        }
        return;
    }
    // One segment per step, with a step on every loop point so none crosses it.
    let ramp = (0.001 / secs).min(0.5);
    let mut ts: Vec<f64> = (0..=64).map(|i| f64::from(i) / 64.0).chain([ramp, 1.0 - ramp]).collect();
    ts.extend((1..).map(|lap| (f64::from(lap) * len - start) / span).take_while(|&t| t < 1.0));
    ts.sort_by(f64::total_cmp);
    for pair in ts.windows(2) {
        let (a, b) = (start + pair[0] * span, start + pair[1] * span);
        let lap = ((a + b) * 0.5 / len).floor() * len;
        p.line_segment([egui::pos2(x(a - lap), y(pair[0])), egui::pos2(x(b - lap), y(pair[1]))], stroke);
    }
}
