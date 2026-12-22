use super::*;
use super::tests::{headless_app, test_time};

#[test]
fn v1189_route_popup_explains_disabled_cycle_on_hover() {
    let mut app = headless_app("v1189routehover");
    app.n_tracks = 3;
    app.set_track_route(1, 1, false); // Track 2 already feeds Track 1.
    let ctx = egui::Context::default();
    let mut paint = |events| {
        let mut out = ctx.run_ui(egui::RawInput {
            events,
            time: Some(test_time()),
            ..Default::default()
        }, |ui| {
            let anchor = ui.button("Route");
            route_popup(&anchor, &mut app, 0);
        });
        let texts: Vec<_> = out.shapes.iter().filter_map(|shape| {
            if let egui::Shape::Text(t) = &shape.shape {
                Some((t.galley.text().to_owned(), t.pos + t.galley.rect.center().to_vec2()))
            } else {
                None
            }
        }).collect();
        let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        out.textures_delta.clear();
        texts
    };
    let anchor = paint(vec![]).into_iter().find(|(text, _)| text == "Route").unwrap().1;
    let button = |pressed| egui::Event::PointerButton {
        pos: anchor, button: egui::PointerButton::Primary, pressed,
        modifiers: egui::Modifiers::NONE,
    };
    paint(vec![egui::Event::PointerMoved(anchor), button(true)]);
    paint(vec![button(false)]);
    let row = paint(vec![]).into_iter().find(|(text, _)| text == "Track 2")
        .expect("the disabled cycle candidate is visible").1;
    paint(vec![egui::Event::PointerMoved(row)]);
    let saw_reason = (0..70).any(|_| paint(vec![]).iter().any(|(text, _)| {
        text.contains("would create a cycle with track 2")
    }));
    assert!(saw_reason, "hovering a disabled destination must paint its cycle explanation");
}
