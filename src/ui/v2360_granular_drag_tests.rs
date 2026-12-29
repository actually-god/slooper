//! v2360 (card t_a554e320): the granular view's handles. Dragging the start
//! line, the grain's end or an edge of the spray shading edits that setting
//! exactly like its slider.
use super::grain_view::{GRAIN, SPRAY, START};
use super::tests::test_time;
use super::v1093_native_synth_scroll_pins::{extent, Kind};
use super::v1303_grain_window_pins::{drawn, find, inst, open, set, texts, Drawn, LEN};
use super::*;
use egui::epaint::{ClippedShape, Shape};
use egui::PointerButton::{Primary, Secondary};

const C4: f64 = 60.0 / 127.0 * 0.999 * LEN as f64;

fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

fn to(pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerMoved(pos)
}

struct Rig {
    app: App,
    ctx: egui::Context,
    cursor: egui::CursorIcon,
}

/// Grips by height: spray at the top, start in the middle, grain at the bottom.
struct View {
    bed: egui::Rect,
    /// The later edge of the shading, then the earlier one.
    spray: Vec<egui::Pos2>,
    start: Vec<egui::Pos2>,
    grain: Vec<egui::Pos2>,
    marks: Drawn,
}

impl Rig {
    /// Granular in a floating window, tall enough to show its sliders.
    fn new(tag: &str) -> Option<Self> {
        if !crate::fx::rustc_available() {
            return None;
        }
        let (mut app, ctx) = open(tag, "granular");
        let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
        app.dyn_wins[pos].dock = [0, 1, 0];
        extent(&mut app, &ctx, 4 + pos, Kind::Synth, [20.0, 10.0, 900.0, 830.0]);
        let mut rig = Self { app, ctx, cursor: egui::CursorIcon::Default };
        rig.set(&[(5, 0.0), (7, 0.0), (8, 1.0)]);
        Some(rig)
    }

    fn set(&mut self, patch: &[(usize, f32)]) {
        set(&mut self.app, &self.ctx, patch);
        self.app.track_synth_params[0] = inst(&self.app).values();
    }

    fn run(&mut self, events: Vec<egui::Event>) -> Vec<ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| {
            self.app.handle_shortcuts(ui.ctx());
            self.app.ui_root(ui);
        });
        self.cursor = out.platform_output.cursor_icon;
        let shapes = std::mem::take(&mut out.shapes);
        drop(self.ctx.tessellate(shapes.clone(), out.pixels_per_point));
        out.textures_delta.clear();
        shapes
    }

    fn view(&mut self) -> View {
        let shapes = self.run(vec![]);
        let pal = crate::kit::active_palette();
        let top = find(&shapes, "Grain window").bottom();
        let bottom = find(&shapes, "Output waveform").top();
        let bed = shapes.iter().find_map(|s| match &s.shape {
            Shape::Rect(r) if r.fill == pal.spec_bed && r.rect.top() >= top && r.rect.bottom() <= bottom => Some(r.rect),
            _ => None,
        }).expect("grain view");
        let mut v = View { bed, spray: vec![], start: vec![], grain: vec![], marks: drawn(&shapes) };
        for s in &shapes {
            if let Shape::Circle(c) = &s.shape {
                if c.fill == pal.accent && bed.contains(c.center) {
                    assert!(bed.expand(0.1).contains_rect(egui::Rect::from_center_size(c.center, egui::Vec2::splat(13.0))),
                        "the grip at {} is cut off", c.center);
                    match ((c.center.y - bed.top()) / bed.height() * 3.0) as i32 {
                        0 => v.spray.push(c.center),
                        1 => v.start.push(c.center),
                        _ => v.grain.push(c.center),
                    }
                }
            }
        }
        assert_eq!((v.spray.len(), v.start.len(), v.grain.len()), (2, 1, 1), "every handle is there");
        v
    }

    fn value(&self, k: usize) -> f32 {
        self.values()[k]
    }

    fn values(&self) -> Vec<f32> {
        inst(&self.app).values()
    }

    /// Press at `from`, move by `dx` in steps, let go.
    fn drag(&mut self, from: egui::Pos2, dx: f32) {
        let at = |t: f32| from + egui::vec2(dx * t, 0.0);
        self.run(vec![to(from)]);
        self.run(vec![button(from, Primary, true)]);
        self.run(vec![to(at(0.5))]);
        self.run(vec![to(at(1.0))]);
        self.run(vec![button(at(1.0), Primary, false)]);
        self.run(vec![egui::Event::PointerGone]);
        self.run(vec![]);
    }
}

fn frames(v: &View, dx: f32) -> f64 {
    f64::from(dx / v.bed.width()) * LEN as f64
}

#[test]
fn v2360_dragging_a_handle_moves_its_mark_and_only_its_setting() {
    let Some(mut rig) = Rig::new("v2360-drag") else { return };
    let base = [(GRAIN, 300.0), (SPRAY, 200.0), (START.0, 0.0)];
    // (which handle, its setting, drag)
    for (n, k, dx) in [
        (0, START.0, 90.0f32), (0, START.0, -120.0), (1, GRAIN, 70.0), (1, GRAIN, -40.0),
        (2, SPRAY, 60.0), (2, SPRAY, -30.0), (3, SPRAY, -60.0), (3, SPRAY, 30.0),
    ] {
        rig.set(&base);
        let v = rig.view();
        let grip = [v.start[0], v.grain[0], v.spray[0], v.spray[1]][n];
        let before = rig.values();
        rig.drag(grip, dx);
        let after = rig.values();
        let moved = frames(&v, dx);
        let want = f64::from(before[k]) + match n {
            0 => moved / LEN as f64 * 100.0,
            3 => -moved / 48.0,
            _ => moved / 48.0,
        };
        assert!((f64::from(after[k]) - want).abs() < 0.2, "handle {n} by {dx}: {} -> {}, want {want}", before[k], after[k]);
        for (i, (b, a)) in before.iter().zip(&after).enumerate() {
            assert!(i == k || a == b, "handle {n} also moved setting {i}: {b} -> {a}");
        }
        assert_eq!(rig.app.track_synth_params[0], after, "handle {n}: saved");
        // The mark and the grip went with the pointer.
        let now = rig.view();
        let grip_now = [now.start[0], now.grain[0], now.spray[0], now.spray[1]][n];
        assert!((grip_now.x - grip.x - dx).abs() < 0.5, "handle {n} by {dx}: grip {grip} -> {grip_now}");
        if k == START.0 {
            assert!((now.marks.line.expect("line") - C4 - moved).abs() < 200.0);
        }
        if k == SPRAY {
            let (a, b) = now.marks.spray.expect("shading");
            assert!((b - a - 2.0 * 48.0 * want).abs() < 200.0, "shading {a}..{b}");
        }
    }
    // 100% is the key's own spot again: left goes down from it, right goes
    // past the slider's end.
    for (dx, from) in [(-60.0f32, 100.0), (60.0, 0.0)] {
        rig.set(&[(START.0, 100.0)]);
        let v = rig.view();
        rig.drag(v.start[0], dx);
        let want = from + frames(&v, dx) / LEN as f64 * 100.0;
        assert!((f64::from(rig.value(START.0)) - want).abs() < 0.2, "{dx}: {} want {want}", rig.value(START.0));
    }
    // The line itself, away from every dot, and the grain's end likewise.
    rig.set(&base);
    let v = rig.view();
    rig.drag(egui::pos2(v.start[0].x + 2.0, v.start[0].y - 16.0), 50.0);
    assert!(rig.value(START.0) > 4.0, "the line is a handle: {}", rig.value(START.0));
    rig.set(&base);
    let v = rig.view();
    let end = v.marks.outline.iter().map(|p| p.0).fold(0.0, f64::max) / LEN as f64;
    let end = v.bed.left() + end as f32 * v.bed.width();
    rig.drag(egui::pos2(end, v.bed.center().y), 50.0);
    assert!(rig.value(GRAIN) > 350.0, "the grain's end is a handle: {}", rig.value(GRAIN));
}

#[test]
fn v2360_sliders_move_the_handles_and_handles_the_sliders() {
    let Some(mut rig) = Rig::new("v2360-slider") else { return };
    rig.set(&[(GRAIN, 300.0), (SPRAY, 100.0), (START.0, 0.0)]);
    // Slider to handle: drag near the bottom of the grain slider.
    let v = rig.view();
    let y = find(&rig.run(vec![]), "grain ms").center().y;
    rig.drag(egui::pos2(v.bed.left() + 20.0, y), 5.0);
    let low = rig.value(GRAIN);
    assert!(low < 50.0, "premise: the slider moved: {low}");
    let moved = rig.view().grain[0].x - v.grain[0].x;
    assert!((frames(&v, moved) / 48.0 - f64::from(low - 300.0)).abs() < 3.0, "the handle followed: {moved}");
    // Handle to slider, while the button is still down.
    let from = rig.view().start[0];
    let there = from + egui::vec2(100.0, 0.0);
    rig.run(vec![to(from)]);
    rig.run(vec![button(from, Primary, true)]);
    let shapes = rig.run(vec![to(there)]);
    let row = find(&shapes, "start %").center().y;
    let shown = rig.value(START.0);
    let all = texts(&shapes);
    let boxed = all.iter().filter(|(_, r)| (r.center().y - row).abs() < 6.0).find_map(|(t, _)| t.trim().parse::<f32>().ok());
    assert!(shown > 5.0 && (boxed.expect("value box") - shown).abs() < 0.1, "{boxed:?} vs {shown}");
    rig.run(vec![button(there, Primary, false)]);
}

#[test]
fn v2360_handles_work_at_every_extreme() {
    let Some(mut rig) = Rig::new("v2360-ends") else { return };
    for (grain, spray) in [(1.0f32, 0.0f32), (1.0, 2000.0), (2000.0, 0.0), (2000.0, 2000.0)] {
        // Start in the middle, and at either end of the view.
        for start in [0.0f32, -47.1, 52.7] {
            let patch = [(GRAIN, grain), (SPRAY, spray), (START.0, start)];
            for n in 0..4 {
                rig.set(&patch);
                let v = rig.view();
                // The way that has room to go.
                let (grip, k, dx) = [
                    (v.start[0], START.0, if start > 0.0 { -30.0 } else { 30.0 }),
                    (v.grain[0], GRAIN, if grain > 1.0 { -30.0 } else { 30.0 }),
                    (v.spray[0], SPRAY, if spray > 0.0 { -30.0 } else { 30.0 }),
                    (v.spray[1], SPRAY, if spray > 0.0 { 30.0 } else { -30.0 }),
                ][n];
                rig.run(vec![to(grip)]);
                rig.run(vec![]);
                assert_eq!(rig.cursor, egui::CursorIcon::ResizeHorizontal, "{patch:?} handle {n}");
                let before = rig.values();
                rig.drag(grip, dx);
                let after = rig.values();
                for i in 0..before.len() {
                    assert_eq!(i == k, after[i] != before[i], "{patch:?} handle {n}, setting {i}: {before:?} -> {after:?}");
                }
            }
        }
    }
    // One drag crosses the whole range either way, and small steps stay small.
    for (k, low) in [(GRAIN, 1.0f32), (SPRAY, 0.0)] {
        rig.set(&[(GRAIN, 1.0), (SPRAY, 0.0), (START.0, -40.0)]);
        let grip = |v: View| if k == GRAIN { v.grain[0] } else { v.spray[0] };
        let from = grip(rig.view());
        rig.drag(from, 1.0);
        assert!(rig.value(k) > low && rig.value(k) < low + 0.5, "one point from the bottom: {}", rig.value(k));
        for (dx, end) in [(1000.0, 2000.0), (-1000.0, low)] {
            let from = grip(rig.view());
            rig.drag(from, dx);
            assert_eq!(rig.value(k), end, "setting {k} by {dx}");
        }
    }
}

#[test]
fn v2360_lengths_stay_settable_on_short_and_long_samples() {
    let Some(mut rig) = Rig::new("v2360-lengths") else { return };
    // 50 ms and 3 minutes of sample.
    for len in [2_400usize, 8_640_000] {
        let data: Arc<[f32]> = (0..len).map(|i| i as f32 / len as f32).collect();
        rig.app.assets[0] = Asset::audio(0, "other".into(), format!("other{len}.wav").into(), data, false);
        for k in [GRAIN, SPRAY] {
            rig.set(&[(GRAIN, 40.0), (SPRAY, 40.0), (START.0, -40.0)]);
            let grip = |v: View| if k == GRAIN { v.grain[0] } else { v.spray[0] };
            let from = grip(rig.view());
            rig.drag(from, 1.0);
            let one = rig.value(k);
            assert!(one > 40.0 && one < 45.0, "{len} frames, setting {k}: one point gives {one}");
            let from = grip(rig.view());
            rig.drag(from, 1000.0);
            assert_eq!(rig.value(k), 2000.0, "{len} frames, setting {k}");
            // And back in, from many times round the short sample.
            let from = grip(rig.view());
            rig.drag(from, -1000.0);
            assert!(rig.value(k) < 50.0, "{len} frames, setting {k}: {}", rig.value(k));
        }
    }
}

#[test]
fn v2360_clicks_and_drags_elsewhere_change_nothing() {
    let Some(mut rig) = Rig::new("v2360-away") else { return };
    rig.set(&[(GRAIN, 300.0), (SPRAY, 200.0), (START.0, 0.0)]);
    let v = rig.view();
    let before = rig.values();
    let steps = rig.app.hist.undo_len();
    // Bare waveform on both sides, inside the shading, and inside the grain.
    let near = |x: f32, y: f32| egui::pos2(x, v.bed.top() + y * v.bed.height());
    let line = v.start[0].x;
    for pos in [near(v.bed.left() + 20.0, 0.5), near(v.bed.right() - 20.0, 0.8), near(line - 25.0, 0.5),
        near(line + 25.0, 0.1), near(line + 25.0, 0.9)] {
        rig.run(vec![to(pos)]);
        rig.run(vec![]);
        assert_eq!(rig.cursor, egui::CursorIcon::Default, "{pos}");
        // The last one passes over the start line: the press decides.
        for dx in [0.0, 60.0, (line - pos.x) * 1.5] {
            rig.drag(pos, dx);
            assert_eq!(rig.values(), before, "{pos} by {dx}");
        }
    }
    // A click on a handle, a drag that comes back, and the right button.
    for grip in [v.start[0], v.grain[0], v.spray[0], v.spray[1]] {
        let off = grip + egui::vec2(40.0, 0.0);
        rig.drag(grip, 0.0);
        assert_eq!(rig.values(), before, "a click on {grip}");
        rig.run(vec![to(grip)]);
        rig.run(vec![button(grip, Primary, true)]);
        rig.run(vec![to(off)]);
        assert_ne!(rig.values(), before, "premise: the drag is live");
        rig.run(vec![to(grip)]);
        rig.run(vec![button(grip, Primary, false)]);
        assert_eq!(rig.values(), before, "back where it started");
        rig.run(vec![button(grip, Secondary, true)]);
        rig.run(vec![to(off)]);
        rig.run(vec![button(off, Secondary, false)]);
        rig.run(vec![egui::Event::PointerGone]);
        rig.run(vec![]);
        assert_eq!(rig.values(), before, "right button");
    }
    assert_eq!(rig.app.hist.undo_len(), steps, "and nothing to undo");
}

#[test]
fn v2360_a_drag_is_recorded_and_undone_like_a_slider_change() {
    let Some(mut rig) = Rig::new("v2360-auto") else { return };
    let desc = rig.app.synth_registry.desc("granular").unwrap().clone();
    for (n, k, old) in [(0, START.0, 0.0), (1, GRAIN, 300.0), (2, SPRAY, 200.0)] {
        rig.set(&[(GRAIN, 300.0), (SPRAY, 200.0), (START.0, 0.0)]);
        rig.run(vec![]);
        let v = rig.view();
        let grip = [v.start[0], v.grain[0], v.spray[0]][n];
        let steps = rig.app.hist.undo_len();
        rig.app.auto_rec[0] = AutoRecState { armed: true, start: 0, caps: Vec::new() };
        rig.drag(grip, 60.0);
        let rec = std::mem::take(&mut rig.app.auto_rec[0]);
        let moved = rig.value(k);
        assert_eq!(rec.caps.len(), 1, "one setting moved");
        assert_eq!(rec.caps[0].target, desc.params[k].target(k), "the slider's own target");
        let nodes = &rec.caps[0].nodes;
        let last = nodes.last().expect("nodes").v;
        assert!(nodes.len() >= 2 && (last - desc.params[k].norm(moved)).abs() < 1e-3, "{last} for {moved}");
        assert_eq!(rig.app.track_synth_params[0][k], moved, "saved");

        assert_eq!(rig.app.hist.undo_len(), steps + 1, "one drag, one step");
        super::tests::v377_combo(&mut rig.app, &rig.ctx, egui::Key::Z, false);
        assert_eq!(rig.value(k), old, "{}", rig.app.status);
        super::tests::v377_combo(&mut rig.app, &rig.ctx, egui::Key::Z, true);
        assert_eq!(rig.value(k), moved, "{}", rig.app.status);
    }
}
