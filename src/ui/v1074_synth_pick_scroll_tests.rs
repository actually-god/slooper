//! The SYNTHS picker uses one shared `kit::floating_scroll`. Through real
//! `ui_root` frames, v1074 pins overflow and folder-control reachability
//! (including horizontal overflow for long paths); v1250 verifies the
//! floating chrome and walks a long list via wheel and thumb drag.
use super::tests::{frame, fresh_ctx, headless_app, test_time};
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
            egui::epaint::Shape::Rect(r) if r.fill.a() > 0 => {
                rects.push(r.rect.intersect(cs.clip_rect));
            }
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

fn picker_app(tag: &str) -> App {
    // The path row must fit at 560 px but overflow at the 240 px floor.
    picker_app_with_synth_dir(
        tag,
        std::path::PathBuf::from("slooper-v1089-layout-fixture").join("native-synths"),
    )
}

/// Control the painted script-directory path after boot: `headless_app` seeds
/// it under TMPDIR, whose length is not part of the pin.
fn picker_app_with_synth_dir(tag: &str, synth_dir: std::path::PathBuf) -> App {
    let mut app = headless_app(tag);
    app.synth_registry.set_dir_for_layout_test(synth_dir);
    app
}

/// Open the real picker unscrolled in a new context and wheel `wheel_v` frames
/// vertically, then `wheel_h` frames horizontally.
fn run(app: &mut App, tag: &str, rect: Option<[f32; 4]>, wheel_v: usize, wheel_h: usize) -> Run {
    let ctx = fresh_ctx(app);
    let sz = egui::vec2(1440.0, 853.0);
    app.vst_scanned = true;
    app.synth_pick = Some(0);
    frame(app, &ctx, vec![]);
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
        last = run_frame(app, &ctx, sz, vec![]);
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
    if wheel_v + wheel_h == 0 {
        // The shared floating track is intentionally invisible away from its viewport.
        run_frame(app, &ctx, sz, vec![egui::Event::PointerMoved(anchor)]);
    }
    for i in 0..(wheel_v + wheel_h) {
        // 1-line steps: a big delta saturates the scroll in ONE frame and the
        // sweep would only ever sample the two ends.
        let d = if i < wheel_v { egui::vec2(0.0, -1.0) } else { egui::vec2(-1.0, 0.0) };
        run_frame(app, &ctx, sz, wheel(anchor, d));
    }
    last = run_frame(app, &ctx, sz, vec![]);
    let (content, viewport): (egui::Vec2, egui::Vec2) = ctx
        .data(|d| d.get_temp(egui::Id::new(SYNTPICK_SCROLL_EXTENT)))
        .expect("synth scroll extent published");
    let region = outer.expand(4.0);
    let vbars: Vec<egui::Rect> = last
        .1
        .iter()
        .copied()
        .filter(|b| b.height() >= viewport.y - 2.0 && b.width() <= 20.0 && region.contains_rect(*b))
        .collect();
    let hbars: Vec<egui::Rect> = last
        .1
        .iter()
        .copied()
        .filter(|b| b.width() >= viewport.x - 2.0 && b.height() <= 20.0 && region.contains_rect(*b))
        .collect();
    if std::env::var("V1074_DUMP").is_ok() {
        for (t, g, c) in &last.0 {
            eprintln!("V1074DUMP {tag} v={wheel_v} h={wheel_h} {t:?} g={g:?} clip={c:?}");
        }
    }
    let texts: Vec<G> = last.0.into_iter().filter(|(_, _, c)| outer.expand(1.0).contains_rect(*c)).collect();
    Run { content, viewport, vbars, hbars, texts, outer }
}

/// The galley shows if its CENTER sits inside its clip band — a control is
/// reachable when a user can see and click its middle (an edge-straddling
/// galley is mid-scroll, not yet landed).
fn shown(t: &[G], needle: &str) -> bool {
    t.iter().any(|(s, g, c)| s.contains(needle) && c.contains(g.center()))
}

const FLOOR: [f32; 4] = [40.0, 40.0, 240.0, 120.0];

/// The vertical-axis controls that used to clip below the fixed-height list
/// with no bar. (The Rescan-scripts button is the horizontal-axis case.)
/// v1066 restructured the folder block: "Add folder\u{2026}" + the dir labels
/// are the tail controls now (the old v980 footer hint is gone).
const VNEEDLES: [&str; 3] = [
    "piano \u{2014} default", // first row (inside the list viewport)
    "Plugin folders:",        // folder-section label
    "Add folder\u{2026}",     // folder-section button (v1066)
];

/// The minimum-height open overflows, but a tall open with the same short
/// list fits and must not paint a vertical bar.
#[test]
fn v1074_synth_pick_overflow_polarity() {
    let mut app = picker_app("v1074-overflow");
    let d = run(&mut app, "short", Some([40.0, 40.0, 560.0, 120.0]), 0, 0);
    eprintln!("v1074 short: content {:?} viewport {:?} outer {:?} vbars {:?}", d.content, d.viewport, d.outer, d.vbars);
    assert!(
        d.content.y > d.viewport.y + 1.0,
        "short open overflows vertically: {:?} vs {:?}",
        d.content,
        d.viewport
    );
    assert!(!d.vbars.is_empty(), "the overflowing short open paints a vertical bar");
    let t = run(&mut app, "tall", Some([40.0, 40.0, 560.0, 760.0]), 0, 0);
    eprintln!("v1074 tall: content {:?} viewport {:?}", t.content, t.viewport);
    assert!(
        t.content.y <= t.viewport.y + 1.0 && t.content.x <= t.viewport.x + 1.0,
        "the tall open fits: {:?} vs {:?}",
        t.content,
        t.viewport
    );
    assert!(t.vbars.is_empty() && t.hbars.is_empty(), "no bar when it fits: {:?} {:?}", t.vbars, t.hbars);
}

#[test]
fn v1089_synth_pick_long_path_scrolls_only_horizontally() {
    let mut app = picker_app_with_synth_dir(
        "v1089long",
        std::path::PathBuf::from("gate-scratch".repeat(10)).join("native-synths"),
    );
    let t = run(&mut app, "long", Some([40.0, 40.0, 560.0, 760.0]), 0, 0);
    assert!(
        t.content.x > t.viewport.x + 1.0 && t.content.y <= t.viewport.y + 1.0,
        "the long path overflows only horizontally: {:?} vs {:?}", t.content, t.viewport,
    );
    assert!(!t.hbars.is_empty() && t.vbars.is_empty(), "only a horizontal bar: {:?} {:?}", t.hbars, t.vbars);
}

/// ACCEPTANCE PIN 2 (the card's ask): at the 240x120 float floor every
/// control is reachable through the visible bars — the vertical sweep shows
/// each VNEEDLE inside the viewport at some scroll position, the two-axis
/// sweep lands the Rescan-scripts button (behind the h bar, the wide path
/// row), the folder block starts below the fold at rest (it NEEDS the scroll),
/// and the published extent covers the full natural content.
#[test]
fn v1074_synth_pick_floor_reaches_every_control() {
    // One app; every run opens the picker again, unscrolled.
    let mut app = picker_app("v1074floor");
    // A known last path, independent of OS and installed plugin directories.
    app.vst_dirs = vec!["last-folder".into()];
    let top = run(&mut app, "top", Some(FLOOR), 0, 0);
    eprintln!("v1074 floor: content {:?} viewport {:?} outer {:?}", top.content, top.viewport, top.outer);
    assert!(
        top.content.y > top.viewport.y + 1.0,
        "floor overflows vertically: {:?} vs {:?}",
        top.content,
        top.viewport
    );
    assert!(!top.vbars.is_empty(), "the overflowing floor paints a vertical bar");
    assert!(
        !shown(&top.texts, "Add folder\u{2026}"),
        "the folder block starts below the fold at the floor (proves it needs the scroll)"
    );
    let mut hit_v = [false; 3];
    for wheels in 0usize..=16 {
        let r = run(&mut app, "v", Some(FLOOR), wheels, 0);
        for (n, h) in VNEEDLES.iter().zip(hit_v.iter_mut()) {
            if shown(&r.texts, n) {
                *h = true;
            }
        }
    }
    for (n, h) in VNEEDLES.iter().zip(hit_v.iter()) {
        assert!(*h, "the control {n:?} never became visible across the floor vertical sweep");
    }
    // The path row's Rescan-scripts button sits at content x ~350-450, past
    // the 216 px floor viewport: the h bar is the ONLY way in.
    assert!(top.content.x > top.viewport.x + 1.0, "floor overflows horizontally: {:?} vs {:?}", top.content, top.viewport);
    assert!(!top.hbars.is_empty(), "the overflowing floor paints a horizontal bar");
    let mut hit_h = false;
    'h_sweep: for wv in 4usize..=14 {
        for wh in [0usize, 2, 4, 6, 8, 12] {
            let r = run(&mut app, "h", Some(FLOOR), wv, wh);
            if shown(&r.texts, "Rescan scripts") {
                hit_h = true;
                break 'h_sweep;
            }
        }
    }
    assert!(hit_h, "the Rescan-scripts button never became visible across the floor two-axis sweep");
    let d = run(&mut app, "def", None, 0, 0);
    let end = run(&mut app, "end", Some(FLOOR), 24, 0);
    assert!(
        end.content.y >= d.content.y - 2.0,
        "extent {:?} covers the full natural content {:?}",
        end.content,
        d.content
    );
    // The Add button is already covered by the sweep above. At the floor
    // the final path can be a full viewport below it.
    assert!(shown(&end.texts, "last-folder"), "wheel-to-end shows the last folder row");
}

fn fixture_instruments() -> impl Iterator<Item = usize> {
    0..40
}

const LAST_FOLDER: &str = "v1250-last-plugin-folder";
const SYNTH_SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

fn overflow_picker(tag: &str, rect: [f32; 4]) -> (App, egui::Context, egui::Rect) {
    let mut app = headless_app(tag);
    app.synth_registry.set_dir_for_layout_test("synths".into());
    app.vst_scanned = true;
    app.vst_dirs = vec![LAST_FOLDER.into()];
    app.vst_note.clear();
    app.vst_scan = fixture_instruments().map(|i| {
        let name = format!("Inst {i:02}");
        crate::vsthost::VstEntry {
            path: std::path::PathBuf::from(format!("mock-{i}.vst3")),
            kind: crate::vsthost::VstKind::V3,
            name,
            vendor: String::new(),
            instrument: true,
            plugin_id: None,
            error: None,
        }
    }).collect();
    app.synth_pick = Some(0);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let at = app.dyn_wins.iter().position(|d| d.kind == DynKind::Synths(0)).unwrap();
    app.dyn_wins[at].rect = rect;
    app.request_float_rect(4 + at, rect);
    let mut texts = Vec::new();
    for _ in 0..5 {
        texts = run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![]).0;
    }
    let w = app.dyn_wins[at].rect;
    assert!((w[2]-rect[2]).abs() < 2.0 && (w[3]-rect[3]).abs() < 2.0, "picker size: {w:?}");
    let outer = egui::Rect::from_min_size(egui::pos2(w[0], w[1]), egui::vec2(w[2], w[3]));
    let view = texts.iter().find(|(s, _, c)| {
        s == "Synthesizers (click binds to this track):" && outer.expand(1.0).contains_rect(*c)
    }).expect("picker caption anchors its viewport").2;
    (app, ctx, view)
}

fn vertical_chrome(rects: &[egui::Rect], view: egui::Rect) -> Vec<egui::Rect> {
    let band = view.expand2(egui::vec2(2.0 * crate::kit::SCROLLBAR_W, 1.0));
    rects.iter().copied().filter(|r| {
        band.contains_rect(*r) && r.left() >= view.right() - 2.0 * crate::kit::SCROLLBAR_W
            && r.width() > 0.0 && r.width() <= crate::kit::SCROLLBAR_W + 0.5
            && r.height() > r.width()
    }).collect()
}

fn assert_one_bar(app: &mut App, ctx: &egui::Context, view: egui::Rect) -> egui::Rect {
    let (_, idle) = run_frame(app, ctx, SYNTH_SCREEN, vec![egui::Event::PointerGone]);
    assert!(vertical_chrome(&idle, view).is_empty(), "idle vertical chrome must be hidden");
    // Sample over the list, not just over the outer thumb: both nested axes
    // reveal their thin tracks here if both own overflowing content.
    let p = view.left_top() + egui::vec2(view.width() * 0.5, view.height().min(70.0) * 0.5);
    run_frame(app, ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(p)]);
    let (_, thin) = run_frame(app, ctx, SYNTH_SCREEN, vec![]);
    let thin = vertical_chrome(&thin, view);
    assert_eq!(thin.len(), 2, "expected one track and one thumb: {thin:?}, viewport {view:?}");
    let edge = view.right_center() + egui::vec2(crate::kit::SCROLLBAR_W * 0.5, 0.0);
    run_frame(app, ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(edge)]);
    let (texts, hot) = run_frame(app, ctx, SYNTH_SCREEN, vec![]);
    let hot = vertical_chrome(&hot, view);
    assert_eq!(hot.len(), 2, "expanded track and thumb only: {hot:?}, viewport {view:?}");
    let bar = hot.iter().max_by(|a, b| a.height().total_cmp(&b.height())).unwrap();
    assert!((bar.width() - crate::kit::SCROLLBAR_W).abs() < 0.6, "revealed track uses the shared width: {bar:?}");
    assert!(texts.iter().any(|(s, g, c)| s.starts_with("[rust]  ") && c.contains(g.center())));
    for (text, galley, clip) in texts.iter().filter(|(_, _, c)| view.expand(1.0).contains_rect(*c)) {
        let overlap = bar.intersect(galley.intersect(*clip));
        assert!(!overlap.is_positive(), "track overlaps {text:?}: {bar:?} vs {galley:?} clipped to {clip:?}");
    }
    *bar
}

#[test]
fn v1250_synth_pick_one_vertical_bar_at_large_size() {
    let (mut app, ctx, view) = overflow_picker("v1250-tall", [40.0, 40.0, 560.0, 760.0]);
    assert_one_bar(&mut app, &ctx, view);
}

fn visible_rows(texts: &[G], view: egui::Rect, seen: &mut std::collections::BTreeSet<String>) {
    for (s, g, c) in texts {
        if view.expand(1.0).contains_rect(*c) && c.contains_rect(*g) {
            seen.insert(s.clone());
        }
    }
}

fn assert_rows_seen(seen: &std::collections::BTreeSet<String>, app: &App, gesture: &str) {
    for i in fixture_instruments() {
        let name = format!("[vst3]  Inst {i:02} — plugin instrument");
        assert!(seen.contains(&name), "{gesture} never exposed {name:?}");
    }
    assert!(seen.contains("[rust]  piano — default"), "{gesture} misses the default row");
    for stem in app.synth_registry.stems().iter().filter(|s| s.as_str() != "piano") {
        assert!(seen.contains(&format!("[rust]  {stem}")), "{gesture} misses {stem}");
    }
    assert!(seen.contains(LAST_FOLDER) && seen.contains("Add folder…"), "{gesture} misses the folder controls");
}

#[test]
fn v1250_synth_pick_floor_wheel_and_thumb_reach_all_rows() {
    let (mut app, ctx, view) = overflow_picker("v1250-floor", FLOOR);
    let bar = assert_one_bar(&mut app, &ctx, view);
    let start = view.center();
    let (initial, _) = run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(start)]);
    let mut seen = std::collections::BTreeSet::new();
    visible_rows(&initial, view, &mut seen);
    assert!(!seen.contains(LAST_FOLDER), "fixture must overflow at the floor");
    for _ in 0..180 {
        let (t, _) = run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -20.0),
            phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE,
        }]);
        visible_rows(&t, view, &mut seen);
        if seen.contains(LAST_FOLDER) { break; }
    }
    assert_rows_seen(&seen, &app, "wheel");

    let p = bar.center();
    run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(p)]);
    let (tail, rects) = run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![]);
    let thumb = vertical_chrome(&rects, view).into_iter().find(|r| {
        bar.expand(0.5).contains_rect(*r) && r.height() < bar.height() - 1.0
    }).expect("visible thumb at the bottom").center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    seen.clear();
    visible_rows(&tail, view, &mut seen);
    run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(thumb)]);
    run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![button(thumb, true)]);
    let mut end = thumb;
    // Walk the actual grab area at sub-point intervals: at the minimum
    // height, dragging one point can scroll several pixels of content.
    while end.y > bar.top() - 2.0 {
        end.y -= 0.5;
        let (t, _) = run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![egui::Event::PointerMoved(end)]);
        visible_rows(&t, view, &mut seen);
    }
    run_frame(&mut app, &ctx, SYNTH_SCREEN, vec![button(end, false)]);
    assert_rows_seen(&seen, &app, "thumb drag");
}

/// Completeness: the float and dock both use the shared kit wrapper once;
/// neither the instrument rows nor the folder block create a second owner.
#[test]
fn v1250_synth_pick_scroll_owner_completeness_audit() {
    let src = crate::ui::ui_src();
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let s = prod.find(concat!("fn synth_pick_", "scrolled(")).expect("wrapper");
    let e = prod.find(concat!("fn plugin_folders_", "block(")).expect("folder block");
    let end = prod[e..].find("\nfn grid_toolbar(").map(|n| e + n).expect("end of folder block");
    let active = |t: &str, n: &str| t.lines().filter(|l| !l.trim_start().starts_with("//") && l.contains(n)).count();
    let shared = concat!("kit::floating_", "scroll(");
    assert_eq!(active(&prod[s..e], shared), 1, "picker must have a single scroll owner");
    assert_eq!(active(&prod[e..end], shared), 0, "folder block must not own scroll");
    assert_eq!(active(&prod[s..end], concat!("egui::", "ScrollArea::")), 0, "use the shared kit");
    assert_eq!(
        prod.matches(concat!("synth_pick_", "scrolled(ui, app, ")).count(),
        2,
        "floating window + docked dyn_body both route through the wrapper"
    );
}