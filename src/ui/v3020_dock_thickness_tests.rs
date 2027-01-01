//! v3020: a dock edge keeps its thickness when a window is docked into it.
use super::tests::{frame, headless_app, moved};
use super::*;
use egui::{pos2, vec2, Pos2};

const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;

fn press(p: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos: p, button: PRIMARY, pressed, modifiers: egui::Modifiers::NONE }
}

fn settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
}

/// Press, move in steps and release, like a mouse.
fn drag(app: &mut App, ctx: &egui::Context, from: Pos2, to: Pos2) {
    frame(app, ctx, vec![moved(from)]);
    frame(app, ctx, vec![moved(from), press(from, true)]);
    for k in 1..=8 {
        frame(app, ctx, vec![moved(from + (to - from) * (k as f32 / 8.0))]);
    }
    frame(app, ctx, vec![moved(to)]);
    frame(app, ctx, vec![press(to, false)]);
    settle(app, ctx);
}

/// Only the rack is open, docked on `edge` at `thick`; the mixer floats and is
/// much larger than that edge.
fn rig(tag: &str, edge: i16, thick: f32) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.drain_events();
    app.show_rack = true;
    app.show_mixer = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_master = false;
    app.side_wins.dock = [[1, edge, 0], [0, 2, 1], [0, 2, 0], [0, 1, 0]];
    app.side_wins.rack = [0.0; 4];
    win_rect_mut(&mut app, 0)[if edge >= 2 { 3 } else { 2 }] = thick;
    let ctx = egui::Context::default();
    settle(&mut app, &ctx);
    app.side_wins.mixer = [330.0, 190.0, 860.0, 560.0];
    app.show_mixer = true;
    settle(&mut app, &ctx);
    (app, ctx)
}

/// Where the arrangement starts next to `edge`: it moves with the thickness.
fn seam(app: &App, edge: i16) -> f32 {
    match edge {
        0 => app.grid_vis.left(),
        1 => app.grid_vis.right(),
        2 => app.grid_vis.bottom(),
        _ => app.grid_vis.top(),
    }
}

fn same(app: &App, edge: i16, want: f32, what: &str) {
    let got = seam(app, edge);
    assert!((got - want).abs() <= 1.0, "edge {edge}, {what}: the dock changed size, seam {want} -> {got}");
}

fn mixer_title(app: &App) -> Pos2 {
    let r = win_rect(app, 3);
    pos2(r[0] + 120.0, r[1] + 12.0)
}

fn click_tab(app: &mut App, ctx: &egui::Context, idx: usize) {
    let q = app.tab_rects.iter().find(|(m, _)| *m == idx).expect("tab painted").1;
    let p = pos2(q[0] + q[2] * 0.5, q[1] + q[3] * 0.5);
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![press(p, true)]);
    frame(app, ctx, vec![press(p, false)]);
    settle(app, ctx);
    assert!(get_tab_act(app, idx), "the click shows window {idx}");
}

/// A drop point on `edge` that makes a slot of its own next to the rack.
fn beside_point(edge: i16) -> Pos2 {
    match edge {
        0 => pos2(6.0, 700.0),
        1 => pos2(1434.0, 700.0),
        2 => pos2(1100.0, 847.0),
        _ => pos2(1100.0, 106.0), // below the rack's header, inside the band
    }
}

fn drop_beside(edge: i16) {
    let (mut app, ctx) = rig("v3020beside", edge, 220.0);
    let before = seam(&app, edge);
    let vp = egui::Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0));
    let to = beside_point(edge);
    assert_eq!(snap_zone(vp, to), Some(edge), "the drop point is in the edge's band");
    let ghost = dock_slot_rect(&app, 3, edge, to, vp);
    let from = mixer_title(&app);
    drag(&mut app, &ctx, from, to);
    assert!(is_docked(&app, 3) && dock_edge(&app, 3) == edge, "the mixer landed on edge {edge}");
    assert_ne!(dock_order(&app, 3), dock_order(&app, 0), "in a slot of its own");
    same(&app, edge, before, "window dropped beside");
    let thick = if edge >= 2 { ghost.height() } else { ghost.width() };
    assert!((thick - 220.0).abs() <= 1.0, "edge {edge}: the ghost shows the real thickness, got {thick}");
    // Leaving again must not resize it either.
    float_out(&mut app, 3);
    settle(&mut app, &ctx);
    same(&app, edge, before, "window taken out");
}

#[test]
fn v3020_drop_beside_keeps_every_edges_thickness() {
    for edge in 0..4 {
        drop_beside(edge);
    }
}

fn drop_as_tab(edge: i16) {
    let (mut app, ctx) = rig("v3020tab", edge, 220.0);
    let before = seam(&app, edge);
    // An old, larger size on record for this very spot must not win.
    win_rect_mut(&mut app, 3)[2..].copy_from_slice(&[860.0, 560.0]);
    dock_hist_commit(&mut app, 3, dock_ctx_landing(edge, 0, true));
    let h = app.dock_rects[0];
    let from = mixer_title(&app);
    drag(&mut app, &ctx, from, pos2(h[0] + 60.0, h[1] + 8.0));
    assert_eq!(tab_group(&app, 0), vec![0, 3], "one tab group on edge {edge}");
    same(&app, edge, before, "window dropped as a tab");
    for idx in [0, 3, 0] {
        click_tab(&mut app, &ctx, idx);
        same(&app, edge, before, "tab switched");
    }
}

#[test]
fn v3020_tab_drop_and_tab_switch_keep_every_edges_thickness() {
    for edge in 0..4 {
        drop_as_tab(edge);
    }
}

fn first_dock_then_divider(edge: i16) {
    let (mut app, ctx) = rig("v3020first", edge, 220.0);
    let (ci, dir) = match edge {
        0 => (2, vec2(1.0, 0.0)),
        1 => (2, vec2(-1.0, 0.0)),
        2 => (3, vec2(0.0, -1.0)),
        _ => (3, vec2(0.0, 1.0)),
    };
    let s0 = seam(&app, edge);
    // An emptied edge opens at the newcomer's saved size, or the default.
    app.show_mixer = false;
    for (saved, want) in [(300.0, 300.0), (0.0, strip_def(0, edge))] {
        float_out(&mut app, 0);
        settle(&mut app, &ctx);
        app.dock_hist = Default::default();
        app.side_wins.dock[0] = [1, edge, 0];
        win_rect_mut(&mut app, 0)[ci] = saved;
        settle(&mut app, &ctx);
        let room = if edge >= 2 { 853.0 - TOPBAR_H - crate::kit::ARRANGE_DOCK_RESERVE.y } else { 1200.0 };
        let want = f32::min(want, room);
        let grew = (seam(&app, edge) - s0) * (dir.x + dir.y);
        assert!((grew - (want - 220.0)).abs() <= 2.0, "edge {edge}: first dock at {want}, grew {grew}");
    }
    // The divider of a shared edge still resizes it, and both windows keep
    // the new size.
    win_rect_mut(&mut app, 0)[ci] = 220.0;
    float_out(&mut app, 0);
    settle(&mut app, &ctx);
    app.side_wins.dock[0] = [1, edge, 0];
    win_rect_mut(&mut app, 0)[ci] = 220.0;
    settle(&mut app, &ctx);
    app.show_mixer = true;
    app.side_wins.dock[3] = [1, edge, 1];
    settle(&mut app, &ctx);
    same(&app, edge, s0, "second window opened");
    let bar = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("topbar")).unwrap().outer_rect;
    let grip = match edge {
        0 => pos2(219.0, 400.0),
        1 => pos2(1221.0, 400.0),
        2 => pos2(500.0, 634.0),
        _ => pos2(500.0, bar.bottom() + 219.0),
    };
    drag(&mut app, &ctx, grip, grip + dir * 90.0);
    let grew = (seam(&app, edge) - s0) * (dir.x + dir.y);
    assert!((grew - 90.0).abs() <= 6.0, "edge {edge}: the divider resizes, grew {grew}");
    for i in [0, 3] {
        let rec = win_rect(&app, i)[ci];
        assert!((rec - 220.0 - grew).abs() <= 2.0, "edge {edge}: window {i} remembers it, got {rec}");
    }
    settle(&mut app, &ctx);
    same(&app, edge, s0 + grew * (dir.x + dir.y), "after the release");
}

#[test]
fn v3020_first_dock_uses_its_size_and_the_divider_still_resizes() {
    for edge in 0..4 {
        first_dock_then_divider(edge);
    }
}

#[test]
fn v3020_overflowing_tabs_scroll_instead_of_widening_the_dock() {
    let (mut app, ctx) = rig("v3020tabs", 0, 220.0);
    let before = seam(&app, 0);
    app.show_binds = true;
    app.show_midi = true;
    app.show_master = true;
    settle(&mut app, &ctx);
    for i in (1..win_count(&app)).filter(|i| win_visible(&app, *i)).collect::<Vec<_>>() {
        dock_tab_into(&mut app, i, 0);
        settle(&mut app, &ctx);
        same(&app, 0, before, "one more tab");
    }
    let group = tab_group(&app, 0);
    assert!(group.len() >= 5, "five tabs: {group:?}");
    let shown = |app: &App| app.tab_rects.iter().map(|(m, _)| *m).collect::<Vec<_>>();
    assert!(shown(&app).len() < group.len(), "220 px cannot show every tab: {:?}", shown(&app));
    for &i in &group {
        set_group_active(&mut app, i);
        settle(&mut app, &ctx);
        settle(&mut app, &ctx);
        assert!(shown(&app).contains(&i), "the shown window's tab is in view: {i} of {:?}", shown(&app));
        same(&app, 0, before, "another tab shown");
        let edge = app.dock_rects[i][0] + app.dock_rects[i][2];
        let buttons = app.head_btn_rects.iter().find(|(m, _)| *m == i).unwrap().1;
        for (m, q) in &app.tab_rects {
            assert!(q[0] + q[2] <= buttons.left() + 1.0 && q[0] + q[2] <= edge, "tab {m} stays clear of the buttons");
        }
    }
    // The wheel reaches the first tab again.
    let q = app.tab_rects[0].1;
    let at = pos2(q[0] + 8.0, q[1] + 6.0);
    for _ in 0..40 {
        frame(&mut app, &ctx, vec![
            moved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(80.0, 0.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    assert!(shown(&app).contains(&0), "scrolled back to the first tab: {:?}", shown(&app));
}

#[test]
fn v3020_master_out_scrolls_in_a_narrow_dock() {
    let (mut app, ctx) = rig("v3020master", 0, 150.0);
    let before = seam(&app, 0);
    app.show_master = true;
    settle(&mut app, &ctx);
    let m = (4..win_count(&app)).find(|&i| win_title(&app, i) == "MASTER OUT").unwrap();
    dock_tab_into(&mut app, m, 0);
    settle(&mut app, &ctx);
    same(&app, 0, before, "MASTER OUT shown");
    let fader = app.mix_geom.master_fader;
    let r = app.dock_rects[m];
    let at = pos2(r[0] + r[2] * 0.5, r[1] + 60.0);
    for _ in 0..40 {
        frame(&mut app, &ctx, vec![
            moved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(-80.0, 0.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    let now = app.mix_geom.master_fader;
    assert!(now.left() < fader.left() - 20.0, "the body scrolls sideways: {fader:?} -> {now:?}");
    same(&app, 0, before, "MASTER OUT scrolled");
}

#[test]
fn v3020_collapse_and_expand_return_to_the_same_thickness() {
    for edge in [2, 3] {
        let (mut app, ctx) = rig("v3020collapse", edge, 220.0);
        let before = seam(&app, edge);
        app.dock_collapsed[0] = true;
        settle(&mut app, &ctx);
        let shut = (seam(&app, edge) - before).abs();
        assert!(shut > 150.0, "edge {edge}: a collapsed dock is only its header, freed {shut}");
        app.dock_collapsed[0] = false;
        settle(&mut app, &ctx);
        same(&app, edge, before, "expanded again");
    }
}

/// The wheel takes the sampler's body to the end of both axes, and the edge's
/// own axis has something to scroll.
fn scrolls_to_the_end(app: &mut App, ctx: &egui::Context, edge: i16, what: &str) {
    let key = SYNTH_SCROLL_EXTENT;
    let read = |ctx: &egui::Context| -> ((egui::Vec2, egui::Vec2), (Pos2, egui::Vec2)) {
        ctx.data(|d| (d.get_temp(egui::Id::new(key)).unwrap(), d.get_temp(egui::Id::new((key, "probe"))).unwrap()))
    };
    let ((content, view), (center, _)) = read(ctx);
    let axis = usize::from(edge >= 2);
    assert!(content[axis] > view[axis] + 20.0, "edge {edge}, {what}: too big for the dock, {content:?} in {view:?}");
    assert!(view[axis] <= 220.0, "edge {edge}, {what}: the viewport is inside the dock, {view:?}");
    for dir in [1.0, -1.0] {
        for _ in 0..60 {
            frame(app, ctx, vec![
                moved(center),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(120.0, 120.0) * dir,
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let ((content, view), (_, offset)) = read(ctx);
        for a in 0..2 {
            let end = if dir > 0.0 { 0.0 } else { (content[a] - view[a]).max(0.0) };
            assert!((offset[a] - end).abs() <= 1.0, "edge {edge}, {what}, axis {a}: at {offset:?}, end {end}");
        }
    }
}

/// The sampler, much larger than the dock, dropped next to the rack or onto
/// its header.
fn oversized_content(edge: i16, tab: bool) {
    let (mut app, ctx) = rig("v3020content", edge, 220.0);
    app.show_mixer = false;
    app.set_track_synth_stem(0, "sampler");
    assert!(app.track_synth_inst[0].is_some(), "sampler bound");
    settle(&mut app, &ctx);
    app.open_synth_window(0);
    settle(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("sampler window");
    app.dyn_wins[idx - 4].dock = [0, 1, 0];
    *win_rect_mut(&mut app, idx) = [330.0, 190.0, 860.0, 560.0];
    app.request_float_rect(idx, [330.0, 190.0, 860.0, 560.0]);
    settle(&mut app, &ctx);
    let before = seam(&app, edge);
    let r = win_rect(&app, idx);
    assert!(r[2] > 600.0 && r[3] > 400.0, "much larger than the dock: {r:?}");
    let head = app.dock_rects[0];
    let to = if tab { pos2(head[0] + 60.0, head[1] + 8.0) } else { beside_point(edge) };
    drag(&mut app, &ctx, pos2(r[0] + 120.0, r[1] + 12.0), to);
    assert!(is_docked(&app, idx) && dock_edge(&app, idx) == edge, "landed on edge {edge}");
    assert_eq!(is_tabbed(&app, idx), tab);
    same(&app, edge, before, "sampler dropped");
    scrolls_to_the_end(&mut app, &ctx, edge, if tab { "as a tab" } else { "beside" });
    same(&app, edge, before, "sampler scrolled");
    if tab {
        for shown in [0, idx] {
            click_tab(&mut app, &ctx, shown);
            same(&app, edge, before, "tab switched");
        }
        scrolls_to_the_end(&mut app, &ctx, edge, "after switching tabs");
        same(&app, edge, before, "scrolled after switching tabs");
    }
}

#[test]
fn v3020_oversized_content_dropped_beside_scrolls_on_every_edge() {
    for edge in 0..4 {
        oversized_content(edge, false);
    }
}

#[test]
fn v3020_oversized_content_in_a_tab_scrolls_on_every_edge() {
    for edge in 0..4 {
        oversized_content(edge, true);
    }
}

/// MASTER OUT registers only after the first frame's docks are drawn. Its edge
/// still opens at the final size instead of jumping one frame later.
#[test]
fn v3020_docks_open_at_their_final_size_on_the_first_frame() {
    let mut app = headless_app("v3020boot");
    let ctx = egui::Context::default();
    app.show_rack = false;
    frame(&mut app, &ctx, vec![]);
    assert!(app.show_master && is_docked(&app, 3), "stock layout: mixer and MASTER OUT on the right");
    let first = app.grid_vis;
    settle(&mut app, &ctx);
    assert_eq!(app.grid_vis, first, "the arrangement moved after the first frame");
}
