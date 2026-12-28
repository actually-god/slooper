//! v1071 (card t_6011f1f7, UI sweep panels-scroll-a): the MIXER CHAIN window
//! body rides the ONE shared `kit::floating_scroll` (law 6). Pins drive the real
//! float through ui_root: default open fits (published extent covers the
//! content, NO bar paints); at the 240x120 float floor (the `win_min_size`
//! chain/synths floor, the v1032 "win-floor" size) the body overflows, paints
//! both bars, the extent covers the full natural content measured at the
//! default open, and wheel-to-end brings the LAST control (the footer note)
//! fully into the viewport. Source split-needle pin: the shared helper is
//! the only scroll idiom (no twin ScrollArea wrapper) and docked + floating
//! entries both route through it.
use super::tests::{frame, headless_app, test_time};
use super::*;

type G = (String, egui::Rect, egui::Rect);
type Paint = (Vec<G>, Vec<(egui::Rect, bool)>);

fn run_frame(
    app: &mut App,
    ctx: &egui::Context,
    sz: egui::Vec2,
    events: Vec<egui::Event>,
) -> Paint {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut texts = Vec::new();
    let mut rects = Vec::new();
    for cs in out.shapes.iter() {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let mb = t.galley.mesh_bounds;
                if mb.is_negative() || (mb.max.x - mb.min.x) < 0.5 {
                    continue;
                }
                let r = egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
                texts.push((t.galley.text().trim().to_string(), r, cs.clip_rect));
            }
            egui::epaint::Shape::Rect(r) => rects.push((r.rect, r.fill.a() != 0)),
            _ => {}
        }
    }
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    (texts, rects)
}

fn wheel(p: egui::Pos2, d: egui::Vec2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(p),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: d,
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn chain_rows() -> Vec<ChainRow> {
    ["reverb", "delay", "compressor", "eq", "chorus", "tremolo", "limiter"]
        .iter()
        .map(|s| ChainRow::Script { stem: (*s).into(), params: Vec::new(), bypass: false, sc_srcs: 0, sc_duck_amount: 0.0, sc_last_amount: 0.0 })
        .collect()
}

struct Run {
    content: egui::Vec2,
    viewport: egui::Vec2,
    vbars: Vec<egui::Rect>,
    hbars: Vec<egui::Rect>,
    texts: Vec<G>,
    outer: egui::Rect,
}

/// Open the chain window (track 0), optionally force it to `rect`, then wheel
/// `wheel_v` frames vertically and `wheel_h` frames horizontally.
fn run(tag: &str, rect: Option<[f32; 4]>, wheel_v: usize, wheel_h: usize) -> Run {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let sz = egui::vec2(1440.0, 853.0);
    app.vst_scanned = true;
    app.fx_rows[0] = chain_rows();
    app.fx_window = Some(0);
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Chain(0);
    let at = app.dyn_wins.iter().position(|d| d.kind == kind).expect("chain registered");
    if let Some(r) = rect {
        // v305: the STORE is the source of truth (the staged request is only
        // the trigger) — write both, as a geometry writer does.
        app.dyn_wins[at].rect = r;
        app.request_float_rect(4 + at, r);
    }
    let mut last = (Vec::new(), Vec::new());
    for _ in 0..4 {
        last = run_frame(&mut app, &ctx, sz, vec![]);
    }
    let w = app.dyn_wins[at].rect;
    let outer = egui::Rect::from_min_size(egui::pos2(w[0], w[1]), egui::vec2(w[2], w[3]));
    if let Some(r) = rect {
        assert!(
            (w[2] - r[2]).abs() <= 2.0 && (w[3] - r[3]).abs() <= 2.0,
            "the forced rect landed: live {w:?} vs requested {r:?}"
        );
    }
    // wheel anchor = the body's own header galley (its clip is the scroll band)
    let anchor = last
        .0
        .iter()
        .find(|(t, _, c)| t == "Chain (top = first):" && outer.expand(1.0).contains_rect(*c))
        .map(|(_, g, c)| g.center().clamp(c.min, c.max))
        .expect("chain header galley painted");
    for i in 0..(wheel_v + wheel_h) {
        let d = if i < wheel_v { egui::vec2(0.0, -60.0) } else { egui::vec2(-60.0, 0.0) };
        run_frame(&mut app, &ctx, sz, wheel(anchor, d));
    }
    last = run_frame(&mut app, &ctx, sz, vec![]);
    let (content, viewport): (egui::Vec2, egui::Vec2) = ctx
        .data(|d| d.get_temp(egui::Id::new(CHAIN_SCROLL_EXTENT)))
        .expect("chain scroll extent published");
    let region = outer.expand(4.0);
    let vbars = last
        .1
        .iter()
        .map(|(r, _)| *r)
        .filter(|b| b.height() >= viewport.y - 2.0 && b.width() <= 20.0 && region.contains_rect(*b))
        .collect();
    let hbars = last
        .1
        .iter()
        .map(|(r, _)| *r)
        .filter(|b| b.width() >= viewport.x - 2.0 && b.height() <= 20.0 && region.contains_rect(*b))
        .collect();
    if std::env::var("V1071_DUMP").is_ok() {
        for (t, g, c) in &last.0 {
            eprintln!("V1071DUMP {tag} {t:?} g={g:?} clip={c:?}");
        }
    }
    let texts = last.0.into_iter().filter(|(_, _, c)| outer.expand(1.0).contains_rect(*c)).collect();
    Run { content, viewport, vbars, hbars, texts, outer }
}

fn shown_prefix(t: &[G], needle: &str) -> bool {
    // VERTICAL reachability (this pin's axis): the galley's rows sit inside
    // its clip band; its x spill (an unwrapped line wider than the floor)
    // is the horizontal bar's job (v1071_chain_floor_scrolls_horizontally).
    t.iter().any(|(s, g, c)| {
        s.starts_with(needle) && g.min.y >= c.min.y - 0.5 && g.max.y <= c.max.y + 0.5
    })
}

/// ACCEPTANCE PIN 1: default open fits and paints NO bar (the "no scrollbar
/// when nothing overflows" polarity); the floor float overflows, paints a
/// bar, and the extent covers the full natural content.
#[test]
fn v1071_chain_default_fits_floor_overflows() {
    let d = run("v1071def", None, 0, 0);
    eprintln!("v1071 default: content {:?} viewport {:?} outer {:?}", d.content, d.viewport, d.outer);
    assert!(
        d.content.y <= d.viewport.y + 1.0 && d.content.x <= d.viewport.x + 1.0,
        "default open fits: {:?} vs {:?}",
        d.content,
        d.viewport
    );
    assert!(d.vbars.is_empty() && d.hbars.is_empty(), "no bar when it fits: {:?} {:?}", d.vbars, d.hbars);
    let f = run("v1071flr", Some([40.0, 40.0, 240.0, 120.0]), 0, 0);
    eprintln!("v1071 floor: content {:?} viewport {:?} outer {:?}", f.content, f.viewport, f.outer);
    assert!(f.content.y > f.viewport.y + 1.0, "floor overflows vertically: {:?} vs {:?}", f.content, f.viewport);
    assert!(!f.vbars.is_empty(), "the overflowing body paints a vertical bar");
    assert!(
        f.content.y >= d.content.y - 2.0,
        "extent {:?} covers the full natural content {:?}",
        f.content,
        d.content
    );
}

/// ACCEPTANCE PIN 2: at the floor, wheel-to-end brings the LAST control (the
/// footer note) into the viewport, and the row/add/folder controls are each
/// reachable by scrolling (none permanently clipped).
#[test]
fn v1071_chain_floor_reaches_last_control() {
    let top = run("v1071top", Some([40.0, 40.0, 240.0, 120.0]), 0, 0);
    assert!(
        !shown_prefix(&top.texts, "Chain slots run top-down"),
        "the footer starts below the fold at the floor (proves it needs the scroll)"
    );
    let end = run("v1071end", Some([40.0, 40.0, 240.0, 120.0]), 40, 0);
    assert!(
        shown_prefix(&end.texts, "Chain slots run top-down"),
        "wheel-to-end brings the footer note fully into the viewport: {:?}",
        end.texts.iter().filter(|(s, _, _)| s.starts_with("Chain slots")).collect::<Vec<_>>()
    );
}

/// ACCEPTANCE PIN 3 (horizontal axis): a floor-width window cannot hold the
/// add row (the 320 px VST combo), so the shared area overflows
/// horizontally too and the bar paints.
#[test]
fn v1071_chain_floor_scrolls_horizontally() {
    let f = run("v1071hor", Some([40.0, 40.0, 240.0, 120.0]), 0, 0);
    eprintln!("v1071 hor: content {:?} viewport {:?} hbars {:?}", f.content, f.viewport, f.hbars);
    assert!(f.content.x > f.viewport.x + 1.0, "floor overflows horizontally: {:?} vs {:?}", f.content, f.viewport);
    assert!(!f.hbars.is_empty(), "the horizontal bar paints");
}

/// SOURCE pin (law 6, no twin): both entries (floating `effects_window` +
/// docked `dyn_body`) call the scroll wrapper, and the wrapper rides
/// `kit::floating_scroll` (never a raw ScrollArea::both / second helper).
#[test]
fn v1071_chain_rides_shared_floating_scroll() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let s = prod.find(concat!("fn chain_win_", "scrolled(")).expect("wrapper");
    let e = prod.find(concat!("fn chain_win_", "body(")).expect("body");
    assert!(s < e);
    let wrap = &prod[s..e];
    let active = |t: &str, n: &str| t.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(n));
    assert!(active(wrap, "crate::kit::floating_scroll("), "wrapper rides the shared helper");
    assert!(!active(wrap, "egui::ScrollArea::"), "no twin ScrollArea in the wrapper");
    assert_eq!(
        prod.matches(concat!("chain_win_", "scrolled(ui, app, loop_i)")).count(),
        2,
        "floating window + docked dyn_body both route through the wrapper"
    );
}


const FOOTER: &str = "Chain slots run top-down";

fn slot_name(i: usize) -> String {
    format!("slot-{i:02}")
}

fn viewport(ctx: &egui::Context) -> (egui::Rect, egui::Vec2, egui::Vec2) {
    let (content, size) = ctx.data(|d| d.get_temp(egui::Id::new(CHAIN_SCROLL_EXTENT)))
        .expect("chain scroll extent");
    let (center, offset) = ctx.data(|d| d.get_temp(egui::Id::new((CHAIN_SCROLL_EXTENT, "probe"))))
        .expect("chain scroll probe");
    (egui::Rect::from_center_size(center, size), content, offset)
}

fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    }
}

fn v1249_chain_scroll_case(tag: &str, width: f32, height: f32) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let screen = egui::vec2(1440.0, 853.0);
    app.vst_scanned = true;
    app.fx_window = Some(0);
    let slot_count = 44;
    app.fx_rows[0] = (0..slot_count).map(|i| ChainRow::Script {
        stem: slot_name(i), params: Vec::new(), bypass: false, sc_srcs: 0, sc_duck_amount: 0.0, sc_last_amount: 0.0,
    }).collect();
    frame(&mut app, &ctx, vec![]);
    let at = app.dyn_wins.iter().position(|d| d.kind == DynKind::Chain(0)).expect("chain registered");
    let requested = [40.0, 40.0, width, height];
    app.dyn_wins[at].rect = requested;
    app.request_float_rect(4 + at, requested);
    for _ in 0..4 { frame(&mut app, &ctx, vec![]); }
    let [x, y, w, h] = app.dyn_wins[at].rect;
    let outer = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h)).expand(1.0);
    assert!((w - width).abs() <= 2.0 && (h - height).abs() <= 2.0, "chain size did not apply: {outer:?}");
    let (view, content, start) = viewport(&ctx);
    assert!(content.y - view.height() > 100.0 && start.y == 0.0, "fixture must overflow: {view:?} {content:?}");
    let edge = view.right_center() + egui::vec2(crate::kit::SCROLLBAR_W * 0.5, 0.0);
    let (_, dormant) = run_frame(&mut app, &ctx, screen, vec![egui::Event::PointerGone]);
    let tracks = |rects: &[(egui::Rect, bool)]| -> Vec<egui::Rect> {
        rects.iter().filter_map(|(r, visible)| (*visible && outer.contains_rect(*r)
            && (r.width() - crate::kit::SCROLLBAR_W).abs() <= 0.5
            && (r.top() - view.top()).abs() <= 1.0 && (r.bottom() - view.bottom()).abs() <= 1.0
        ).then_some(*r)).collect()
    };
    assert!(tracks(&dormant).is_empty(), "no revealed track away from chain");
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(edge)]);
    let (texts, painted) = run_frame(&mut app, &ctx, screen, vec![]);
    let bars = tracks(&painted);
    assert_eq!(bars.len(), 1, "one outer vertical track when hovered: {bars:?}; viewport {view:?}");
    let bar = bars[0];
    assert!(bar.left() >= view.right() - 0.5, "track intrudes on the content clip: {bar:?} {view:?}");
    let (thumb, _) = painted.iter().find(|(r, visible)| {
        *visible && bar.expand(0.5).contains_rect(*r) && r.height() < bar.height() - 1.0
            && (r.width() - bar.width()).abs() <= 0.5
    }).expect("painted vertical thumb");
    let thumb_travel = bar.height() - thumb.height();

    let collect_rows = |seen: &mut [bool], paint: &[G]| {
        for (label, ink, clip) in paint.iter().filter(|(_, _, c)| outer.contains_rect(*c)) {
            assert!(!ink.intersect(*clip).intersects(bar.shrink(0.5)),
                "track overlaps {label:?}: visible ink {:?}, track {bar:?}", ink.intersect(*clip));
            if let Some(i) = label.strip_prefix("slot-").and_then(|s| s.parse::<usize>().ok()) {
                assert!((clip.top() - view.top()).abs() <= 1.0 && (clip.bottom() - view.bottom()).abs() <= 1.0,
                    "slot {i} has its own vertical viewport: {clip:?} vs {view:?}");
                if clip.contains_rect(*ink) { seen[i] = true; }
            }
        }
    };
    let mut wheeled = vec![false; slot_count];
    collect_rows(&mut wheeled, &texts);
    assert!(wheeled[0] && !wheeled[slot_count - 1], "initial slots should start above and below the fold");
    // Start over a slot and stay over the same viewport as the list scrolls beneath the pointer.
    // The main window's own FX row list paints the same slot labels, so the
    // anchor must stay inside the chain window's outer rect (v1071 `run()`
    // filters the same way; an unfiltered find lands on the main-window
    // galley and wheels the Background layer).
    let anchor = texts.iter()
        .filter(|(_, _, c)| outer.contains_rect(*c))
        .find(|(s, g, c)| s == &slot_name(0) && c.contains_rect(*g))
        .expect("visible first chain row").1.center();
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(anchor)]);
    let mut last = texts;
    let steps = slot_count * 8;
    for _ in 0..steps {
        last = run_frame(&mut app, &ctx, screen, vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -7.0),
            phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE,
        }]).0;
        collect_rows(&mut wheeled, &last);
        if (viewport(&ctx).2.y - (content.y - view.height())).abs() <= 0.5 && shown_prefix(&last, FOOTER) { break; }
    }
    assert!(wheeled.iter().all(|v| *v), "wheel missed slots: {wheeled:?}; probe {:?}, anchor {anchor:?} on {:?}", viewport(&ctx), ctx.layer_id_at(anchor));
    assert!(shown_prefix(&last, FOOTER), "wheel must reach the footer after the last slot");

    // Grab the same thumb at the end, then sweep back in small moves so that every slot is sampled.
    let grab = egui::pos2(bar.center().x, bar.bottom() - thumb.height() * 0.5);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(grab)]);
    frame(&mut app, &ctx, vec![pointer_button(grab, true)]);
    let mut dragged = vec![false; slot_count];
    collect_rows(&mut dragged, &last);
    let steps = slot_count * 2;
    for i in 1..=steps {
        let p = grab - egui::vec2(0.0, (thumb_travel + 1.0) * i as f32 / steps as f32);
        let (paint, _) = run_frame(&mut app, &ctx, screen, vec![egui::Event::PointerMoved(p)]);
        collect_rows(&mut dragged, &paint);
    }
    let top = grab - egui::vec2(0.0, thumb_travel + 2.0);
    frame(&mut app, &ctx, vec![pointer_button(top, false)]);
    assert!(viewport(&ctx).2.y <= 1.0, "the outer scrollbar thumb must reach the top");
    assert!(dragged.iter().all(|v| *v), "thumb drag missed slots: {dragged:?}");
}

#[test]
fn v1249_chain_one_scrollbar_at_float_floor() {
    v1249_chain_scroll_case("v1249floor", 240.0, 120.0);
}

#[test]
fn v1249_chain_one_scrollbar_at_large_size() {
    v1249_chain_scroll_case("v1249large", 700.0, 630.0);
}

#[test]
fn v1249_chain_scroll_owner_completeness() {
    let source = include_str!("../ui.rs").split("\nmod tests").next().unwrap();
    assert_eq!(source.matches(concat!("chain_win_", "scrolled(ui, app, loop_i)")).count(), 2,
        "floating window + docked dyn_body both route through the wrapper");
    let chain = source.split_once(concat!("fn chain_win_", "scrolled(")).unwrap().1
        .split_once(concat!("fn arrow_", "button(")).unwrap().0;
    let body = chain.split_once(concat!("fn chain_win_", "body(")).unwrap().1;
    let active = |s: &str, name: &str| s.lines()
        .filter(|l| !l.trim_start().starts_with("//") && l.contains(name)).count();
    let helper = concat!("kit::floating_", "scroll(");
    assert_eq!(active(chain, helper), 1, "one shared owner for the FX chain window");
    assert_eq!(active(body, helper), 0, "no nested list scroller, including inside the combo popup");
    assert_eq!(active(chain, concat!("Scroll", "Area::")), 0, "no raw scroll-area twin");
    assert_eq!(active(body, concat!("kit::scroll_", "style()")), 1,
        "the hosted-plugin combo's built-in popup inherits the kit style");
}
