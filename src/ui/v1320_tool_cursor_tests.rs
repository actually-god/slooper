// v1320 (card t_59548fe7): each selected tool has its own pointer bitmap.
// Pins read what the frame hands the window system: icon + cursor image.

use crate::kit::ToolCursor;

const V1320_TOOLS: [ToolCursor; 6] = [
    ToolCursor::ArrangerPaint, ToolCursor::RollPaint, ToolCursor::VelCurve,
    ToolCursor::RollSelect, ToolCursor::RollErase, ToolCursor::PitchCurve,
];

/// `Some(tool)` when the frame asked for that tool's bitmap, plus the stock
/// icon (the fallback, and what every non-tool surface shows alone).
fn v1320_cursor(
    app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>,
) -> (egui::CursorIcon, Option<ToolCursor>) {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let tool = out.platform_output.cursor_image.as_ref().map(|image| {
        V1320_TOOLS
            .into_iter()
            .find(|t| t.image() == *image)
            .expect("a registry bitmap")
    });
    (out.platform_output.cursor_icon, tool)
}

fn v1320_hover(app: &mut App, ctx: &egui::Context, p: egui::Pos2) -> (egui::CursorIcon, Option<ToolCursor>) {
    v1320_cursor(app, ctx, vec![moved(p)]);
    v1320_cursor(app, ctx, vec![])
}

fn v1320_esc(app: &mut App, ctx: &egui::Context) {
    frame_keys(app, ctx, vec![key_ev(egui::Key::Escape, Default::default())]);
    frame_keys(app, ctx, vec![key_up(egui::Key::Escape, Default::default())]);
}

/// Roll canvas rig: (canvas, a note-grid point, a velocity-lane point).
fn v1320_roll(tag: &str) -> (App, egui::Context, egui::Pos2, egui::Pos2) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    let (c, gx0) = v386_rig(&mut app, &ctx);
    let grid = egui::pos2(gx0 + 90.0, v386_row_y(c, 60));
    // No legacy glide strip in this rig, so the velocity lane ends at the floor.
    let vel = egui::pos2(gx0 + 90.0, c.max.y - 10.0 - app.vel_lane_h * 0.5);
    (app, ctx, grid, vel)
}

fn v1320_click_roll_icon(app: &mut App, ctx: &egui::Context, label: &str) {
    let (icon, ..) = v1120_roll_icon(app, ctx, label).expect("roll toolbar icon");
    click_pt(app, ctx, icon.center());
}

#[test]
fn v1320_bitmaps_are_distinct_and_hot_on_their_ink() {
    let all = V1320_TOOLS;
    for (i, tool) in all.iter().enumerate() {
        let image = tool.image();
        assert_eq!(image.rgba.len(), image.size[0] as usize * image.size[1] as usize * 4);
        let [x, y] = image.hotspot;
        let at = (y as usize * image.size[0] as usize + x as usize) * 4;
        assert!(image.rgba[at + 3] > 200, "{tool:?}: hotspot sits on the drawing");
        assert!(std::sync::Arc::ptr_eq(&image.rgba, &tool.image().rgba), "{tool:?}: built once");
        for other in &all[i + 1..] {
            assert_ne!(image.rgba, other.image().rgba, "{tool:?} vs {other:?}");
        }
    }
}

#[test]
fn v1320_arranger_paint_cursor_over_lanes_until_turned_off() {
    let (mut app, ctx, ..) = v1252_app("v1320-arr");
    let at = v1252_at(&app, 0, 1.0);
    let plain = v1320_hover(&mut app, &ctx, at);
    assert_eq!(plain.1, None, "no tool, no bitmap");

    v1252_click_icon(&mut app, &ctx);
    assert_eq!(v1320_hover(&mut app, &ctx, at), (ROLL_PAINT_CURSOR, Some(ToolCursor::ArrangerPaint)));
    // The toolbar itself keeps its own pointer.
    let icon = toolbar_icon_probe(&mut app, &ctx, 1440.0, "Paint").unwrap().rect;
    assert_eq!(v1320_hover(&mut app, &ctx, icon.center()).1, None);
    v1320_hover(&mut app, &ctx, at);
    v1320_esc(&mut app, &ctx);
    assert!(!app.asset_paint);
    assert_eq!(v1320_hover(&mut app, &ctx, at), plain, "Esc restores");

    v1252_click_icon(&mut app, &ctx);
    v1252_click_icon(&mut app, &ctx);
    assert_eq!(v1320_hover(&mut app, &ctx, at), plain, "the icon restores");

    // Holding Shift is the same tool (v1310).
    v1320_cursor(&mut app, &ctx, vec![v386_shift(true)]);
    assert_eq!(v1320_hover(&mut app, &ctx, at).1, Some(ToolCursor::ArrangerPaint));
    v1320_cursor(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(v1320_hover(&mut app, &ctx, at), plain);
}

#[test]
fn v1320_arranger_paint_yields_to_floating_window_and_separator() {
    let (mut app, ctx, ..) = v1252_app("v1320-arr-over");
    v1252_click_icon(&mut app, &ctx);
    let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, 0)).unwrap().1;
    let sep = egui::pos2(v1252_at(&app, 0, 1.0).x, lane.max.y + 1.0);
    let (icon, tool) = v1320_hover(&mut app, &ctx, sep);
    assert_eq!((icon, tool), (egui::CursorIcon::ResizeVertical, None), "resize bar at {sep:?}");

    let at = v1252_at(&app, 0, 1.0);
    assert_eq!(v1320_hover(&mut app, &ctx, at).1, Some(ToolCursor::ArrangerPaint));
    app.show_export = true;
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let grid = app.grid_vis;
    let win = ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Middle)
            .filter_map(|l| m.area_rect(l.id))
            .find(|r| grid.contains(r.center()))
    });
    let win = win.expect("a floating window over the grid");
    let (_, tool) = v1320_hover(&mut app, &ctx, win.center());
    assert_eq!(tool, None, "a floating window keeps its own pointer");
}

#[test]
fn v1320_roll_paint_cursor_until_turned_off() {
    let (mut app, ctx, grid, vel) = v1320_roll("v1320-pencil");
    let plain = v1320_hover(&mut app, &ctx, grid);
    assert_eq!(plain, (egui::CursorIcon::Crosshair, None));

    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    assert_eq!(v1320_hover(&mut app, &ctx, grid), (ROLL_PAINT_CURSOR, Some(ToolCursor::RollPaint)));
    assert_eq!(v1320_hover(&mut app, &ctx, vel).1, None, "paint does not act on the velocity lane");
    v1320_hover(&mut app, &ctx, grid);
    v1320_esc(&mut app, &ctx);
    assert_eq!(app.piano_roll.as_ref().unwrap().tool, Some(RollTool::Draw), "Esc: {}", app.status);
    assert_eq!(app.status, "Paint notes off");
    assert_eq!(v1320_hover(&mut app, &ctx, grid), plain, "Esc restores");

    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    assert_eq!(v1320_hover(&mut app, &ctx, grid), plain, "the icon restores");

    v1320_cursor(&mut app, &ctx, vec![v386_shift(true)]);
    assert_eq!(v1320_hover(&mut app, &ctx, grid).1, Some(ToolCursor::RollPaint));
    v1320_cursor(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(v1320_hover(&mut app, &ctx, grid), plain);
}

#[test]
fn v1320_vel_curve_cursor_until_turned_off() {
    let (mut app, ctx, grid, vel) = v1320_roll("v1320-curve");
    let plain = v1320_hover(&mut app, &ctx, vel);
    assert_eq!(plain.1, None);

    v1320_click_roll_icon(&mut app, &ctx, "Velocity curve");
    let armed = (egui::CursorIcon::Crosshair, Some(ToolCursor::VelCurve));
    assert_eq!(v1320_hover(&mut app, &ctx, vel), armed);
    assert_eq!(v1320_hover(&mut app, &ctx, grid).1, None, "the curve does not act on the note grid");
    let handle = vel - egui::vec2(0.0, app.vel_lane_h * 0.5 + 2.0);
    assert_eq!(v1320_hover(&mut app, &ctx, handle), (egui::CursorIcon::ResizeVertical, None));

    // A stroke keeps the tool pointer after it leaves the lane.
    v1320_hover(&mut app, &ctx, vel);
    v1320_cursor(&mut app, &ctx, vec![btn(vel, egui::PointerButton::Primary, true)]);
    assert_eq!(v1320_cursor(&mut app, &ctx, vec![moved(grid)]), armed, "latched stroke");
    v1320_cursor(&mut app, &ctx, vec![btn(grid, egui::PointerButton::Primary, false)]);

    v1320_hover(&mut app, &ctx, vel);
    v1320_esc(&mut app, &ctx);
    assert_eq!(app.vel_edit_mode, 0, "Esc: {}", app.status);
    assert!(app.status.starts_with("velocity lane: bars"), "{}", app.status);
    assert_eq!(Config::load().vel_edit_mode, 0, "preference saved");
    assert_eq!(v1320_hover(&mut app, &ctx, vel), plain, "Esc restores");

    v1320_click_roll_icon(&mut app, &ctx, "Velocity curve");
    v1320_click_roll_icon(&mut app, &ctx, "Velocity curve");
    assert_eq!(v1320_hover(&mut app, &ctx, vel), plain, "the icon restores");
}

#[test]
fn v1320_escape_drops_one_roll_tool_before_the_note_selection() {
    let (mut app, ctx, grid, _) = v1320_roll("v1320-order");
    v1320_click_roll_icon(&mut app, &ctx, "Velocity curve");
    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    let roll = app.piano_roll.as_mut().unwrap();
    roll.pat.notes.push(v386_note(60, 0, 120));
    roll.sel_notes = vec![0];
    v1320_hover(&mut app, &ctx, grid);
    let state = |app: &App| {
        let roll = app.piano_roll.as_ref().unwrap();
        (roll.tool == Some(RollTool::Paint), app.vel_edit_mode, roll.sel_notes.len())
    };
    assert_eq!(state(&app), (true, 1, 1));
    for want in [(false, 1, 1), (false, 0, 1), (false, 0, 0)] {
        v1320_esc(&mut app, &ctx);
        assert_eq!(state(&app), want, "{}", app.status);
    }
}

#[test]
fn v1320_escape_reaches_tools_whatever_has_focus() {
    let (mut app, ctx, grid, _) = v1320_roll("v1320-focus");
    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    app.piano_roll.as_mut().unwrap().focused = false;
    v1320_hover(&mut app, &ctx, grid);
    v1320_esc(&mut app, &ctx);
    assert_eq!(app.piano_roll.as_ref().unwrap().tool, Some(RollTool::Draw), "{}", app.status);

    // A roll that is not on screen keeps its velocity preference.
    app.vel_edit_mode = 1;
    let roll = app.piano_roll.as_mut().unwrap();
    roll.tool = None;
    v1320_esc(&mut app, &ctx);
    assert_eq!(app.vel_edit_mode, 1, "stale canvas rect: {}", app.status);
    app.vel_edit_mode = 0;

    app.set_asset_paint(true);
    app.piano_roll.as_mut().unwrap().focused = true;
    v1320_esc(&mut app, &ctx);
    assert!(!app.asset_paint, "arranger Paint from a focused roll: {}", app.status);
}

#[test]
fn v1320_floating_window_over_the_roll_keeps_its_pointer() {
    let (mut app, ctx, grid, _) = v1320_roll("v1320-cover");
    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    assert_eq!(v1320_hover(&mut app, &ctx, grid).1, Some(ToolCursor::RollPaint));
    // A foreground window laid over the grid point.
    let cover = |ui: &mut egui::Ui| {
        egui::Area::new(egui::Id::new("v1320_cover"))
            .order(egui::Order::Foreground)
            .fixed_pos(grid - egui::vec2(20.0, 20.0))
            .show(ui.ctx(), |ui| {
                ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
            });
    };
    let mut seen = None;
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events: vec![moved(grid)],
            ..Default::default()
        }, |ui| {
            cover(ui);
            app.ui_root(ui);
        });
        out.textures_delta.clear();
        seen = Some((out.platform_output.cursor_icon, out.platform_output.cursor_image.is_some()));
    }
    assert_eq!(seen, Some((egui::CursorIcon::Default, false)));
}

#[test]
fn v1320_docked_roll_shows_the_tool_cursor() {
    let (mut app, ctx) = v1101_toolbar_app("v1320-dock");
    v386_rig(&mut app, &ctx);
    let n = app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll slot");
    app.dyn_wins[n].dock = [1, 2, 0];
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, 4 + n));
    v1320_click_roll_icon(&mut app, &ctx, "Paint notes");
    let canvas = app.piano_roll.as_ref().unwrap().canvas_rect.unwrap();
    assert_eq!(v1320_hover(&mut app, &ctx, canvas.center()).1, Some(ToolCursor::RollPaint),
               "docked canvas {canvas:?}");
}
