use super::*;
use crate::xfcurve::{XfCurve, XfNode};

fn painted_curve(curve: XfCurve, nodes: &[XfNode]) -> Vec<[egui::Pos2; 2]> {
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        xf_shape_preview(ui, curve.id(), nodes);
    });
    let mut segments = Vec::new();
    for shape in &out.shapes {
        match &shape.shape {
            egui::Shape::LineSegment { points, stroke } if stroke.color == COL_SMAP_ROOT => {
                segments.push(*points);
            }
            _ => {}
        }
    }
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    assert_eq!(segments.len(), 32, "the preview painted the complete curve");
    assert!(segments.iter().flatten().all(|p| p.x.is_finite() && p.y.is_finite()));
    segments
}

#[test]
fn v1175_crossfade_preview_uses_linear_for_non_finite_custom_table() {
    let valid = [
        XfNode { t: 0.0, v: 0.0, c: 0.0 },
        XfNode { t: 0.5, v: 0.125, c: 0.0 },
        XfNode { t: 1.0, v: 1.0, c: 0.0 },
    ];
    let linear = painted_curve(XfCurve::Linear, &[]);
    assert_ne!(painted_curve(XfCurve::Custom, &valid), linear, "valid custom curve paints its bend");

    let mut invalid = valid;
    invalid[1].v = f32::NAN;
    assert_eq!(painted_curve(XfCurve::Custom, &invalid), linear, "invalid table paints the linear fallback");
}

#[test]
fn v1175_clap_synth_binding_roundtrips_descriptor_hash() {
    use crate::vsthost::VstKind;

    // CLAP permits arbitrary descriptor IDs. Delimit the path once and
    // preserve the whole tail rather than splitting the ID itself.
    let path = "vendor.clap";
    let id = "net.vendor.instrument#one";
    let saved = vst_synth_encode(VstKind::Clap, path, Some(id));
    assert_eq!(vst_synth_decode(&saved), Some((VstKind::Clap, path, Some(id))));
}
