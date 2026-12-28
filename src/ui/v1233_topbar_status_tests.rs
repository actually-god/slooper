use super::tests::{frame, headless_app, test_time};
use super::*;

fn rows(app: &mut App, ctx: &egui::Context, width: f32, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let rows = out.shapes.iter().filter_map(|s| {
        let egui::epaint::Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (rect.min.y < TOPBAR_H && rect.intersects(s.clip_rect)).then(|| (t.galley.text().into(), rect))
    }).collect();
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    rows
}

fn rect(rows: &[(String, egui::Rect)], text: &str) -> egui::Rect {
    rows.iter().find(|(label, _)| label == text)
        .unwrap_or_else(|| panic!("no {text:?} in top bar: {rows:?}")).1
}

fn status(app: &mut App, text: &str, age: u64) {
    app.status = text.into();
    app.status_seen = app.status.clone(); // isolate the fade clock from the notice-change detector
    app.status_at = std::time::Instant::now() - std::time::Duration::from_secs(age);
}

#[test]
fn v1233_topbar_diagnostics_follow_fixed_controls() {
    let mut app = headless_app("v1233-topbar");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let long = "very long transport notice ".repeat(60);
    for on in [false, true] {
        app.backend.engine.set_transport(on);
        let play = if on { "STOP" } else { "PLAY" };
        let readout = pos_label(&app);
        for width in [780.0, 1020.0, 1440.0, 1800.0] {
            let mut controls = vec![play, "METRO", "Save", "Windows"];
            if width >= 1440.0 {
                controls.extend([&readout, "bpm", "beat", "+ time"]);
            } else {
                controls.push("More…");
            }
            let mut baseline = None;
            for (text, age, online, xruns, applied, miss) in [
                ("", 0, false, 0, None, false),
                (long.as_str(), 0, true, 0, None, false),
                ("fading notice", 9, false, 0, None, false),
                ("port change", 0, true, 121, Some((3, 4)), true),
                ("previous notice", 30, false, 0, None, false),
            ] {
                status(&mut app, text, age);
                app.client_name = online.then(|| "fixture".into());
                app.backend.xruns.store(xruns, Ordering::Relaxed);
                app.applied = applied;
                app.backend.engine.auto_miss_flag().store(miss, Ordering::Relaxed);
                app.auto_miss_seen = miss; // the existing one-shot echo has already run
                let painted = rows(&mut app, &ctx, width, vec![]);
                let positions: Vec<_> = controls.iter().map(|text| rect(&painted, text).min.x).collect();
                assert_eq!(baseline.get_or_insert_with(|| positions.clone()), &positions,
                    "controls moved at {width}px (age={age}, xruns={xruns}, notice length={})", text.len());
                for (i, (label, r)) in painted.iter().enumerate() {
                    assert!(r.min.x >= 0.0 && r.max.x <= width, "{width}px: {label:?} outside viewport: {r:?}");
                    assert!(painted[..i].iter().all(|(_, other)| !r.intersects(*other)),
                        "{width}px: {label:?} overlaps another label: {painted:?}");
                }
                if width == 1800.0 && miss {
                    for label in ["applied: 3 in / 4 out", "xruns: 121", "automation target lost"] {
                        assert!(rect(&painted, label).min.x > rect(&painted, &readout).max.x);
                    }
                }
                if age == 30 {
                    let idle = painted.iter().find(|(s, _)| s.starts_with("audio engine: offline"))
                        .expect("offline summary painted");
                    assert!(idle.1.min.x > rect(&painted, "METRO").max.x);
                }
            }
        }
    }
}

#[test]
fn v1233_topbar_truncation_keeps_full_hover_at_window_floor() {
    let mut app = headless_app("v1233-hover");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let message = format!("Long diagnostic {} tail sentinel", "more detail ".repeat(20));
    status(&mut app, &message, 0);
    let painted = rows(&mut app, &ctx, 780.0, vec![]);
    // egui's Galley::text is the original job; the painted rect still must
    // fit in the strip, rather than extending right through a file action.
    let strip = rect(&painted, &message);
    assert!(strip.width() <= TOPBAR_STATUS_MAX_W && strip.min.x > rect(&painted, "METRO").max.x);
    ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let mut seen = Vec::new();
    for i in 0..12 {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(780.0, 853.0))),
            time: Some(test_time()),
            events: if i == 0 { vec![egui::Event::PointerMoved(strip.center())] } else { vec![] },
            ..Default::default()
        }, |ui| app.ui_root(ui));
        seen = out.shapes.iter().filter_map(|s| {
            let egui::epaint::Shape::Text(t) = &s.shape else { return None };
            t.galley.text().contains("tail sentinel").then(|| (t.galley.text().to_owned(), t.galley.elided))
        }).collect();
        out.textures_delta.clear();
        if seen.iter().any(|(text, elided)| text == &message && !elided) {
            return;
        }
    }
    panic!("truncated diagnostic at {strip:?} did not reveal the original text on hover: {seen:?}");
}
