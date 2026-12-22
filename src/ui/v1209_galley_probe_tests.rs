use super::tests::{galley_at, galley_at_last, headless_app, painted_text_rect};

#[test]
fn v1209_galley_probes_preserve_order_and_extent() {
    let mut app = headless_app("v1209-galley-probes");
    let ctx = egui::Context::default();
    let first_pos = egui::pos2(200.0, 100.0);
    let last_pos = egui::pos2(600.0, 580.0);
    let extents = std::sync::Arc::new(std::sync::Mutex::new([egui::Rect::NOTHING; 2]));
    let capture = extents.clone();
    // Two real text shapes on the same layer, so their order and geometry
    // do not depend on which app panels happen to be docked.
    ctx.on_end_pass("v1209-probe-fixture", std::sync::Arc::new(move |ui| {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground, egui::Id::new("v1209-probe-fixture"),
        ));
        *capture.lock().unwrap() = [
            painter.text(first_pos, egui::Align2::LEFT_TOP, "v1209 paint probe first",
                egui::FontId::proportional(14.0), egui::Color32::WHITE),
            painter.text(last_pos, egui::Align2::LEFT_TOP, "v1209 paint probe last (wider label)",
                egui::FontId::proportional(14.0), egui::Color32::WHITE),
        ];
    }));

    let needle = "v1209 paint probe";
    let first = galley_at(&mut app, &ctx, needle).expect("first label painted");
    let last = galley_at_last(&mut app, &ctx, needle).expect("last label painted");
    let extent = painted_text_rect(&ctx, &mut app, needle).expect("last label extent painted");
    let [first_extent, last_extent] = *extents.lock().unwrap();
    assert_eq!(first.center(), first_extent.center(), "first paint-order hit");
    assert_eq!(last.center(), last_extent.center(), "last paint-order hit");
    assert_eq!(first.size(), egui::vec2(6.0, 10.0));
    assert_eq!(last.size(), egui::vec2(6.0, 10.0));
    assert_eq!(extent, last_extent, "real painted extent, not the click marker");
    assert!(galley_at(&mut app, &ctx, "no such v1209 galley").is_none());
    assert!(galley_at_last(&mut app, &ctx, "no such v1209 galley").is_none());
    assert!(painted_text_rect(&ctx, &mut app, "no such v1209 galley").is_none());
}
