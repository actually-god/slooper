//! Asset rack acceptance through the real frame path. The 2026-12-22 UX
//! intake (item 6) supersedes v1073's solid outer + nested list chrome.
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
            egui::epaint::Shape::Rect(r) if r.fill.a() > 0 => rects.push(r.rect),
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

fn rack_rig(tag: &str, many_rows: bool) -> (App, egui::Context, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("slooper-v1073-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("drums").join("kicks")).unwrap();
    for f in ["a-very-long-sample-file-name-that-overflows-the-rack-row-width.wav", "snare.wav", "kick.wav"] {
        std::fs::write(dir.join("drums").join(f), b"x").unwrap();
    }
    std::fs::write(dir.join("drums").join("kicks").join("k1.wav"), b"x").unwrap();
    if many_rows {
        for i in 0..40 {
            std::fs::write(dir.join("drums").join(format!("sample-{i:02}.wav")), b"x").unwrap();
        }
    }
    let mut app = headless_app(tag);
    // Windows resolves the default projects folder through USERPROFILE,
    // not the HOME sandbox. Unrelated saves add rows below the samples.
    let projects = dir.join(".projects");
    std::fs::create_dir(&projects).unwrap();
    app.project_dir = projects.to_string_lossy().into_owned();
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
    (app, ctx, dir)
}

fn viewport(ctx: &egui::Context) -> (egui::Rect, egui::Vec2, egui::Vec2) {
    let (content, size) = ctx.data(|d| d.get_temp(egui::Id::new(RACK_SCROLL_EXTENT))).expect("rack extent");
    let (center, offset) = ctx.data(|d| d.get_temp(egui::Id::new((RACK_SCROLL_EXTENT, "probe")))).expect("rack scroll probe");
    (egui::Rect::from_center_size(center, size), content, offset)
}

fn tracks(rects: &[egui::Rect], view: egui::Rect, axis: usize) -> Vec<egui::Rect> {
    let cross = 1 - axis;
    rects.iter().copied().filter(|r| {
        (r.min[axis] - view.min[axis]).abs() <= 1.0
            && (r.max[axis] - view.max[axis]).abs() <= 1.0
            && r.min[cross] >= view.max[cross] - 0.5
            && r.max[cross] <= view.max[cross] + crate::kit::SCROLLBAR_W + 0.5
            && (0.0..=crate::kit::SCROLLBAR_W + 0.5).contains(&r.size()[cross])
    }).collect()
}

#[test]
fn v1073_rack_default_fits_min_overflows() {
    let (mut app, ctx, dir) = rack_rig("v1236-fit", false);
    let sz = egui::vec2(1440.0, 853.0);
    for _ in 0..5 { run_frame(&mut app, &ctx, sz, vec![]); }
    let view = viewport(&ctx).0;
    let (_, rects) = run_frame(&mut app, &ctx, sz, vec![egui::Event::PointerMoved(view.right_center() - egui::vec2(2.0, 0.0))]);
    let (view, content, _) = viewport(&ctx);
    assert!(content.y <= view.height() + 1.0, "small rack fits: {content:?} vs {view:?}");
    assert!(tracks(&rects, view, 1).is_empty(), "no scrollbar on a fitting axis even on hover");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn v1244_rack_scrollbar_reveals_once_without_covering_rows() {
    let (mut app, ctx, dir) = rack_rig("v1244-overflow", true);
    assert_eq!(
        app.projects_dir(),
        dir.join(".projects"),
        "rack scroll geometry must not depend on saved projects in the user profile",
    );
    let sz = egui::vec2(560.0, 380.0);
    for _ in 0..5 { run_frame(&mut app, &ctx, sz, vec![]); }
    let (_, dormant) = run_frame(&mut app, &ctx, sz, vec![egui::Event::PointerGone]);
    let (view, content, start) = viewport(&ctx);
    assert!(content.y > view.height() + 100.0, "fixture must contain a long list");
    assert!(tracks(&dormant, view, 1).is_empty(), "idle bar must not paint");

    let edge = view.right_center() + egui::vec2(crate::kit::SCROLLBAR_W * 0.5, 0.0);
    run_frame(&mut app, &ctx, sz, vec![egui::Event::PointerMoved(edge)]);
    let (text, rects) = run_frame(&mut app, &ctx, sz, vec![]);
    let bars = tracks(&rects, view, 1);
    assert_eq!(bars.len(), 1, "overflowing rack paints one vertical track: {bars:?}");
    let bar = bars[0];
    assert!((bar.width() - crate::kit::SCROLLBAR_W).abs() <= 0.5, "hovered track: {bar:?}");
    assert!(tracks(&rects, view, 0).is_empty(), "the rack fixture must not grow a needless horizontal track");
    let rows: Vec<_> = text.iter().filter(|(s, _, _)| s.starts_with("sample-")).collect();
    assert!(!rows.is_empty(), "fixture must paint list text");
    for (_, galley, clip) in rows {
        assert!(!galley.intersect(*clip).intersects(bar), "revealed track covers a row: {galley:?} {clip:?} {bar:?}");
    }

    let thumb = rects.iter().find(|r| {
        bar.expand(0.5).contains_rect(**r) && r.height() < bar.height() - 1.0
            && (r.width() - bar.width()).abs() <= 0.5
    }).expect("visible scrollbar thumb").center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    run_frame(&mut app, &ctx, sz, vec![egui::Event::PointerMoved(thumb)]);
    run_frame(&mut app, &ctx, sz, vec![button(thumb, true)]);
    let end = egui::pos2(thumb.x, bar.bottom() + 24.0);
    run_frame(&mut app, &ctx, sz, vec![egui::Event::PointerMoved(end)]);
    run_frame(&mut app, &ctx, sz, vec![button(end, false)]);
    let (_, _, dragged) = viewport(&ctx);
    assert!(dragged.y > start.y + 100.0 && (dragged.y - (content.y - view.height())).abs() <= 2.0,
        "thumb drag must reach the end: {start:?} → {dragged:?}");
    let (text, _) = run_frame(&mut app, &ctx, sz, vec![]);
    let anchor = text.iter().find(|(s, g, c)| s == "sample-39" && c.contains_rect(*g))
        .unwrap_or_else(|| panic!("tail list row reached by drag: viewport {:?}, projects {:?}, paint {text:?}", viewport(&ctx), app.projects_dir()))
        .1.center();
    run_frame(&mut app, &ctx, sz, wheel(anchor, egui::vec2(0.0, 80.0)));
    for _ in 0..20 { run_frame(&mut app, &ctx, sz, vec![]); }
    let (_, _, wheeled) = viewport(&ctx);
    assert!(wheeled.y < dragged.y - 100.0, "wheel over a list row must move the same viewport");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn v1236_scrollbar_completeness_audit() {
    let ui = include_str!("../ui.rs").split("\nmod tests").next().unwrap();
    let kit = include_str!("../kit.rs");
    let graph = include_str!("igraph_view.rs");
    let fx = include_str!("../fxgui.rs").split("\nmod tests").next().unwrap();
    let active = |s: &str, needle: &str| {
        s.lines().filter(|l| !l.trim_start().starts_with("//") && l.contains(needle)).count()
    };
    for src in [ui, kit, graph, fx] {
        assert_eq!(active(src, concat!("ScrollStyle::", "solid(")), 0, "old solid chrome reintroduced");
    }
    assert_eq!(active(ui, concat!("egui::ScrollArea::", "vertical()")), 1, "only the main arranger reference uses the raw style");
    assert_eq!(active(ui, concat!("egui::", "ScrollArea::")), 1, "subwindow areas must use the kit");
    for src in [graph, fx] {
        assert_eq!(active(src, concat!("egui::", "ScrollArea::")), 0);
        assert!(active(src, concat!("kit::floating_", "scroll(")) > 0);
    }
    let rack = ui.split_once(concat!("fn rack_win_", "scrolled(")).unwrap().1
        .split_once("fn rack_project_row(").unwrap().0;
    assert_eq!(active(rack, concat!("kit::floating_", "scroll(")), 1, "there is only one rack scrollbar owner");
    assert_eq!(active(ui, concat!("kit::paint_floating_", "scrollbar(")), 4, "mixer, arranger and both roll axes share the manual painter");
}
