//! v1068 (card t_aa6b2b50, UI sweep native-fx-overlap, laws 6/9/10): the 12
//! knob captions of the space_echo custom GUI never overlap. Captions are the
//! host's `kit_caption` galleys (script label + live value, 70-110 px wide)
//! centred under knobs on a 61 px pitch; the script staggers odd knobs one
//! caption line lower so neighbours never share a line. The pin reads the
//! PAINTED glyph-mesh bounds of the real window (`ui_root`), never the
//! script's own numbers.
use super::tests::{frame, headless_app, test_time};
use super::*;

const LABELS: [&str; 12] = [
    "time", "feedbk", "tone", "wobble", "rate", "echo", "verb", "decay", "damp", "mix", "out", "width",
];

/// Painted caption meshes (label, absolute mesh rect) of the 12 knobs.
fn captions(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let mut found = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        found.clear();
        for cs in out.shapes.iter() {
            if let egui::epaint::Shape::Text(t) = &cs.shape {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || mb.width() < 0.5 {
                    continue;
                }
                let txt = t.galley.text().trim().to_string();
                let Some(l) = LABELS.iter().find(|l| txt.starts_with(&format!("{l} "))) else { continue };
                // the knob captions carry the kit's live value after the
                // script's own display string ("time 380ms 0.38 s")
                if !txt.chars().any(|c| c.is_ascii_digit()) {
                    continue;
                }
                found.push((
                    l.to_string(),
                    egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2()),
                ));
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    found
}

fn assert_disjoint(tag: &str, caps: &[(String, egui::Rect)]) {
    let mut names: Vec<&str> = caps.iter().map(|(l, _)| l.as_str()).collect();
    names.sort();
    let mut want = LABELS.to_vec();
    want.sort();
    assert_eq!(names, want, "{tag}: exactly the 12 knob captions painted: {caps:?}");
    for (i, (a, ra)) in caps.iter().enumerate() {
        for (b, rb) in caps.iter().skip(i + 1) {
            assert!(!ra.intersects(*rb), "{tag}: caption {a:?} {ra:?} overlaps {b:?} {rb:?}");
        }
    }
}

#[test]
fn v1068_space_echo_knob_captions_never_overlap() {
    for (label, w, h) in [("default", 1440.0f32, 853.0f32), ("fold853", 853.0, 853.0), ("min", 560.0, 380.0)] {
        let mut app = headless_app(&format!("v1068cap-{label}"));
        let ctx = egui::Context::default();
        let dir = app.fx_registry.dir().to_path_buf();
        std::fs::write(dir.join("space_echo.rs"), include_str!("../../effects/space_echo.rs")).unwrap();
        app.rescan_fx();
        app.add_fx_script(0, "space_echo");
        frame(&mut app, &ctx, vec![]);
        app.open_fx_editor(0, 0);
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![]);
        }
        let sz = egui::vec2(w, h);
        let caps = captions(&mut app, &ctx, sz);
        assert_disjoint(&format!("{label}/defaults"), &caps);
        // staggered: odd/even captions ride two different lines
        let ys: std::collections::BTreeSet<i32> = caps.iter().map(|(_, r)| r.min.y.round() as i32).collect();
        assert!(ys.len() >= 2, "{label}: odd/even captions ride two lines: {ys:?}");
    }
}
