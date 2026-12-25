//! v1306: the GUI publishes the whole track selection to the monitor.
use super::tests::{frame, headless_app, moved};
use super::*;

fn btn(pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    }
}

/// Centers of every painted galley reading exactly `want`, at the same
/// 1440x853 viewport the clicks use.
fn galley_centers(app: &mut App, ctx: &egui::Context, want: &str) -> Vec<egui::Pos2> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        events: vec![moved(egui::pos2(20.0, 840.0))],
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let hits = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == want => {
                let local = t.galley.rect;
                Some(t.pos + (local.center() - local.min))
            }
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    hits
}

/// Dock strip header of 1-based track `n`.
fn head(app: &mut App, ctx: &egui::Context, n: usize) -> egui::Pos2 {
    let c: Vec<egui::Pos2> = galley_centers(app, ctx, &format!("Track {n}"))
        .into_iter()
        .filter(|p| p.x > 1000.0)
        .collect();
    assert_eq!(c.len(), 1, "exactly one strip header 'Track {n}': {c:?}");
    c[0]
}

/// A real header click with the modifiers held through the release frame.
fn click(app: &mut App, ctx: &egui::Context, n: usize, ctrl: bool, shift: bool) {
    let p = head(app, ctx, n);
    let m = egui::Modifiers {
        command: ctrl,
        ctrl,
        shift,
        ..egui::Modifiers::NONE
    };
    frame(
        app,
        ctx,
        vec![
            egui::Event::ModifiersChanged(m),
            moved(p),
            btn(p, true, m),
        ],
    );
    frame(app, ctx, vec![btn(p, false, m)]);
    frame(
        app,
        ctx,
        vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)],
    );
    frame(app, ctx, vec![]);
}

#[test]
fn v1306_clicks_publish_the_selection_to_the_engine() {
    let mut app = headless_app("v1306select");
    let ctx = egui::Context::default();
    app.show_master = false;
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    click(&mut app, &ctx, 1, false, false);
    assert_eq!(app.backend.engine.selection_mask(), 0b1, "plain click");
    click(&mut app, &ctx, 3, true, false);
    assert_eq!(app.backend.engine.selection_mask(), 0b101, "ctrl adds");
    click(&mut app, &ctx, 1, false, false);
    click(&mut app, &ctx, 3, false, true);
    assert_eq!(app.backend.engine.selection_mask(), 0b111, "shift run");
    click(&mut app, &ctx, 2, true, false);
    assert_eq!(app.backend.engine.selection_mask(), 0b101, "ctrl removes");
    click(&mut app, &ctx, 2, false, false);
    assert_eq!(app.backend.engine.selection_mask(), 0b10, "plain replaces");
}
