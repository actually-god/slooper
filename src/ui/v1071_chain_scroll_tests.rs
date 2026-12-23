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

fn run_frame(
    app: &mut App,
    ctx: &egui::Context,
    sz: egui::Vec2,
    events: Vec<egui::Event>,
) -> (Vec<G>, Vec<egui::Rect>) {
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
            egui::epaint::Shape::Rect(r) => rects.push(r.rect),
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
        .copied()
        .filter(|b| b.height() >= viewport.y - 2.0 && b.width() <= 20.0 && region.contains_rect(*b))
        .collect();
    let hbars = last
        .1
        .iter()
        .copied()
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
