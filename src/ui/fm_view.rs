//! v1284: the FM instrument's operator routing, read from its live sliders.
//! Mirrors `synths/fm.rs`: a sine modulator at note x ratio bends the phase of
//! the sine carrier, the carrier feeds back into itself, and the sub wave is
//! added after the carrier.
use crate::{kit, synth};

/// (param index, label) of the four sliders the diagram reads. A replaced
/// `fm.rs` with another layout gets no diagram rather than a wrong one.
const PARAMS: [(usize, &str); 4] = [(1, "ratio x"), (2, "mod index"), (7, "feedback"), (8, "sub")];

pub(super) fn show(ui: &mut egui::Ui, desc: &synth::SynthDesc, values: &[f32]) {
    if values.len() < desc.params.len() || PARAMS.iter().any(|&(k, l)| desc.params.get(k).is_none_or(|p| p.label != l)) {
        return;
    }
    let [ratio, index, fb, sub] = PARAMS.map(|(k, _)| values[k].clamp(desc.params[k].min, desc.params[k].max));

    ui.label(kit::section_title("Operator routing"));
    let w = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(w, kit::FM_VIEW_H), egui::Sense::hover());
    response.on_hover_text(
        "FM routing: a sine modulator at ratio x the note frequency bends the carrier's phase; \
         index sets how far (the mod envelope and velocity scale it). fb feeds the carrier back \
         into itself. sub is added after the carrier.",
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = kit::active_palette();
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 2.0, pal.spec_bed);

    // A part whose slider is at zero does nothing in the DSP: paint it muted.
    let tone = |on: bool| if on { pal.text } else { pal.muted };
    let wire = |on: bool| egui::Stroke::new(if on { 1.5 } else { 1.0 }, if on { pal.spec_trace } else { pal.muted });
    let text = |pos: egui::Pos2, s: String, on: bool| {
        p.text(pos, egui::Align2::CENTER_CENTER, s, egui::FontId::proportional(11.0), tone(on));
    };
    let block = |r: egui::Rect, s: String, on: bool| {
        p.rect_stroke(r, 3.0, egui::Stroke::new(1.0, tone(on)), egui::StrokeKind::Inside);
        text(r.center(), s, on);
    };
    let arrow = |from: egui::Pos2, to: egui::Pos2, stroke: egui::Stroke| {
        let d = (to - from).normalized() * 4.0;
        let n = egui::vec2(-d.y, d.x);
        p.line_segment([from, to], stroke);
        p.line_segment([to - d + n, to], stroke);
        p.line_segment([to - d - n, to], stroke);
    };

    // Shrink the columns together on a narrow window.
    let u = (w / 348.0).min(1.0);
    let y = rect.top() + 33.0;
    let block_size = egui::vec2(84.0 * u, 22.0);
    let modulator = egui::Rect::from_min_size(egui::pos2(rect.left() + 8.0 * u, y - 11.0), block_size);
    let carrier = modulator.translate(egui::vec2(168.0 * u, 0.0));
    let sum = egui::pos2(carrier.right() + 32.0 * u, y);

    let (m, f, s) = (index > 0.0, fb > 0.0, sub > 0.0);
    block(modulator, format!("mod \u{d7}{ratio:.2}"), m);
    arrow(modulator.right_center(), carrier.left_center(), wire(m));
    text(egui::pos2((modulator.right() + carrier.left()) * 0.5, y - 9.0), format!("index {index:.2}"), m);
    block(carrier, "carrier \u{d7}1".into(), true);

    // Feedback: out of the carrier's top and back into it.
    let (a, b, top) = (carrier.right() - 16.0 * u, carrier.left() + 16.0 * u, carrier.top() - 7.0);
    p.line_segment([egui::pos2(a, carrier.top()), egui::pos2(a, top)], wire(f));
    p.line_segment([egui::pos2(a, top), egui::pos2(b, top)], wire(f));
    arrow(egui::pos2(b, top), egui::pos2(b, carrier.top()), wire(f));
    text(egui::pos2(carrier.center().x, top - 7.0), format!("fb {fb:.2}"), f);

    p.circle_stroke(sum, 7.0, egui::Stroke::new(1.0, pal.text));
    text(sum, "+".into(), true);
    arrow(carrier.right_center(), sum - egui::vec2(7.0, 0.0), wire(true));
    arrow(sum + egui::vec2(7.0, 0.0), sum + egui::vec2(31.0 * u, 0.0), wire(true));
    text(sum + egui::vec2(31.0 * u + 12.0, 0.0), "out".into(), true);

    let sub_block = egui::Rect::from_center_size(egui::pos2(sum.x, y + 32.0), egui::vec2(64.0 * u, 18.0));
    block(sub_block, format!("sub {sub:.2}"), s);
    arrow(sub_block.center_top(), sum + egui::vec2(0.0, 7.0), wire(s));
}
