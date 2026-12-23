//! v1106 (card t_e64e83c3): the native synth window's DRUM KIT pad list must
//! keep every pad's velocity readout REACHABLE. The kit list used to floor at
//! an 88-pt minimum height even when the v1093 body scroll offered it less, so
//! the inner viewport overran the synth body's lower edge and the tail rows'
//! `100` sat in a dead zone. The pin drives the REAL floating window through
//! `ui_root` and, at the default AND minimum float sizes, wheels the inner pad
//! list across its whole scroll range (fine steps, positioned by the published
//! `kitlist_scroll_extent`) and demands every pad's velocity be fully visible
//! at some valid scroll position.
use super::v1093_native_synth_scroll_pins::{extent, probe, painted_thumb, rig, Kind, SCREEN};
use super::tests::test_time;
use super::*;

fn run_ev(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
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

/// Fine wheel (POINT units, ~10 px/step) so the inner list advances less than
/// one row per step and no pad's velocity is skipped over.
fn wheel(app: &mut App, ctx: &egui::Context, at: egui::Pos2, dy_px: f32) {
    run_ev(app, ctx, vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, dy_px), modifiers: egui::Modifiers::NONE, phase: egui::TouchPhase::Move },
    ]);
    run_ev(app, ctx, vec![]);
}

fn drag_to(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    run_ev(app, ctx, vec![egui::Event::PointerMoved(from)]);
    run_ev(app, ctx, vec![button(from, true)]);
    run_ev(app, ctx, vec![egui::Event::PointerMoved(to)]);
    run_ev(app, ctx, vec![button(to, false)]);
}

/// The float window rect as an absolute screen rect. `dyn_rect` is [x, y, w, h].
fn win_rect(win: [f32; 4]) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(win[0], win[1]), egui::pos2(win[0] + win[2], win[1] + win[3]))
}

/// Pads whose `100` velocity galley is fully inside (its clip ∩ outer viewport
/// ∩ window). The pad NAME is the LEFTMOST text galley in the row band (the
/// name TextEdit sits at the row's left edge); the sample combo's label sits
/// further right, so leftmost avoids matching it.
fn row_visibility(shapes: &[egui::epaint::ClippedShape], view: egui::Rect, winrect: egui::Rect) -> Vec<(String, bool)> {
    let mut out = vec![];
    for cs in shapes {
        let r100 = match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "100" => egui::Rect::from_min_size(t.pos, t.galley.rect.size()),
            _ => continue,
        };
        let mut name = String::new();
        let mut best_x = f32::MAX;
        for c2 in shapes {
            if let egui::epaint::Shape::Text(n) = &c2.shape {
                let nr = egui::Rect::from_min_size(n.pos, n.galley.rect.size());
                let s = n.galley.text();
                if (nr.center().y - r100.center().y).abs() < 6.0
                    && nr.max.x <= r100.min.x && nr.min.x >= r100.min.x - 400.0
                    && !s.is_empty() && s != "\u{266a}" && s != "100" && nr.width() < 80.0
                    && nr.min.x > winrect.min.x && nr.min.x < best_x
                { name = s.to_string(); best_x = nr.min.x; }
            }
        }
        let vis = cs.clip_rect.intersect(view).intersect(winrect).contains_rect(r100);
        out.push((name, vis));
    }
    out
}

/// The kit list's viewport rect from the published extent (center + size).
fn kitlist_view(ctx: &egui::Context) -> Option<egui::Rect> {
    let center = ctx
        .data(|d| d.get_temp::<(egui::Pos2, egui::Vec2)>(egui::Id::new((KITLIST_SCROLL_EXTENT, "probe"))))
        .map(|p| p.0)?;
    let size = ctx
        .data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(KITLIST_SCROLL_EXTENT)))
        .map(|e| e.1)?;
    Some(egui::Rect::from_center_size(center, size))
}

/// Outer-scroll scan: starting from the body scroll's END, nudge its thumb up
/// in sub-pixel steps (~8-9 pt of offset each; measured thumb ratio ~12 pt/px),
/// inner list at offset 0, recording which velocity readouts are fully visible
/// at each outer offset. The first rows are only fully in view at an
/// INTERMEDIATE outer offset — at the end the list's top sits above the body
/// viewport and clips the first readout; the step size must stay inside the
/// first row's visibility band (~25 pt wide at the min window, pin-measured).
/// "A valid scroll position" is a pair of (outer, inner) offsets.
fn scan_outer(app: &mut App, ctx: &egui::Context, e: (egui::Vec2, egui::Vec2), winrect: egui::Rect, all: &[String], ever: &mut std::collections::BTreeMap<String, bool>) {
    let to_end = |app: &mut App| {
        let (c, _) = probe(ctx, Kind::Synth);
        let view = egui::Rect::from_center_size(c, e.1);
        let shapes = run_ev(app, ctx, vec![egui::Event::PointerMoved(c)]);
        if let Some(th) = painted_thumb(&shapes, view, 1) {
            let mut to = th.center(); to[1] = view.max[1] + 12.0;
            drag_to(app, ctx, th.center(), to);
        }
    };
    to_end(app);
    for _ in 0..80 {
        let (c, _) = probe(ctx, Kind::Synth);
        let view = egui::Rect::from_center_size(c, e.1);
        let shapes = run_ev(app, ctx, vec![egui::Event::PointerMoved(c)]);
        for (n, v) in row_visibility(&shapes, view, winrect) {
            if all.contains(&n) { *ever.entry(n).or_insert(false) |= v; }
        }
        let Some(th) = painted_thumb(&shapes, view, 1) else { break };
        let mut to = th.center(); to[1] -= 0.75;
        drag_to(app, ctx, th.center(), to);
    }
    to_end(app);
}

/// Wheel the inner pad list DOWN across its full range at the current outer
/// offset (outer scroll already at its end), OR-ing each pad's fully-visible
/// status into `ever`. The wheel target is the slice of the kit list that is
/// ACTUALLY visible (list viewport ∩ body viewport ∩ window): wheeling at the
/// list's center misses the inner scroll whenever part of the list sits in
/// the outer scroll's clipped region — the pre-fix dead zone. Downward only:
/// an upward wheel at the inner top edge is routed to the OUTER scroll.
fn sweep_inner(app: &mut App, ctx: &egui::Context, e: (egui::Vec2, egui::Vec2), winrect: egui::Rect, all: &[String], ever: &mut std::collections::BTreeMap<String, bool>) {
    // ONE monotone downward sweep: an upward wheel at the inner top edge is
    // routed to the OUTER scroll and drags the list out of the viewport.
    for _ in 0..120 {
        let shapes = run_ev(app, ctx, vec![]);
        let (c, _) = probe(ctx, Kind::Synth);
        let view = egui::Rect::from_center_size(c, e.1);
        let slice = kitlist_view(ctx).map(|k| k.intersect(view).intersect(winrect));
        for (n, v) in row_visibility(&shapes, view, winrect) {
            if all.contains(&n) { *ever.entry(n).or_insert(false) |= v; }
        }
        if let Some(s) = slice.filter(|s| s.max.x > s.min.x && s.max.y > s.min.y) {
            wheel(app, ctx, s.center(), -10.0);
        }
    }
}

/// ACCEPTANCE PIN: at the default and minimum float sizes, every pad's velocity
/// readout is fully visible at some valid scroll position of the pad list.
/// Each size gets a FRESH app (the inner offset persists across resizes).
#[test]
fn v1106_kit_velocity_reachable_at_default_and_min() {
    for min_height in [false, true] {
        let (mut app, ctx, idx) = rig("v1106-acc", Kind::Synth);
        let all: Vec<String> = app.kit(0).iter().map(|p| p.name.clone()).collect();
        assert_eq!(all.len(), 8, "premise: the stock fm kit carries 8 pads");
        let [_min_w, min_h] = win_min_size(&app, idx);
        let default_win = app.dyn_rect(idx).expect("default float rect");
        // The bug is the HEIGHT axis; test the default open and the minimum
        // HEIGHT at the default width (minimum WIDTH is a separate axis).
        let win = if min_height { [default_win[0], default_win[1], default_win[2], min_h] } else { default_win };
        let winrect = win_rect(win);
        let e = extent(&mut app, &ctx, idx, Kind::Synth, win);
        // SELF-CHECK (vertical axis): the published outer viewport's vertical
        // span must live inside the window.
        let (c0, _) = probe(&ctx, Kind::Synth);
        let v0 = egui::Rect::from_center_size(c0, e.1);
        assert!(
            v0.min.y >= winrect.min.y - 1.0 && v0.max.y <= winrect.max.y + 1.0,
            "premise: window {winrect:?} must contain viewport vertically {v0:?}"
        );
        let mut ever: std::collections::BTreeMap<String, bool> = Default::default();
        // Phase 1: outer offsets, inner list at 0 (first rows). Phase 2: outer
        // at its end, inner list wheeled down (last rows).
        scan_outer(&mut app, &ctx, e, winrect, &all, &mut ever);
        sweep_inner(&mut app, &ctx, e, winrect, &all, &mut ever);
        let missing: Vec<_> = all.iter().filter(|n| !ever.get(*n).copied().unwrap_or(false)).collect();
        assert!(
            missing.is_empty(),
            "win {win:?}: pad velocities unreachable at every scroll position: {missing:?} (seen {:?})",
            ever.iter().filter(|(_, v)| **v).map(|(k, _)| k).collect::<Vec<_>>()
        );
    }
}



/// v1106 STRUCTURAL GUARD (no dead zone): the kit pad list's viewport may
/// NEVER exceed the body scroll's viewport — the list slot must fit inside
/// the space the v1093 outer scroll can show, or part of the list (its
/// natural wheel target, most of its scrollbar) sits in a clipped region no
/// scroll position can bring into view. Pre-fix, egui's DEFAULT
/// `min_scrolled_size` (64 pt) floored the inner viewport above the offered
/// room: a 64-pt viewport in the 40-pt minimum-window body, and a 64-pt
/// viewport in the 56-pt slot the 500x430 default leaves after the kit
/// chrome — the tail rows' `100` readouts clipped/unreachable. This pin is
/// the direct no-dead-zone invariant behind the reachability pin.
#[test]
fn v1106_kitlist_viewport_within_body_viewport() {
    let (mut app, ctx, idx) = rig("v1106-struct", Kind::Synth);
    let default_win = app.dyn_rect(idx).expect("default float rect");
    let [_min_w, min_h] = win_min_size(&app, idx);
    // The bug is the HEIGHT axis; minimum WIDTH would push the row
    // horizontally (a separate axis, out of this card's scope).
    let min_h_win = [default_win[0], default_win[1], default_win[2], min_h];
    for win in [default_win, min_h_win] {
        let e = extent(&mut app, &ctx, idx, Kind::Synth, win);
        let kit_vp = ctx
            .data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(KITLIST_SCROLL_EXTENT)))
            .expect("kitlist extent published")
            .1;
        let room = ctx
            .data(|d| d.get_temp::<f32>(egui::Id::new((KITLIST_SCROLL_EXTENT, "room"))))
            .expect("kitlist room published");
        // (a) No room overflow: the list may not claim more than the space
        // the body offers, except up to the documented one-row floor. This
        // is the card's default-size symptom: a 64-pt viewport in the 56-pt
        // room the 500x430 default leaves after the kit chrome overflowed
        // the body's lower edge.
        assert!(
            kit_vp.y <= room.max(KIT_LIST_MIN_H) + 1.0,
            "win {win:?}: kit list viewport {:.1} pt exceeds the offered room {:.1} pt (floor {KIT_LIST_MIN_H:.0}) \u{2014} overflow past the body's lower edge",
            kit_vp.y,
            room
        );
        // (b) No dead zone: the list viewport must fit inside the body
        // scroll's viewport, or part of it is unreachable at any offset.
        assert!(
            kit_vp.y <= e.1.y + 1.0,
            "win {win:?}: kit list viewport {:.1} pt exceeds the body viewport {:.1} pt \u{2014} dead zone: the velocity readouts cannot be fully seen at every scroll position",
            kit_vp.y,
            e.1.y
        );
    }
}
