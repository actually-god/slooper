use super::tests::{headless_app, test_time};
use super::*;

/// The controls that move into More…, in bar order, as accessibility names.
const TIME: [&str; 4] = ["FOLLOW", "LOOP REC", "COUNT-IN", "+ time"];

struct Bar {
    texts: Vec<(String, egui::Rect)>,
    buttons: Vec<String>,
    passes: usize,
}

impl Bar {
    fn text(&self, label: &str) -> Option<egui::Rect> {
        self.texts.iter().find(|(t, _)| t == label).map(|(_, r)| *r)
    }

    /// Whether the time controls are in the bar. Every frame must show either
    /// all of them or More…, once each, with nothing cut off or overlapping.
    fn inline(&self, width: f32) -> bool {
        let count = |label: &str| self.buttons.iter().filter(|b| *b == label).count();
        let folded = count("More\u{2026}");
        assert!(folded <= 1, "{width}: {:?}", self.buttons);
        for label in TIME {
            assert_eq!(count(label), 1 - folded, "{width}: {label} beside More… x{folded}: {:?}", self.buttons);
        }
        for label in ["METRO", "Save", "Windows"] {
            assert_eq!(count(label), 1, "{width}: {label}: {:?}", self.buttons);
        }
        for (i, (label, r)) in self.texts.iter().enumerate() {
            assert!(r.min.x >= 0.0 && r.max.x <= width, "{width}: {label:?} leaves the window: {r:?}");
            for (other, o) in &self.texts[..i] {
                assert!(!r.intersects(*o), "{width}: {label:?} overlaps {other:?}");
            }
        }
        folded == 0
    }

    /// The room between the last time control and the file buttons.
    fn gap(&self) -> f32 {
        self.text("Save").unwrap().min.x - self.text("+ time").unwrap().max.x
    }
}

fn draw(app: &mut App, ctx: &egui::Context, width: f32, events: Vec<egui::Event>) -> Bar {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    }, |ui| {
        // eframe also runs the app's logic again when a pass is discarded.
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    let texts = out.shapes.iter().filter_map(|s| {
        let egui::epaint::Shape::Text(t) = &s.shape else { return None };
        let r = t.galley.rect.translate(t.pos.to_vec2());
        (r.min.y < TOPBAR_H && r.intersects(s.clip_rect)).then(|| (t.galley.text().into(), r))
    }).collect();
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    let tree = out.platform_output.accesskit_update.expect("accessibility enabled");
    let buttons = tree.nodes.iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Button && n.bounds().is_some_and(|b| b.y0 < TOPBAR_H as f64))
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    Bar { texts, buttons, passes: out.platform_output.num_completed_passes }
}

fn rig(tag: &str) -> (App, egui::Context) {
    let app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    (app, ctx)
}

/// The narrowest width (to half a point) that keeps the time controls inline,
/// found by shrinking the window.
fn narrowest(app: &mut App, ctx: &egui::Context) -> f32 {
    let mut w = 1700.0;
    assert!(draw(app, ctx, w, vec![]).inline(w));
    while draw(app, ctx, w - 0.5, vec![]).inline(w - 0.5) {
        w -= if w > 1480.0 { 20.0 } else { 0.5 };
    }
    w
}

#[test]
fn v3370_time_controls_stay_inline_at_101_percent() {
    let (mut app, ctx) = rig("v3370-scale");
    for scale in [1.0, 1.01, 1.02] {
        ctx.set_zoom_factor(scale);
        let w = 1440.0 / scale;
        draw(&mut app, &ctx, w, vec![]); // the frame that applies the zoom
        let bar = draw(&mut app, &ctx, w, vec![]);
        assert!((ctx.pixels_per_point() - scale).abs() < 1e-4);
        assert!(bar.inline(w), "a 1440 px window at {scale}x has room: {:?}", bar.texts);
    }
}

#[test]
fn v3370_fold_follows_the_measured_space_both_ways() {
    let (mut app, ctx) = rig("v3370-sweep");
    let steps: Vec<f32> = (0..=320).map(|i| 1460.0 - i as f32).collect();
    let mut runs = Vec::new();
    for back in [false, true] {
        let mut order = steps.clone();
        if back {
            order.reverse();
        }
        let mut last = None;
        let mut flips = Vec::new();
        for w in order {
            let bar = draw(&mut app, &ctx, w, vec![]);
            let inline = bar.inline(w);
            if last.is_some_and(|l| l != inline) {
                flips.push(if inline { w } else { w + 1.0 });
            }
            last = Some(inline);
            if inline {
                // The status keeps its floor, and the bar never folds early.
                assert!(bar.gap() >= TOPBAR_STATUS_MIN_W, "{w}: {}", bar.gap());
            }
        }
        assert_eq!(flips.len(), 1, "one change per direction: {flips:?}");
        runs.push(flips[0]);
    }
    assert_eq!(runs[0], runs[1], "widening restores the bar where shrinking folded it");
    let bar = draw(&mut app, &ctx, runs[0], vec![]);
    assert!(bar.inline(runs[0]));
    // Floor, the gaps around it and the room a longer playhead readout needs.
    assert!(bar.gap() < TOPBAR_STATUS_MIN_W + 60.0, "folded with {} to spare", bar.gap());
}

#[test]
fn v3370_first_frame_in_a_narrow_window_is_already_folded() {
    for w in [780.0, 1000.0, 1150.0] {
        let (mut app, ctx) = rig("v3370-first");
        assert!(!draw(&mut app, &ctx, w, vec![]).inline(w), "{w}");
        // That frame applied the theme, so the next one measures again.
        assert!(!draw(&mut app, &ctx, w, vec![]).inline(w), "{w}");
        let mut extra = 0;
        // Measured while too narrow, it still opens where shrinking folds.
        let mut wide = w;
        loop {
            let bar = draw(&mut app, &ctx, wide, vec![]);
            extra += bar.passes - 1;
            if bar.inline(wide) {
                break;
            }
            wide += 0.5;
        }
        // The compact tier is never measured, so 780 measures on leaving it.
        assert_eq!(extra, usize::from(w < 900.0), "started at {w}: resizing must not measure again");
        assert_eq!(wide, narrowest(&mut app, &ctx), "started at {w}");
    }
}

#[test]
fn v3370_playback_does_not_move_the_fold() {
    let (mut app, ctx) = rig("v3370-play");
    let w = narrowest(&mut app, &ctx);
    for (on, bars) in [(true, 0), (true, 12), (false, 250), (true, 0)] {
        app.backend.engine.set_transport(on);
        app.backend.engine.seek_to(bars * app.bar_samples());
        let bar = draw(&mut app, &ctx, w, vec![]);
        assert!(bar.inline(w), "{} at bar {bars}", if on { "STOP" } else { "PLAY" });
        assert!(bar.gap() >= TOPBAR_STATUS_MIN_W);
        assert!(!draw(&mut app, &ctx, w - 1.0, vec![]).inline(w - 1.0));
    }
}

#[test]
fn v3370_smaller_controls_restore_the_bar_but_keep_an_open_menu() {
    let (mut app, ctx) = rig("v3370-style");
    let w = narrowest(&mut app, &ctx) - 10.0;
    let bar = draw(&mut app, &ctx, w, vec![]);
    assert!(!bar.inline(w));
    let more = bar.text("More\u{2026}").unwrap().center();
    let click = |pressed| egui::Event::PointerButton {
        pos: more, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    draw(&mut app, &ctx, w, vec![egui::Event::PointerMoved(more), click(true)]);
    draw(&mut app, &ctx, w, vec![click(false)]);
    assert!(egui::Popup::is_any_open(&ctx), "More… opens");
    ctx.all_styles_mut(|s| s.spacing.item_spacing.x -= 2.0);
    for _ in 0..3 {
        draw(&mut app, &ctx, w, vec![]);
        assert!(egui::Popup::is_any_open(&ctx), "measuring again must not close the menu");
    }
    draw(&mut app, &ctx, w, vec![egui::Event::PointerMoved(more), click(true)]);
    draw(&mut app, &ctx, w, vec![click(false)]);
    for _ in 0..2 {
        draw(&mut app, &ctx, w, vec![]);
    }
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(draw(&mut app, &ctx, w, vec![]).inline(w), "the narrower row fits again");
}

/// Presses and releases each key that has a control in the bar. Every press
/// must send its one engine command, once. Returns the passes of the busiest
/// frame that carried a press.
fn press_time_keys(app: &mut App, ctx: &egui::Context, w: f32, at: &str, remeasure: bool) -> usize {
    use egui::Key;
    let (tx, sent) = std::sync::mpsc::channel();
    app.backend.cmd_tx = tx;
    let key = |key, pressed| egui::Event::Key {
        key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
    };
    let mut passes = 1;
    for (k, running) in [(Key::M, false), (Key::M, false), (Key::Space, false), (Key::Space, true), (Key::Home, false), (Key::End, false)] {
        app.backend.engine.set_transport(running);
        draw(app, ctx, w, vec![]);
        if remeasure {
            ctx.all_styles_mut(|s| s.spacing.item_spacing.x += 0.01);
        }
        while sent.try_recv().is_ok() {}
        let metro = app.metro_on;
        passes = passes.max(draw(app, ctx, w, vec![key(k, true)]).passes);
        draw(app, ctx, w, vec![key(k, false)]);
        draw(app, ctx, w, vec![]);
        let actions: Vec<&str> = sent.try_iter().filter_map(|c| match c {
            Cmd::SetMetro { .. } => Some("metro"),
            Cmd::PlayAll => Some("play"),
            Cmd::StopAll => Some("stop"),
            Cmd::Seek { .. } => Some("seek"),
            _ => None,
        }).collect();
        let want = match k {
            Key::M => "metro",
            Key::Space if running => "stop",
            Key::Space => "play",
            _ => "seek",
        };
        assert_eq!(actions, [want], "{k:?} {at}");
        assert_eq!(app.metro_on, metro ^ (k == Key::M), "{k:?} {at}");
    }
    app.backend.engine.set_transport(false);
    passes
}

#[test]
fn v3370_each_shortcut_acts_once_in_every_fold_state() {
    let (mut app, ctx) = rig("v3370-keys");
    let (wide, slim) = (1440.0, 1000.0);
    for w in [wide, wide] {
        assert!(draw(&mut app, &ctx, w, vec![]).inline(w));
    }
    press_time_keys(&mut app, &ctx, wide, "inline", false);

    let bar = draw(&mut app, &ctx, slim, vec![]);
    assert!(!bar.inline(slim));
    press_time_keys(&mut app, &ctx, slim, "folded, More… closed", false);
    // The pass that measures the row draws the inline controls, then egui
    // discards it and runs the app again.
    let passes = press_time_keys(&mut app, &ctx, slim, "folded, while measuring", true);
    assert_eq!(passes, 2, "the presses must land in a measuring frame");

    let more = draw(&mut app, &ctx, slim, vec![]).text("More\u{2026}").unwrap().center();
    let click = |pressed| egui::Event::PointerButton {
        pos: more, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    draw(&mut app, &ctx, slim, vec![egui::Event::PointerMoved(more), click(true)]);
    draw(&mut app, &ctx, slim, vec![click(false)]);
    assert!(egui::Popup::is_any_open(&ctx));
    press_time_keys(&mut app, &ctx, slim, "folded, More… open", false);
    assert!(egui::Popup::is_any_open(&ctx), "More… stayed open for every press");

    draw(&mut app, &ctx, slim, vec![egui::Event::PointerMoved(more), click(true)]);
    draw(&mut app, &ctx, slim, vec![click(false)]);
    assert!(!egui::Popup::is_any_open(&ctx));
    for w in [wide, wide] {
        assert!(draw(&mut app, &ctx, w, vec![]).inline(w), "restored");
    }
    press_time_keys(&mut app, &ctx, wide, "inline again", false);
}
