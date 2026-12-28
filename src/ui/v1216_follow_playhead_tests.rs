use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::{accesskit::Toggled, Event, Modifiers, PointerButton};

fn pointer(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn render(app: &mut App, ctx: &egui::Context, width: f32, events: Vec<Event>) -> egui::FullOutput {
    ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        events,
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui))
}

fn control(app: &mut App, ctx: &egui::Context, width: f32, label: &str) -> (egui::Pos2, Option<Toggled>) {
    let mut out = render(app, ctx, width, vec![]);
    out.textures_delta.clear();
    let tree = out.platform_output.accesskit_update.expect("accessibility enabled");
    let mut matches = tree.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|text| text.eq_ignore_ascii_case(label)));
    let (_, node) = matches.next().unwrap_or_else(|| panic!("{label} button at width {width}"));
    assert!(matches.next().is_none(), "only one {label} button");
    let b = node.bounds().expect("button bounds");
    let pos = egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32);
    assert!((0.0..width).contains(&pos.x), "{label} clipped: {pos:?}");
    (pos, node.toggled())
}

fn click(app: &mut App, ctx: &egui::Context, width: f32, p: egui::Pos2) {
    render(app, ctx, width, vec![Event::PointerMoved(p), pointer(p, true)]).textures_delta.clear();
    render(app, ctx, width, vec![pointer(p, false)]).textures_delta.clear();
}

fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.px_per_sec = 480.0;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

#[test]
fn v1216_follow_toggle_round_trips_through_config() {
    let (mut app, ctx) = rig("v1216-config");
    let (follow, state) = control(&mut app, &ctx, 1440.0, "Follow");
    let (play, _) = control(&mut app, &ctx, 1440.0, "PLAY");
    assert_eq!(state, Some(Toggled::False), "old config defaults to off");
    assert!(follow.x > play.x && (follow.y - play.y).abs() < 2.0, "on the transport row");
    click(&mut app, &ctx, 1440.0, follow);
    assert_eq!(control(&mut app, &ctx, 1440.0, "Follow").1, Some(Toggled::True));
    assert_eq!(app.status, "Follow playhead: on");
    drop(app);

    // No headless_app here: its fixture overwrites config. Start a fresh
    // App against the same on-disk config and re-inspect the widget.
    let mut restarted = App::new(Backend::start());
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    assert_eq!(control(&mut restarted, &ctx, 1440.0, "Follow").1, Some(Toggled::True));
}

#[test]
fn v1216_follow_is_clickable_at_the_fold_tier() {
    let (mut app, ctx) = rig("v1216-fold");
    let (more, _) = control(&mut app, &ctx, 780.0, "More…");
    click(&mut app, &ctx, 780.0, more);
    let (follow, state) = control(&mut app, &ctx, 780.0, "Follow");
    assert_eq!(state, Some(Toggled::False));
    click(&mut app, &ctx, 780.0, follow);
    assert_eq!(control(&mut app, &ctx, 780.0, "Follow").1, Some(Toggled::True));
}

fn toggle_on(app: &mut App, ctx: &egui::Context) {
    let (pos, state) = control(app, ctx, 1440.0, "Follow");
    assert_eq!(state, Some(Toggled::False));
    click(app, ctx, 1440.0, pos);
    assert_eq!(control(app, ctx, 1440.0, "Follow").1, Some(Toggled::True));
}

fn seek_px(app: &App, x: f32) {
    app.backend.engine.seek_to((x as f64 * app.sample_rate as f64 / app.px_per_sec as f64).round() as u64);
}

fn timeline_x(app: &App) -> f32 {
    (app.backend.engine.pos() as f64 / app.sample_rate as f64 * app.px_per_sec as f64) as f32
}

#[test]
fn v1216_playing_follow_keeps_the_painted_playhead_in_band() {
    let (mut app, ctx) = rig("v1216-playing");
    toggle_on(&mut app, &ctx);
    app.backend.engine.set_transport(true);
    let w = app.grid_view_w;
    // Drive the real engine atomics through public setters. Null audio has
    // no RT clock; each seek stands for the next sampled playback position.
    for (i, frac) in [0.2, 0.75, 0.9, 0.94, 1.0, 1.7, 2.4, 1.8, 0.5, 0.0].into_iter().enumerate() {
        seek_px(&app, w * frac);
        assert!(app.backend.engine.transport_on());
        let prev = app.hscroll;
        let mut out = render(&mut app, &ctx, 1440.0, vec![]);
        let x = timeline_x(&app);
        let expected = prev.clamp(x - 0.9 * w, x - 0.1 * w).max(0.0);
        assert!((app.hscroll - expected).abs() < 0.05, "step {i}: hscroll {} vs {expected}", app.hscroll);
        let local = x - app.hscroll;
        assert!(local >= (0.1 * w).min(x) - 0.05 && local <= 0.9 * w + 0.05, "step {i}: {local} outside {w}");
        let screen_x = app.grid_vis.min.x + local;
        let y = app.grid_vis.min.y;
        let painted = out.shapes.iter().any(|cs| matches!(&cs.shape,
            egui::epaint::Shape::LineSegment { points, stroke }
                if stroke.color == COL_PLAYHEAD && (points[0].y - y).abs() < 0.05
                    && points.iter().all(|p| (p.x - screen_x).abs() < 0.05)));
        out.textures_delta.clear();
        assert!(painted, "step {i}: no grid playhead painted at {screen_x},{y}");
    }
}

#[test]
fn v1216_ruler_drag_keeps_the_camera_stable_until_release() {
    let (mut app, ctx) = rig("v1216-scrub");
    toggle_on(&mut app, &ctx);
    let w = app.grid_view_w;
    seek_px(&app, 0.5 * w);
    app.backend.engine.set_transport(true);
    frame(&mut app, &ctx, vec![]);
    let ruler = app.ruler_rect.expect("timeline ruler is painted");
    let p = egui::pos2(ruler.min.x + 0.3 * w, ruler.center().y);
    let q = p + egui::vec2(30.0, 0.0);
    frame(&mut app, &ctx, vec![Event::PointerMoved(p)]);
    frame(&mut app, &ctx, vec![pointer(p, true)]);
    frame(&mut app, &ctx, vec![Event::PointerMoved(q)]);
    assert!(ctx.dragged_id().is_some(), "real ruler drag is held");
    // The null backend doesn't consume the ruler's seek requests; publish
    // a distant playback sample while the gesture still owns the pointer.
    seek_px(&app, 2.0 * w);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.hscroll, 0.0, "scrubbing must not move the time under the pointer");
    frame(&mut app, &ctx, vec![pointer(q, false)]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.hscroll > w, "following resumes once the drag is released");
}

fn drag_scrollbar_right(app: &mut App, ctx: &egui::Context) -> f32 {
    let bar = app.grid_hsb_rect;
    assert!(!bar.is_negative(), "timeline overflows and has a real bar");
    let start = bar.center();
    let end = egui::pos2(bar.max.x - 2.0, start.y);
    frame(app, ctx, vec![Event::PointerMoved(start)]);
    frame(app, ctx, vec![pointer(start, true)]);
    frame(app, ctx, vec![Event::PointerMoved(end)]);
    let panned = app.hscroll;
    frame(app, ctx, vec![pointer(end, false)]);
    frame(app, ctx, vec![]);
    panned
}

#[test]
fn v1216_follow_off_preserves_manual_pan_during_playback() {
    let (mut app, ctx) = rig("v1216-off");
    app.backend.engine.set_transport(true);
    let w = app.grid_view_w;
    seek_px(&app, 3.0 * w);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.hscroll, 0.0, "default-off never pans to a distant playhead");
    let manual = drag_scrollbar_right(&mut app, &ctx);
    assert!(manual > w, "real scrollbar changes the offset");
    seek_px(&app, 0.0);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.hscroll, manual, "playback does not undo a manual pan");
}

#[test]
fn v1216_follow_recaptures_a_manual_pan_only_while_playing() {
    let (mut app, ctx) = rig("v1216-manual");
    toggle_on(&mut app, &ctx);
    let w = app.grid_view_w;
    seek_px(&app, 0.5 * w);
    app.backend.engine.set_transport(true);
    frame(&mut app, &ctx, vec![]);
    let manual = drag_scrollbar_right(&mut app, &ctx);
    assert!(manual > timeline_x(&app), "the drag took the playhead out of view: {manual}");
    assert!((timeline_x(&app) - app.hscroll - 0.1 * w).abs() < 0.05, "next frame re-follows to the left band edge");

    app.backend.engine.set_transport(false);
    let manual = drag_scrollbar_right(&mut app, &ctx);
    seek_px(&app, 0.0);
    frame(&mut app, &ctx, vec![]);
    assert!(manual > w);
    assert_eq!(app.hscroll, manual, "stopped follow leaves manual pan and seeks alone");
}
