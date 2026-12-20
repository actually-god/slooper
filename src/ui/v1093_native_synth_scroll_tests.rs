//! v1093 (card t_4c63c928, UI sweep native-synth-scroll): the native synth /
//! sampler body and the DRUM MACHINE body ride ONE shared `kit::solid_scroll`
//! (law 6; the v1071 chain / v1073 rack / v1046 FX idiom). Pins drive the real
//! floating windows through `ui_root`: at a roomy window nothing overflows (no
//! bar); at the forced 80x70 floor the published (content, viewport) extent
//! shows content past the viewport while the content still COVERS the whole
//! natural body, and a wheel over the viewport actually MOVES it (clipped !=
//! reachable).
use super::tests::{headless_app, test_time};
use super::*;

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Synth,
    Sampler,
    Drums,
}

fn run(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
}

fn rig(tag: &str, kind: Kind) -> (App, egui::Context, usize) {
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
            app.synth_win = Some(0);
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
fn extent(app: &mut App, ctx: &egui::Context, idx: usize, kind: Kind, win: [f32; 4]) -> (egui::Vec2, egui::Vec2) {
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

/// Wheel over the published viewport, settle, return the scroll offset.
fn wheel_offset(app: &mut App, ctx: &egui::Context, kind: Kind) -> egui::Vec2 {
    let (c, _) = ctx
        .data(|d| d.get_temp::<(egui::Pos2, egui::Vec2)>(egui::Id::new((key(kind), "probe"))))
        .expect("probe published");
    // The v1071 gesture: pointer move + Line wheel in ONE frame, repeated.
    for _ in 0..6 {
        run(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(c),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, -60.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    for _ in 0..4 {
        run(app, ctx, vec![]);
    }
    ctx.data(|d| d.get_temp::<(egui::Pos2, egui::Vec2)>(egui::Id::new((key(kind), "probe"))))
        .expect("probe still published")
        .1
}

/// ACCEPTANCE PIN: roomy window = no bar; the 80x70 floor overflows, the
/// content covers the whole natural body, and the wheel moves it.
#[test]
fn v1093_native_instrument_bodies_scroll_when_they_cannot_fit() {
    // (kind, roomy window, minimum content floor the body must cover)
    for (kind, roomy, min_c) in [
        (Kind::Synth, [20.0, 20.0, 700.0, 900.0], egui::vec2(200.0, 400.0)),
        (Kind::Sampler, [20.0, 20.0, 1300.0, 900.0], egui::vec2(200.0, 250.0)),
        (Kind::Drums, [20.0, 20.0, 900.0, 700.0], egui::vec2(100.0, 100.0)),
    ] {
        let tag = format!("v1093-{kind:?}");
        let (mut app, ctx, idx) = rig(&tag, kind);
        let e = extent(&mut app, &ctx, idx, kind, roomy);
        eprintln!("v1093 {kind:?} roomy: content {:?} viewport {:?}", e.0, e.1);
        assert_eq!(overflows(e), (false, false), "{kind:?}: roomy window fits, no bar: {e:?}");
        let e = extent(&mut app, &ctx, idx, kind, [20.0, 20.0, 80.0, 70.0]);
        eprintln!("v1093 {kind:?} floor: content {:?} viewport {:?}", e.0, e.1);
        assert!(e.0.x >= min_c.x && e.0.y >= min_c.y, "{kind:?}: content covers the natural body: {e:?} vs {min_c:?}");
        let (ox, oy) = overflows(e);
        assert!(ox || oy, "{kind:?}: the floor overflows (a bar paints): {e:?}");
        assert!(e.1.x < 120.0 && e.1.y < 70.0, "{kind:?}: viewport lives inside the floor window: {e:?}");
        if oy {
            let off = wheel_offset(&mut app, &ctx, kind);
            eprintln!("v1093 {kind:?} floor wheel offset {off:?}");
            assert!(off.y > 20.0, "{kind:?}: the wheel scrolls the body (clipped != reachable): {off:?}");
        }
    }
}

/// The DEFAULT-opened windows grow NO phantom bar: sampler + drums fit (no bar
/// at all); the 10-param FM synth's 403 px body is 21 px taller than the 430 px
/// default (those tail rows used to clip silently) so it gets the vertical bar
/// ONLY - never a horizontal one (the viewport-narrowing feedback trap).
#[test]
fn v1093_native_instrument_default_windows_show_no_bar() {
    for kind in [Kind::Synth, Kind::Sampler, Kind::Drums] {
        let tag = format!("v1093d-{kind:?}");
        let (mut app, ctx, idx) = rig(&tag, kind);
        let win = app.dyn_rect(idx).expect("float window rect");
        let e = extent(&mut app, &ctx, idx, kind, win);
        eprintln!("v1093 {kind:?} default: win {win:?} content {:?} viewport {:?}", e.0, e.1);
        let want = if kind == Kind::Synth { (false, true) } else { (false, false) };
        assert_eq!(overflows(e), want, "{kind:?}: default-open bars: {e:?}");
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
    let shared = concat!("crate::kit::solid_", "scroll(");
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
