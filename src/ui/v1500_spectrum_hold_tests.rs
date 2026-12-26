// v1500: the master spectrum readout lasts as long as the left button is held.
use super::tests::{headless_app, moved, test_time};
use super::*;

/// One UI frame at time `t`: the painted text and the spectrum panel rect.
fn shot(
    app: &mut App,
    ctx: &egui::Context,
    t: f64,
    events: Vec<egui::Event>,
) -> (Vec<String>, egui::Rect) {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(t),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    let rect = crate::fxgui::KIT_PROBE
        .lock()
        .unwrap()
        .borrow()
        .iter()
        .find(|(n, _)| n == "spectrum")
        .map(|(_, r)| *r)
        .expect("the spectrum panel is painted");
    (texts, rect)
}

/// The readout line for a cursor at `p` over a silent meter.
fn readout(rect: egui::Rect, p: egui::Pos2) -> String {
    let n = crate::meter::DISPLAY_POINTS;
    let cell = crate::meter::spec_cell_of_x(p.x - rect.min.x, rect.width(), n);
    let hz = spec_fmt_hz(crate::meter::spec_cell_freq(cell, n));
    format!("{hz} \u{b7} \u{2212}\u{221e} dB")
}

fn primary(p: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

/// Press, hold for 35 s, move while held, hold again, release.
fn hold_law(tag: &str, window: Option<[f32; 4]>, folded: bool) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.show_master = true;
    app.sample_rate = 48_000;
    app.ensure_meter_state();
    for _ in 0..3 {
        super::tests::frame(&mut app, &ctx, vec![]);
    }
    if let Some(r) = window {
        let w = app
            .dyn_wins
            .iter_mut()
            .find(|w| w.kind == DynKind::Master)
            .expect("master registered");
        w.dock = [0, 1, 0];
        w.rect = r;
    }
    for _ in 0..4 {
        super::tests::frame(&mut app, &ctx, vec![]);
    }
    let mut t = test_time();
    let (texts, rect) = shot(&mut app, &ctx, t, vec![]);
    // The folded panel spans the body under the controls; the inline one
    // sits to the right of them.
    let w = app
        .dyn_wins
        .iter()
        .find(|w| w.kind == DynKind::Master)
        .expect("master registered")
        .rect;
    assert_eq!(
        rect.min.x - w[0] < 40.0,
        folded,
        "{tag}: wrong layout: panel {rect:?} in window {w:?}"
    );
    let a = egui::pos2(rect.min.x + rect.width() * 0.25, rect.center().y);
    let b = egui::pos2(rect.min.x + rect.width() * 0.75, rect.center().y + 8.0);
    let (want_a, want_b) = (readout(rect, a), readout(rect, b));
    assert_ne!(want_a, want_b, "{tag}: the two points read differently");
    assert!(!texts.contains(&want_a), "{tag}: no readout before the press");

    t += 0.02;
    let (texts, _) = shot(&mut app, &ctx, t, vec![moved(a), primary(a, true)]);
    assert!(texts.contains(&want_a), "{tag}: readout on press: {texts:?}");
    let pressed_at = t;
    while t - pressed_at < 35.0 {
        t += 0.25;
        let (texts, now) = shot(&mut app, &ctx, t, vec![]);
        assert!(
            texts.contains(&want_a),
            "{tag}: readout gone {:.2} s into the hold",
            t - pressed_at
        );
        assert_eq!(now, rect, "{tag}: the panel moved during the hold");
    }

    // Far more than egui's 6 px click slop: the readout follows.
    t += 0.02;
    shot(&mut app, &ctx, t, vec![moved(b)]);
    for _ in 0..120 {
        t += 0.25;
        let (texts, now) = shot(&mut app, &ctx, t, vec![]);
        assert!(texts.contains(&want_b), "{tag}: readout lost the pointer");
        assert!(!texts.contains(&want_a), "{tag}: readout stayed behind");
        assert!(
            !texts.iter().any(|s| s == App::SPEC_HOVER),
            "{tag}: hover text over the readout"
        );
        assert_eq!(now, rect, "{tag}: dragging moved the panel");
    }

    t += 0.02;
    shot(&mut app, &ctx, t, vec![primary(b, false)]);
    let mut hovered = false;
    for i in 0..12 {
        t += 0.5;
        // One small move re-arms egui's tooltip after the drag.
        let ev = if i == 0 {
            vec![moved(b + egui::vec2(1.0, 0.0))]
        } else {
            vec![]
        };
        let (texts, _) = shot(&mut app, &ctx, t, ev);
        assert!(
            !texts.contains(&want_b) && !texts.contains(&want_a),
            "{tag}: the readout outlived the release"
        );
        hovered |= texts.iter().any(|s| s == App::SPEC_HOVER);
    }
    assert!(hovered, "{tag}: the hover text did not come back");
}

#[test]
fn v1500_spectrum_hold_outlasts_click_timeout_inline() {
    hold_law("v1500wide", None, false);
}

#[test]
fn v1500_spectrum_hold_outlasts_click_timeout_folded() {
    hold_law("v1500fold", Some([300.0, 120.0, 340.0, 520.0]), true);
}
