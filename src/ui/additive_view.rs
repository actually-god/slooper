//! v1302: the additive instrument's partial levels, built from its live
//! sliders the way `synths/additive.rs` builds its spectrum.
use crate::{kit, synth, tune};

/// (param index, label) of the sliders the levels depend on. A replaced
/// `additive.rs` with another layout gets no chart rather than a wrong one.
const PARAMS: [(usize, &str); 8] = [
    (1, "partials"), (2, "tilt A"), (3, "odd A"), (4, "tilt B"),
    (5, "odd B"), (6, "morph A->B"), (7, "formant Hz"), (8, "formant amt"),
];

/// `profile_at` and the profile block of `additive.rs::process`: the
/// amplitudes a new note starts with, and how many partials are in the bank.
fn levels(values: [f32; 8], a4: f64) -> ([f32; 32], usize) {
    let [np, tilt_a, odd_a, tilt_b, odd_b, morph, form_hz, form_amt] = values;
    let np = np.clamp(4.0, 32.0) as usize;
    let (form_hz, form_amt) = (f64::from(form_hz), f64::from(form_amt));
    let profile = |k: usize, tilt: f32, odd: f32| {
        let odd = f64::from(odd);
        let weight = if k & 1 == 1 { odd * 2.0 } else { (1.0 - odd) * 2.0 };
        ((k as f64).powf(-1.0 - f64::from(tilt) * 1.5) * (0.25 + 0.75 * weight.min(2.0))) as f32
    };
    let mut out = [0.0f32; 32];
    for (i, level) in out.iter_mut().enumerate().take(np) {
        let k = i + 1;
        *level = profile(k, tilt_a, odd_a) * (1.0 - morph) + profile(k, tilt_b, odd_b) * morph;
        if form_amt > 0.001 && form_hz > 1.0 {
            let d = (k as f64 * a4 - form_hz) / (form_hz / 3.0).max(40.0);
            *level *= (1.0 + (form_amt * 4.0) * (-d * d).exp()) as f32;
        }
    }
    let energy: f64 = out.iter().map(|&l| f64::from(l) * f64::from(l)).sum();
    let norm = (1.0 / energy.max(1e-9).sqrt()) as f32;
    (out.map(|l| l * norm), np)
}

pub(super) fn show(ui: &mut egui::Ui, desc: &synth::SynthDesc, values: &[f32]) {
    if values.len() < desc.params.len() || PARAMS.iter().any(|&(k, l)| desc.params.get(k).is_none_or(|p| p.label != l)) {
        return;
    }
    let (levels, np) = levels(
        PARAMS.map(|(k, _)| values[k].clamp(desc.params[k].min, desc.params[k].max)),
        tune::get_ref(),
    );

    ui.label(kit::section_title("Partial levels"));
    // Narrower bodies reach the rest with the window's horizontal scroll.
    let w = ui.available_width().max(348.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, kit::PARTIAL_VIEW_H), egui::Sense::hover());
    response.on_hover_text(
        "Level of each harmonic when a note starts, relative to the loudest. Held notes keep \
         theirs; decay tilt then fades the upper ones. Grey marks are partials outside the bank.",
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = kit::active_palette();
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 2.0, pal.spec_bed);

    let base = rect.bottom() - 13.0;
    let full = base - rect.top() - 4.0;
    let peak = levels.iter().fold(1e-9f32, |a, &b| a.max(b));
    for (i, level) in levels.iter().enumerate() {
        let x = rect.left() + 14.0 + i as f32 * kit::PARTIAL_BAR_PITCH;
        let (h, tone) = if i < np {
            ((level / peak * full).max(1.0), pal.spec_trace)
        } else {
            (1.0, pal.muted)
        };
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, base - h), egui::pos2(x + kit::PARTIAL_BAR_W, base)), 0.0, tone);
        let k = i + 1;
        if k == 1 || k % 8 == 0 {
            p.text(
                egui::pos2(x + kit::PARTIAL_BAR_W * 0.5, base + 7.0),
                egui::Align2::CENTER_CENTER,
                k,
                egui::FontId::proportional(9.0),
                pal.spec_txt,
            );
        }
    }
}
