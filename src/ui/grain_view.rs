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

/// The settings with a handle in the view, as indices of `PARAMS`.
pub(super) const GRAIN: usize = PARAMS[1].0;
pub(super) const SPRAY: usize = PARAMS[2].0;

/// The key picks the start position and `START` moves it: show middle C.
const KEY: u8 = 60;

/// v2360: a spot in the view that drags one setting.
#[derive(Clone, Copy)]
struct Handle {
    param: usize,
    /// Which way a longer value goes; the shading has an edge on either side.
    dir: f32,
    /// The mark it moves, and the grip beside it. Each setting has its own
    /// height, so grips stay apart when the marks share one spot.
    edge: f32,
    grip: egui::Pos2,
}

/// The handle a held press owns, where that press was, and the values then.
#[derive(Clone, Copy)]
struct Drag {
    param: usize,
    dir: f32,
    press: f32,
    edge: f32,
    value: f32,
}

/// The handle under `pos`: the nearest grip, else the nearest edge at any
/// height. Presses and the cursor both ask here.
fn hit(handles: &[Handle], pos: egui::Pos2) -> Option<Handle> {
    let near = |reach: f32, far: &dyn Fn(&Handle) -> f32| {
        handles.iter().map(|h| (far(h), *h)).filter(|(d, _)| *d <= reach).min_by(|a, b| a.0.total_cmp(&b.0))
    };
    near(10.0, &|h| h.grip.distance(pos)).or_else(|| near(4.0, &|h| (h.edge - pos.x).abs())).map(|(_, h)| h)
}

/// `ms` after its edge was dragged `dx` points outwards, in a view `width` wide
/// that shows `lap` ms. The edge stays with the pointer, except that a point
/// changes short lengths by a tenth at most (a point can be 400 ms of a long
/// sample), and lengths beyond the whole view by 1% at least.
fn dragged_ms(ms: f64, dx: f64, lap: f64, width: f64) -> f64 {
    let point = lap / width;
    let mut v = ms;
    let mut left = dx.abs();
    while left > 0.0 {
        let step = if v > lap { point.max(0.01 * v) } else { point.min(0.1 * (v + 1.0)) };
        v = (v + step * left.min(1.0) * dx.signum()).max(0.0);
        left -= 1.0;
    }
    v
}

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
             in check, and about 512 grains sound at once at most: held notes share them by starting fewer each.",
        ),
        "scan speed" => Some("How fast a held note moves through the sample. Below 0 it moves backwards."),
        _ => None,
    }
}

/// Draws the view. Returns the setting its handles changed in this frame and the
/// new value; the caller applies it the way it applies that setting's slider.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, desc: &synth::SynthDesc, values: &[f32]) -> Option<(usize, f32)> {
    if values.len() < desc.params.len() || PARAMS.iter().any(|&(k, l)| desc.params.get(k).is_none_or(|p| p.label != l)) {
        return None;
    }
    let [asset, mut size_ms, mut spray_ms, pitch, scan, shape] =
        PARAMS.map(|(k, _)| f64::from(values[k].clamp(desc.params[k].min, desc.params[k].max)));
    let start_desc = desc.params.get(START.0).filter(|p| p.label == START.1);
    let mut start_pct = start_desc.map_or(0.0, |p| f64::from(values[START.0].clamp(p.min, p.max)));

    ui.label(kit::section_title(format!("Grain window \u{b7} key {}", midi::note_name(KEY))));
    let w = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, kit::GRAIN_VIEW_H), egui::Sense::drag());
    let response = response.on_hover_text(
        "Drag a dot, or the line or edge beside it: start in the middle, spray at the top, grain length at the \
         bottom.\nWhere this key's grains read the sample; other keys start elsewhere, and start % moves them all. \
         Outline: one grain (size, pitch and window shape; grains vary around it by 30% in length and by \
         scatter). Shaded: where spray can put its start. Bottom bar: how far scan moves that start in one second, \
         left of it when scan is negative. Flat lines: the grain runs through the whole sample many times.",
    );
    if !ui.is_rect_visible(rect) {
        return None;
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
        return None;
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
    let speed = rate * (pitch / 12.0).exp2();
    let x = |frame: f64| rect.left() + (frame / len) as f32 * rect.width();
    let r = kit::SAMPLE_FADE_RING_R;
    let handles = |start_pct: f64, size_ms: f64, spray_ms: f64| {
        let start = (picked + start_pct / 100.0 * len).rem_euclid(len);
        let handle = |param, dir: f32, frame: f64, y| {
            let edge = x(frame.rem_euclid(len));
            // Beside the mark, on the far side of the sample's end if need be.
            let grip = (edge - rect.left() + dir * r).rem_euclid(rect.width());
            let grip = if param == START.0 { edge } else { rect.left() + grip };
            Handle { param, dir, edge, grip: egui::pos2(rect.shrink(r).x_range().clamp(grip), y) }
        };
        let spray = spray_ms / 1000.0 * rate;
        let mut all = vec![
            handle(SPRAY, 1.0, start + spray, rect.top() + 2.0 + r),
            handle(SPRAY, -1.0, start - spray, rect.top() + 2.0 + r),
            handle(GRAIN, 1.0, start + size_ms / 1000.0 * speed, rect.bottom() - 3.0 - r),
        ];
        if start_desc.is_some() {
            // First, so its line wins where edges share a spot.
            all.insert(0, handle(START.0, 1.0, start, mid));
        }
        all
    };

    let primary = egui::PointerButton::Primary;
    let mut held: Option<Drag> = ui.data(|d| d.get_temp(response.id));
    let mut hot = None;
    if response.drag_started_by(primary) {
        held = ui.input(|i| i.pointer.press_origin()).and_then(|pos| {
            let h = hit(&handles(start_pct, size_ms, spray_ms), pos)?;
            Some(Drag { param: h.param, dir: h.dir, press: pos.x, edge: h.edge, value: values[h.param] })
        });
    } else if !response.dragged_by(primary) && !response.drag_stopped() {
        held = None;
        hot = response.hover_pos().and_then(|pos| hit(&handles(start_pct, size_ms, spray_ms), pos)).map(|h| (h.param, h.dir));
    }
    let mut edit = None;
    if let (Some(d), Some(pos)) = (held, response.interact_pointer_pos()) {
        hot = Some((d.param, d.dir));
        let dx = pos.x - d.press;
        // Back at the press is back at the old value; a click changes nothing.
        let mut v = f64::from(d.value);
        if dx != 0.0 {
            let (out, width) = (f64::from(dx * d.dir), f64::from(rect.width()));
            v = match d.param {
                GRAIN => dragged_ms(v, out, len / speed * 1000.0, width),
                SPRAY => dragged_ms(v, out, len / rate * 1000.0, width),
                // The line stops at the ends of the view. A whole turn is the same
                // spot, so past an end of the slider it goes on from there.
                _ => {
                    let to = (d.edge + dx).clamp(rect.left(), rect.right() - 1.0);
                    let pct = v + 100.0 * f64::from(to - d.edge) / width;
                    if pct > 100.0 { pct - 100.0 } else if pct < -100.0 { pct + 100.0 } else { pct }
                }
            };
            let pd = &desc.params[d.param];
            v = ((v * 100.0).round() / 100.0).clamp(f64::from(pd.min), f64::from(pd.max));
        }
        match d.param {
            GRAIN => size_ms = v,
            SPRAY => spray_ms = v,
            _ => start_pct = v,
        }
        edit = Some((d.param, v as f32));
    }
    if hot.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    // Asked before `data_mut`: both take the context's one lock.
    let keep = held.filter(|_| response.dragged_by(primary));
    ui.data_mut(|m| {
        m.remove::<Drag>(response.id);
        if let Some(d) = keep {
            m.insert_temp(response.id, d);
        }
    });

    let start = (picked + start_pct / 100.0 * len).rem_euclid(len);
    let secs = size_ms / 1000.0;
    let span = secs * speed;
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
    // A grain that loops the sample more than 12 times is drawn as flat lines.
    if span > 12.0 * len {
        // Each pass is level across the sample; the second half repeats the first.
        for i in 0..12 {
            p.hline(rect.x_range(), y((f64::from(i) + 0.5) / 24.0), stroke);
        }
    } else {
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
    // The sample editor's fade handles, filled out while hovered or held.
    for h in handles(start_pct, size_ms, spray_ms) {
        p.circle_filled(h.grip, if hot == Some((h.param, h.dir)) { r } else { 4.5 }, pal.accent);
        p.circle_stroke(h.grip, r, egui::Stroke::new(1.0, pal.accent.linear_multiply(0.5)));
    }
    edit
}
