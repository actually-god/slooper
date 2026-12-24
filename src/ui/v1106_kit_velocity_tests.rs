//! v1106: every kit pad's velocity readout stays reachable with the window's
//! scrollbar (v1248 retired the nested pad-list viewport and its dead zone).
use super::v1093_native_synth_scroll_pins::{extent, probe, rig, run, Kind};
use super::*;

#[test]
fn v1106_kit_velocity_reachable_at_default_and_min() {
    for min_height in [false, true] {
        let (mut app, ctx, idx) = rig("v1106-acc", Kind::Synth);
        // Unique values identify rows without relying on nearby painted text.
        let values: [String; 8] = std::array::from_fn(|p| (110 + p).to_string());
        assert_eq!(app.kit(0).len(), values.len());
        for (p, pad) in app.kit_mut(0).iter_mut().enumerate() { pad.vel = 110 + p as u8; }
        let [x, y, w, h] = app.dyn_rect(idx).expect("default synth float");
        let h = if min_height { win_min_size(&app, idx)[1] } else { h };
        let (content, viewport) = extent(&mut app, &ctx, idx, Kind::Synth, [x, y, w, h]);
        let view = egui::Rect::from_center_size(probe(&ctx, Kind::Synth).0, viewport);
        run(&mut app, &ctx, vec![egui::Event::PointerMoved(view.center())]);
        let mut seen = [false; 8];
        for _ in 0..=((content.y - viewport.y) / 7.0).ceil() as usize + 3 {
            let shapes = run(&mut app, &ctx, vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -7.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]);
            for shape in shapes {
                let egui::Shape::Text(t) = shape.shape else { continue };
                if let Some(i) = values.iter().position(|v| v == t.galley.text()) {
                    let galley = t.galley.rect.translate(t.pos.to_vec2());
                    seen[i] |= shape.clip_rect.intersect(view).contains_rect(galley) && !t.galley.elided;
                }
            }
            if seen.iter().all(|v| *v) { break; }
        }
        assert!(seen.iter().all(|v| *v), "{w}x{h}: every pad velocity must be fully visible somewhere: {seen:?}");
    }
}
