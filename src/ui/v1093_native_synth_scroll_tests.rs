//! v1093 (card t_4c63c928, UI sweep native-synth-scroll): the native synth /
//! sampler body and the DRUM MACHINE body ride ONE shared `kit::floating_scroll`
//! (law 6; the v1071 chain / v1073 rack / v1046 FX idiom). Pins drive the real
//! floating windows through `ui_root`: only overflowing axes get bars. The
//! sampler can overflow horizontally even in a roomy window (full MIDI range).
//! At the minimum float size the published (content, viewport) extent
//! shows content past the viewport while the content still COVERS the whole
//! natural body, and dragging each painted thumb reaches the end of its
//! scroll range (clipped != reachable).
use super::tests::{headless_app, test_time};
use super::*;

pub(super) const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Synth,
    Sampler,
    Drums,
}

pub(super) fn run(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let shapes = std::mem::take(&mut out.shapes);
    let _ = ctx.tessellate(shapes.clone(), out.pixels_per_point);
    out.textures_delta.clear();
    shapes
}

pub(super) fn rig(tag: &str, kind: Kind) -> (App, egui::Context, usize) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    match kind {
        Kind::Synth | Kind::Sampler => {
            app.set_track_synth_stem(0, if kind == Kind::Synth { "fm" } else { "sampler" });
            assert!(app.track_synth_inst[0].is_some(), "{tag}: synth bound (premise)");
            for _ in 0..3 {
                run(&mut app, &ctx, vec![]);
            }
            app.open_synth_window(0);
        }
        Kind::Drums => app.show_drums = true,
    }
    for _ in 0..4 {
        run(&mut app, &ctx, vec![]);
    }
    let want = if kind == Kind::Drums { DynKind::Drums } else { DynKind::Synth(0) };
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == want).expect("window registered");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[idx - 4].dock = [0, 1, 0];
    for _ in 0..3 {
        run(&mut app, &ctx, vec![]);
    }
    (app, ctx, idx)
}

fn key(kind: Kind) -> &'static str {
    if kind == Kind::Drums { DRUM_SCROLL_EXTENT } else { SYNTH_SCROLL_EXTENT }
}

/// Force the float to `win`, settle, return (content, viewport).
pub(super) fn extent(app: &mut App, ctx: &egui::Context, idx: usize, kind: Kind, win: [f32; 4]) -> (egui::Vec2, egui::Vec2) {
    *win_rect_mut(app, idx) = win;
    app.request_float_rect(idx, win);
    for _ in 0..8 {
        run(app, ctx, vec![]);
    }
    ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(key(kind))))
        .expect("scroll extent published")
}

fn overflows(e: (egui::Vec2, egui::Vec2)) -> (bool, bool) {
    (e.0.x > e.1.x + 1.0, e.0.y > e.1.y + 1.0)
}

pub(super) fn probe(ctx: &egui::Context, kind: Kind) -> (egui::Pos2, egui::Vec2) {
    ctx.data(|d| d.get_temp(egui::Id::new((key(kind), "probe"))))
        .expect("scroll viewport and offset published")
}

/// The floating bar paints track then thumb (2026-12-22 UX intake, item 6).
/// Reveal it first by moving into the viewport or onto the bar gutter.
/// Match the track against the viewport edge and check the clip as well as
/// the raw paint.
pub(super) fn painted_thumb(
    shapes: &[egui::epaint::ClippedShape],
    view: egui::Rect,
    axis: usize,
) -> Option<egui::Rect> {
    let cross = 1 - axis;
    let near = |a: f32, b: f32| (a - b).abs() < 0.75;
    shapes.windows(2).find_map(|pair| {
        let (egui::Shape::Rect(track), egui::Shape::Rect(thumb)) = (&pair[0].shape, &pair[1].shape) else {
            return None;
        };
        let t = track.rect;
        let h = thumb.rect;
        (near(t.min[axis], view.min[axis])
            && near(t.max[axis], view.max[axis])
            && near(t.max[cross], view.max[cross] + crate::kit::SCROLLBAR_W)
            && (crate::kit::SCROLLBAR_IDLE_W - 0.5..=crate::kit::SCROLLBAR_W + 0.5).contains(&t.size()[cross])
            && near(h.min[cross], t.min[cross])
            && near(h.max[cross], t.max[cross])
            && h.size()[axis] < t.size()[axis]
            && pair[1].clip_rect.contains_rect(h)
            && thumb.fill.a() > 0
            && thumb.fill != track.fill)
            .then_some(h)
    })
}

pub(super) fn drag_thumb(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    run(app, ctx, vec![egui::Event::PointerMoved(from)]);
    run(app, ctx, vec![button(from, true)]);
    run(app, ctx, vec![egui::Event::PointerMoved(to)]);
    run(app, ctx, vec![button(to, false)]);
}

/// ACCEPTANCE PIN: no bar on a fitted axis; at minimum float size both
/// painted thumbs can drag all the way to the end of the full body.
#[test]
fn v1093_native_instrument_bodies_scroll_when_they_cannot_fit() {
    // (kind, roomy window, horizontal overflow, minimum content floor)
    for (kind, roomy, wide, min_c) in [
        (Kind::Synth, [20.0, 20.0, 700.0, 900.0], false, egui::vec2(200.0, 400.0)),
        (Kind::Sampler, [20.0, 20.0, 1300.0, 900.0], true, egui::vec2(200.0, 250.0)),
        (Kind::Drums, [20.0, 20.0, 900.0, 700.0], false, egui::vec2(100.0, 100.0)),
    ] {
        let tag = format!("v1093-{kind:?}");
        let (mut app, ctx, idx) = rig(&tag, kind);
        let e = extent(&mut app, &ctx, idx, kind, roomy);
        eprintln!("v1093 {kind:?} roomy: content {:?} viewport {:?}", e.0, e.1);
        assert_eq!(overflows(e), (wide, false), "{kind:?}: roomy window extents: {e:?}");
        let view = egui::Rect::from_center_size(probe(&ctx, kind).0, e.1);
        let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(view.center())]);
        assert_eq!(painted_thumb(&shapes, view, 0).is_some(), wide, "{kind:?}: roomy horizontal paint");
        assert!(painted_thumb(&shapes, view, 1).is_none(), "{kind:?}: roomy vertical axis fits");
        let [min_w, min_h] = win_min_size(&app, idx);
        let e = extent(&mut app, &ctx, idx, kind, [20.0, 20.0, min_w, min_h]);
        assert!(e.0.x >= min_c.x && e.0.y >= min_c.y, "{kind:?}: content covers the natural body: {e:?} vs {min_c:?}");
        assert_eq!(overflows(e), (true, true), "{kind:?}: floor overflows on both axes: {e:?}");
        assert!(e.1.x < 120.0 && e.1.y < min_h, "{kind:?}: viewport lives inside the floor window: {e:?}");
        for axis in 0..2 {
            let (center, before) = probe(&ctx, kind);
            let view = egui::Rect::from_center_size(center, e.1);
            let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
            let thumb = painted_thumb(&shapes, view, axis).unwrap_or_else(|| {
                for s in &shapes {
                    if let egui::Shape::Rect(r) = &s.shape {
                        if r.rect.intersects(view.expand(16.0)) && s.clip_rect.width() < 200.0 {
                            eprintln!("rect {:?}, clip {:?}, fill {:?}", r.rect, s.clip_rect, r.fill);
                        }
                    }
                }
                panic!("{kind:?}: axis {axis} has no revealed floating thumb at {view:?}");
            });
            let mut to = thumb.center();
            to[axis] = view.max[axis] + 12.0;
            drag_thumb(&mut app, &ctx, thumb.center(), to);
            let (_, after) = probe(&ctx, kind);
            let end = e.0[axis] - e.1[axis];
            assert!((after[axis] - end).abs() <= 1.0 && after[axis] > before[axis],
                "{kind:?} axis {axis}: drag {before:?} → {after:?}; expected end {end}");
        }
    }
}

/// The default windows grow no phantom bar: the synth kit extends vertically,
/// while the sampler and the stock 16-step drum grid fit the available viewport.
#[test]
fn v1093_native_instrument_default_windows_show_no_bar() {
    for kind in [Kind::Synth, Kind::Sampler, Kind::Drums] {
        let tag = format!("v1093d-{kind:?}");
        let (mut app, ctx, idx) = rig(&tag, kind);
        let win = app.dyn_rect(idx).expect("float window rect");
        let e = extent(&mut app, &ctx, idx, kind, win);
        eprintln!("v1093 {kind:?} default: win {win:?} content {:?} viewport {:?}", e.0, e.1);
        if kind == Kind::Drums {
            // The unbounded 16-step grid contributes its full width to the float.
            assert!(e.0.x > e.1.x && e.0.y <= e.1.y, "16-step default fits vertically: {e:?}");
        }
        let want = match kind {
            Kind::Synth => (false, true),
            Kind::Sampler => (true, false),
            Kind::Drums => (true, false),
        };
        assert_eq!(overflows(e), want, "{kind:?}: default-open extents: {e:?}");
        let view = egui::Rect::from_center_size(probe(&ctx, kind).0, e.1);
        let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(view.center())]);
        assert_eq!(
            (painted_thumb(&shapes, view, 0).is_some(), painted_thumb(&shapes, view, 1).is_some()),
            want,
            "{kind:?}: default-open paint",
        );
    }
}

/// Law 6 source pin: the scroll rides the shared helper (never a raw twin),
/// and both the float window and the docked panel route through the wrappers.
/// Needles are concat-split so this file's own literals cannot satisfy them.
#[test]
fn v1093_native_instrument_scroll_uses_the_shared_helper() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find(concat!("#[cfg(", "test)]\n", "mod tests")).unwrap_or(src.len())];
    let region = |start: &str, end: &str| {
        let a = prod.find(start).unwrap_or_else(|| panic!("missing {start}"));
        let b = a + prod[a..].find(end).unwrap_or_else(|| panic!("missing {end}"));
        &prod[a..b]
    };
    let shared = concat!("crate::kit::floating_", "scroll(");
    let raw = concat!("egui::Scroll", "Area::");
    let s = region(concat!("fn synth_sliders_", "scrolled("), concat!("/// v35: synth slider ", "body"));
    assert_eq!(s.matches(shared).count(), 1, "synth wrapper rides the shared helper once");
    assert_eq!(s.matches(raw).count(), 0, "synth wrapper: no raw ScrollArea twin");
    let d = region(concat!("fn drum_win_", "scrolled("), concat!("/// v39: MASTER ", "OUT"));
    assert_eq!(d.matches(shared).count(), 1, "drum wrapper rides the shared helper once");
    assert_eq!(d.matches(raw).count(), 0, "drum wrapper: no raw ScrollArea twin");
    // float + dock entries both route through the wrappers (one body each).
    assert_eq!(prod.matches(concat!("app.synth_sliders_", "body(ui")).count(), 0, "no unwrapped synth entry");
    assert_eq!(prod.matches(concat!("app.drum_win_", "scrolled(ui)")).count(), 2, "float + dock drum entries");
    assert_eq!(prod.matches(concat!("app.drum_win_", "body(ui)")).count(), 0, "no unwrapped drum entry");
    assert_eq!(prod.matches(concat!("app.synth_sliders_", "scrolled(ui, t)")).count(), 2, "float + dock synth entries");
}
