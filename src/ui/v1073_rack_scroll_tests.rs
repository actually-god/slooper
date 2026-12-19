//! v1073 (card t_fb491afb, UI sweep panels-scroll-c): the ASSET RACK body rides
//! the ONE shared `kit::solid_scroll` (law 6, the v1071 chain idiom). Pins
//! drive the real docked/floating rack through ui_root: the default open fits
//! (NO bar paints; the published extent covers the content); at the minimum
//! window (560x380) the body overflows, a bar paints, the extent covers the
//! full natural content and wheel-to-end brings the LAST control (the
//! LAST body row) reaches the viewport bottom.
use super::tests::{headless_app, test_time};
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
}

/// Open the rack with a few folders, at screen `sz`; wheel `wheel_v` frames.
fn run(tag: &str, sz: egui::Vec2, wheel_v: usize) -> Run {
    let dir = std::env::temp_dir().join(format!("slooper-v1073-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("drums").join("kicks")).unwrap();
    for f in ["a-very-long-sample-file-name-that-overflows-the-rack-row-width.wav", "snare.wav", "kick.wav"] {
        std::fs::write(dir.join("drums").join(f), b"x").unwrap();
    }
    std::fs::write(dir.join("drums").join("kicks").join("k1.wav"), b"x").unwrap();
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.rack.clear();
    let mut f = RackFolder::new(dir.to_string_lossy().into_owned());
    f.rescan();
    app.rack.push(f);
    app.rack_files_gen = app.rack_files_gen.wrapping_add(1);
    let pa = crate::assets::Asset::audio(
        app.assets.len() as u32,
        "project-take".into(),
        std::path::PathBuf::from("/nonexistent/proj-take.wav"),
        Arc::from(vec![0.0f32; 16]),
        true,
    );
    app.assets.push(pa.mark_project());
    app.show_rack = true;
    let mut last = (Vec::new(), Vec::new());
    for _ in 0..5 {
        last = run_frame(&mut app, &ctx, sz, vec![]);
    }
    let r = app.dock_rects[0];
    let r = if r[2] > 8.0 { r } else { app.side_wins.rack };
    let outer = egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]));
    let anchor = last
        .0
        .iter()
        .find(|(t, _, c)| t == "+ folder" && outer.expand(1.0).contains_rect(*c))
        .map(|(_, g, c)| g.center().clamp(c.min, c.max))
        .expect("rack header galley painted");
    // OUTER bar (wheel over the header, outside the nested lists).
    for _ in 0..wheel_v {
        run_frame(&mut app, &ctx, sz, wheel(anchor, egui::vec2(0.0, -60.0)));
    }
    last = run_frame(&mut app, &ctx, sz, vec![]);
    let (content, viewport): (egui::Vec2, egui::Vec2) = ctx
        .data(|d| d.get_temp(egui::Id::new(RACK_SCROLL_EXTENT)))
        .expect("rack scroll extent published");
    let region = outer.expand(4.0);
    let vbars = last
        .1
        .iter()
        .copied()
        .filter(|b| b.height() >= viewport.y - 2.0 && b.width() <= 12.0 && region.contains_rect(*b))
        .collect();
    let hbars = last
        .1
        .iter()
        .copied()
        .filter(|b| b.width() >= viewport.x - 2.0 && b.height() <= 12.0 && region.contains_rect(*b))
        .collect();
    let texts = last.0.into_iter().filter(|(_, _, c)| outer.expand(1.0).contains_rect(*c)).collect();
    let _ = std::fs::remove_dir_all(&dir);
    Run { content, viewport, vbars, hbars, texts }
}


/// ACCEPTANCE PIN 1: default open fits (no bar); the minimum window overflows,
/// paints a vertical bar, and the extent covers the full natural content.
#[test]
fn v1073_rack_default_fits_min_overflows() {
    let d = run("v1073def", egui::vec2(1440.0, 853.0), 0);
    eprintln!("v1073 default: content {:?} viewport {:?}", d.content, d.viewport);
    assert!(d.content.y <= d.viewport.y + 1.0, "default fits: {:?} vs {:?}", d.content, d.viewport);
    assert!(d.vbars.is_empty() && d.hbars.is_empty(), "no bar when it fits: {:?} {:?}", d.vbars, d.hbars);
    let m = run("v1073min", egui::vec2(560.0, 380.0), 0);
    eprintln!("v1073 min: content {:?} viewport {:?} vbars {:?}", m.content, m.viewport, m.vbars);
    assert!(m.content.y > m.viewport.y + 1.0, "min overflows: {:?} vs {:?}", m.content, m.viewport);
    assert!(!m.vbars.is_empty(), "the overflowing rack paints a vertical bar");
    assert!(
        m.content.y >= RACK_FOLDER_MIN_H + 60.0,
        "extent {:?} covers the folder-list floor + header/pinned/toolbar",
        m.content
    );
}

/// ACCEPTANCE PIN 2: at the minimum window, wheel-to-end on the OUTER bar
/// shifts the whole body up by exactly the overflow (content - viewport): the
/// LAST row of the body (the folder list's bottom edge) reaches the viewport
/// bottom, so nothing stays permanently clipped below the fold.
#[test]
fn v1073_rack_min_reaches_bottom() {
    let sz = egui::vec2(560.0, 380.0);
    let top = run("v1073top", sz, 0);
    let end = run("v1073end", sz, 40);
    let y = |r: &Run, n: &str| r.texts.iter().find(|(s, _, _)| s == n).map(|(_, g, _)| g.min.y);
    let (t, e) = (y(&top, "kick").expect("kick at top"), y(&end, "kick").expect("kick at end"));
    let overflow = top.content.y - top.viewport.y;
    eprintln!("v1073 shift {} overflow {overflow}", t - e);
    assert!(overflow > 1.0, "the minimum overflows: {overflow}");
    assert!(
        ((t - e) - overflow).abs() <= 1.5,
        "wheel-to-end shifts the body by the full overflow: shift {} vs {overflow}",
        t - e
    );
}

/// SOURCE pin (law 6, no twin): the dispatch routes the rack through the
/// wrapper and the wrapper rides `kit::solid_scroll`.
#[test]
fn v1073_rack_rides_shared_solid_scroll() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let s = prod.find(concat!("fn rack_win_", "scrolled(")).expect("wrapper");
    let e = prod.find(concat!("fn rack_", "body(")).expect("body");
    assert!(s < e);
    let wrap = &prod[s..e];
    let active = |t: &str, n: &str| t.lines().any(|l| !l.trim_start().starts_with("//") && l.contains(n));
    assert!(active(wrap, "crate::kit::solid_scroll("), "wrapper rides the shared helper");
    assert!(!active(wrap, "egui::ScrollArea::"), "no twin ScrollArea in the wrapper");
    assert_eq!(
        prod.matches(concat!("0 => rack_win_", "scrolled(ui, app)")).count(),
        1,
        "the window_body dispatch routes the rack through the wrapper"
    );
}
