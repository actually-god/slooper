//! v1074 (card t_2d212502, UI sweep panels-scroll-b): the SYNTHS picker body
//! rides the ONE shared `kit::solid_scroll` (law 6, the v1071 chain idiom).
//! The folder section used to sit below the fixed 340 px list with no bar —
//! unreachable at the 460 px default open AND at the 240x120 float floor (the
//! `win_min_size` chain/synths floor). Pins drive the real float through
//! ui_root: the default open overflows and NOW paints a bar; a tall open fits
//! and paints NO bar ("no scrollbar when nothing overflows"); at the floor the
//! wheel sweep brings EVERY control into the viewport and the published extent
//! covers the full natural content. Source split-needle pin: the shared helper
//! is the only scroll idiom and docked + floating entries both route through
//! it.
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

struct Run {
    content: egui::Vec2,
    viewport: egui::Vec2,
    vbars: Vec<egui::Rect>,
    hbars: Vec<egui::Rect>,
    texts: Vec<G>,
    outer: egui::Rect,
}

/// Open the SYNTHS picker (track 0), optionally force it to `rect`, then wheel
/// `wheel_v` frames vertically.
fn run(tag: &str, rect: Option<[f32; 4]>, wheel_v: usize) -> Run {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let sz = egui::vec2(1440.0, 853.0);
    app.vst_scanned = true;
    app.synth_pick = Some(0);
    frame(&mut app, &ctx, vec![]);
    let kind = DynKind::Synths(0);
    let at = app.dyn_wins.iter().position(|d| d.kind == kind).expect("synths registered");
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
        .find(|(t, _, c)| t == "Synthesizers (click binds to this track):" && outer.expand(1.0).contains_rect(*c))
        .map(|(_, g, c)| g.center().clamp(c.min, c.max))
        .expect("synth header galley painted");
    for _ in 0..wheel_v {
        run_frame(&mut app, &ctx, sz, wheel(anchor, egui::vec2(0.0, -60.0)));
    }
    last = run_frame(&mut app, &ctx, sz, vec![]);
    let (content, viewport): (egui::Vec2, egui::Vec2) = ctx
        .data(|d| d.get_temp(egui::Id::new(SYNTPICK_SCROLL_EXTENT)))
        .expect("synth scroll extent published");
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
    if std::env::var("V1074_DUMP").is_ok() {
        for (t, g, c) in &last.0 {
            eprintln!("V1074DUMP {tag} {t:?} g={g:?} clip={c:?}");
        }
    }
    let texts = last.0.into_iter().filter(|(_, _, c)| outer.expand(1.0).contains_rect(*c)).collect();
    Run { content, viewport, vbars, hbars, texts, outer }
}

/// The galley shows if its rows sit inside its clip band (the vertical-reach
/// axis this pin family owns).
fn shown(t: &[G], needle: &str) -> bool {
    t.iter().any(|(s, g, c)| s.contains(needle) && g.min.y >= c.min.y - 0.5 && g.max.y <= c.max.y + 0.5)
}

/// The controls that used to clip below the fixed-height list with no bar.
const NEEDLES: [&str; 4] = [
    "piano \u{2014} default",  // first row (inside the list viewport)
    "Rescan scripts",           // button below the list
    "Plugin folders:",          // folder-section label
    "add your own folders",     // footer hint (the last control)
];

/// ACCEPTANCE PIN 1 (polarity pair): the default 460 px open overflows (the
/// folder block sits below it — v1066's own settle note) and NOW paints a bar;
/// a tall open fits and paints NO bar ("no scrollbar when nothing overflows").
#[test]
fn v1074_synth_pick_overflow_polarity() {
    let d = run("v1074def", None, 0);
    eprintln!("v1074 default: content {:?} viewport {:?} outer {:?} vbars {:?}", d.content, d.viewport, d.outer, d.vbars);
    assert!(
        d.content.y > d.viewport.y + 1.0,
        "default open overflows vertically: {:?} vs {:?}",
        d.content,
        d.viewport
    );
    assert!(!d.vbars.is_empty(), "the overflowing default open paints a vertical bar");
    let t = run("v1074tall", Some([40.0, 40.0, 560.0, 1100.0]), 0);
    eprintln!("v1074 tall: content {:?} viewport {:?}", t.content, t.viewport);
    assert!(
        t.content.y <= t.viewport.y + 1.0 && t.content.x <= t.viewport.x + 1.0,
        "the tall open fits: {:?} vs {:?}",
        t.content,
        t.viewport
    );
    assert!(t.vbars.is_empty() && t.hbars.is_empty(), "no bar when it fits: {:?} {:?}", t.vbars, t.hbars);
}

/// ACCEPTANCE PIN 2 (the card's ask): at the 240x120 float floor every
/// control is reachable through the visible vertical bar — the wheel sweep
/// shows each NEEDLE inside the viewport at some scroll position, the footer
/// starts below the fold (it NEEDS the scroll), and the published extent
/// covers the full natural content measured at the default open.
#[test]
fn v1074_synth_pick_floor_reaches_every_control() {
    let top = run("v1074top", Some([40.0, 40.0, 240.0, 120.0]), 0);
    eprintln!("v1074 floor: content {:?} viewport {:?} outer {:?}", top.content, top.viewport, top.outer);
    assert!(
        top.content.y > top.viewport.y + 1.0,
        "floor overflows vertically: {:?} vs {:?}",
        top.content,
        top.viewport
    );
    assert!(!top.vbars.is_empty(), "the overflowing floor paints a vertical bar");
    assert!(
        !shown(&top.texts, "add your own folders"),
        "the footer starts below the fold at the floor (proves it needs the scroll)"
    );
    let d = run("v1074def", None, 0);
    let mut hit = [false; 4];
    for wheels in [0usize, 6, 12, 18, 24, 30, 36, 44] {
        let r = run("v1074swp", Some([40.0, 40.0, 240.0, 120.0]), wheels);
        for (n, h) in NEEDLES.iter().zip(hit.iter_mut()) {
            if shown(&r.texts, n) {
                *h = true;
            }
        }
        if std::env::var("V1074_DUMP").is_ok() {
            eprintln!("V1074SWP wheels={wheels} hit={hit:?}");
        }
    }
    for (n, h) in NEEDLES.iter().zip(hit.iter()) {
        assert!(*h, "the control {n:?} never became visible across the floor scroll sweep");
    }
    let end = run("v1074end", Some([40.0, 40.0, 240.0, 120.0]), 44);
    assert!(
        end.content.y >= d.content.y - 2.0,
        "extent {:?} covers the full natural content {:?}",
        end.content,
        d.content
    );
    assert!(shown(&end.texts, "add your own folders"), "wheel-to-end lands the footer hint");
}

/// SOURCE pin (law 6, no twin): both entries (floating `synth_pick_window` +
/// docked `dyn_body`) call the scroll wrapper, and the wrapper rides
/// `kit::solid_scroll` (never a raw ScrollArea::both / second helper).
#[test]
fn v1074_synth_pick_rides_shared_solid_scroll() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let s = prod.find(concat!("fn synth_pick_", "scrolled(")).expect("wrapper");
    let e = prod.find(concat!("fn synth_pick_", "body(")).expect("body");
    assert!(s < e);
    let wrap = &prod[s..e];
    let active = |t: &str, n: &str| t.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(n));
    assert!(active(wrap, "crate::kit::solid_scroll("), "wrapper rides the shared helper");
    assert!(!active(wrap, "egui::ScrollArea::"), "no twin ScrollArea in the wrapper");
    assert_eq!(
        prod.matches(concat!("synth_pick_", "scrolled(ui, app, ")).count(),
        2,
        "floating window + docked dyn_body both route through the wrapper"
    );
}