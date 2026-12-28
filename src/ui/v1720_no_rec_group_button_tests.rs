//! v1720 (card t_0b81ebd1): the REC GROUP / STOP GROUP button is gone from the
//! top bar and from the More\u{2026} popup; LOOP REC and COUNT-IN keep their seats.
//! Recording several tracks at once is pinned by v1305 (one REC button, every
//! selected track).
use super::tests::{frame, headless_app, test_time};
use super::*;

/// Every galley painted in one frame at `w` px.
fn texts(app: &mut App, ctx: &egui::Context, w: f32, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        },
        |ui| app.ui_root(ui),
    );
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
            }
            _ => None,
        })
        .collect()
}

fn find(rows: &[(String, egui::Rect)], label: &str) -> Option<egui::Rect> {
    rows.iter().find(|(t, _)| t == label).map(|(_, r)| *r)
}

fn assert_no_group_button(rows: &[(String, egui::Rect)], at: &str) {
    for (t, _) in rows {
        let l = t.to_lowercase();
        assert!(!l.contains("rec group") && !l.contains("stop group"), "{at}: {t:?} painted");
    }
}

#[test]
fn v1720_top_bar_and_more_have_no_rec_group_button() {
    for w in [780.0f32, 1020.0, 1200.0, 1440.0, 1920.0, 2560.0] {
        let mut app = headless_app(&format!("v1720w{w}"));
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        ctx.global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
        texts(&mut app, &ctx, w, vec![]);
        let mut rows = texts(&mut app, &ctx, w, vec![]);
        assert_no_group_button(&rows, &format!("{w} inline"));
        let folded = w < 1400.0;
        assert_eq!(find(&rows, "LOOP REC").is_none(), folded, "{w}: fold tier unchanged");
        if folded {
            let p = find(&rows, "More\u{2026}").expect("More\u{2026} painted").center();
            // Its hover lists what it folds: LOOP REC, no record group.
            texts(&mut app, &ctx, w, vec![egui::Event::PointerMoved(p)]);
            let tip = (0..12)
                .find_map(|_| {
                    texts(&mut app, &ctx, w, vec![])
                        .into_iter()
                        .find(|(t, _)| t.starts_with("folded controls:"))
                })
                .expect("More\u{2026} hover")
                .0;
            assert!(tip.contains("beats / LOOP REC / COUNT-IN"), "{tip}");
            assert!(!tip.to_lowercase().contains("rec group"), "{tip}");
            for pressed in [true, false] {
                let ev = egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                texts(&mut app, &ctx, w, vec![ev]);
            }
            texts(&mut app, &ctx, w, vec![]);
            rows = texts(&mut app, &ctx, w, vec![]);
            assert_no_group_button(&rows, &format!("{w} More\u{2026}"));
        }
        for n in ["LOOP REC", "COUNT-IN", "bpm"] {
            assert!(find(&rows, n).is_some(), "{w}: {n} reachable");
        }
    }
}
