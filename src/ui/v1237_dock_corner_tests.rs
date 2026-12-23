//! v1237 (t_9dce979b): real pointer picks, painted dock extents, and persistence.

use super::*;
use super::tests::{click_pt, frame, label_center, moved, test_time, v299_dock_bindings_on_top, v299_strip_rect};

fn v1237_corner_fixture(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    v299_dock_bindings_on_top(&mut app, &ctx);
    let windows = label_center(&mut app, &ctx, "Windows").expect("Windows button");
    click_pt(&mut app, &ctx, windows);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

// The two horizontal-strip buttons share text on each row. Find the
// one between this corner's tag and the next tag, in the click viewport.
fn v1237_corner_pick(app: &mut App, ctx: &egui::Context, c: usize, edge: i16) -> egui::Pos2 {
    let tag = label_center(app, ctx, CORNER_TAG[c]).expect("corner tag");
    let end_x = if c.is_multiple_of(2) {
        label_center(app, ctx, CORNER_TAG[c + 1]).expect("next corner tag").x
    } else {
        f32::INFINITY
    };
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO, egui::vec2(1440.0, 853.0),
        )),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let label = format!("{} strip", CORNER_EDGE_NAME[edge as usize]);
    let hit = out.shapes.iter().find_map(|cs| {
        if let egui::epaint::Shape::Text(t) = &cs.shape {
            let p = t.pos + t.galley.rect.center().to_vec2();
            if t.galley.text() == label && cs.clip_rect.contains(p)
                && (p.y - tag.y).abs() < 6.0 && tag.x < p.x && p.x < end_x
            {
                return Some(p);
            }
        }
        None
    });
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    hit.unwrap_or_else(|| panic!("{} {label}: no painted pick", CORNER_TAG[c]))
}

fn v1237_click_corner(app: &mut App, ctx: &egui::Context, c: usize, edge: i16) {
    let hit = v1237_corner_pick(app, ctx, c, edge);
    click_pt(app, ctx, hit);
    frame(app, ctx, vec![]);
}

// Real extents from docked_head's painted-slot pass, not the owner
// calculation or the desired/configured rectangles.
fn v1237_corner_ends(app: &App, c: usize) -> (f32, f32) {
    let (side, horizontal) = CORNER_MEET[c];
    let s = v299_strip_rect(app, side).expect("side strip painted");
    let h = v299_strip_rect(app, horizontal).expect("horizontal strip painted");
    let hx = if side == 0 { -h.min.x } else { h.max.x };
    let sy = if horizontal == 3 { -s.min.y } else { s.max.y };
    (hx, sy)
}

#[test]
fn v1237_each_corner_pick_moves_both_painted_strips_after_reload() {
    let (mut app, ctx) = v1237_corner_fixture("v1237picks");
    // Turning both top corners first keeps every intermediate layout acyclic.
    for (c, (side, horizontal)) in CORNER_MEET.into_iter().enumerate() {
        let before = v1237_corner_ends(&app, c);
        v1237_click_corner(&mut app, &ctx, c, horizontal);
        let after = v1237_corner_ends(&app, c);
        assert!(after.0 > before.0 + 20.0 && after.1 < before.1 - 20.0,
            "{}: horizontal strip must extend and side strip retreat after click: {before:?} -> {after:?}", CORNER_TAG[c]);
        v1237_click_corner(&mut app, &ctx, c, side);
        let reverted = v1237_corner_ends(&app, c);
        assert!((reverted.0 - before.0).abs() < 3.0 && (reverted.1 - before.1).abs() < 3.0,
            "{}: side pick should restore both extents: {before:?} -> {reverted:?}", CORNER_TAG[c]);
        v1237_click_corner(&mut app, &ctx, c, horizontal);
    }
    let expected = std::array::from_fn::<_, 4, _>(|c| v1237_corner_ends(&app, c));
    drop(app);
    let mut restarted = App::new(Backend::start());
    let fresh_ctx = egui::Context::default();
    for _ in 0..3 {
        frame(&mut restarted, &fresh_ctx, vec![]);
    }
    assert_eq!(restarted.side_wins.corners, [3, 3, 2, 2]);
    for (c, before) in expected.into_iter().enumerate() {
        let after = v1237_corner_ends(&restarted, c);
        assert!((after.0 - before.0).abs() < 3.0 && (after.1 - before.1).abs() < 3.0,
            "{}: restart must preserve painted extents: {before:?} -> {after:?}", CORNER_TAG[c]);
    }
}

#[test]
fn v1237_pinwheel_pick_preserves_the_current_layout() {
    let (mut app, ctx) = v1237_corner_fixture("v1237pinwheel");
    ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    // Both cycles, including a closing pick at BL: the old order
    // would honour BL by silently overriding BR instead.
    for (top, bottom) in [(0, 3), (1, 2)] {
        v1237_click_corner(&mut app, &ctx, top, 3);
        let mut expected = crate::config::default_corners();
        expected[top] = 3;
        assert_eq!(app.side_wins.corners, expected, "top pick accepted");
        let before = std::array::from_fn::<_, 4, _>(|c| v1237_corner_ends(&app, c));
        let hit = v1237_corner_pick(&mut app, &ctx, bottom, 2);
        // egui suppresses hover help until the pointer moves at least
        // 0.1 s after the previous click, even with tooltip_delay=0.
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
        frame(&mut app, &ctx, vec![moved(hit)]);
        assert!(label_center(
            &mut app, &ctx, "This pick would make a pinwheel. Change another corner first.",
        ).is_some(), "hovering the unavailable pick must explain how to proceed");
        click_pt(&mut app, &ctx, hit);
        frame(&mut app, &ctx, vec![]);
        let after = std::array::from_fn::<_, 4, _>(|c| v1237_corner_ends(&app, c));
        assert_eq!(after, before, "an impossible pick must not change any painted corner");
        assert_eq!(app.side_wins.corners, expected, "an impossible pick must not be stored");
        assert_eq!(crate::config::Config::load().side_wins.corners, expected);
        v1237_click_corner(&mut app, &ctx, top, CORNER_MEET[top].0);
    }
}

#[test]
fn v1237_editing_a_legacy_pinwheel_does_not_revive_its_unpainted_pick() {
    let (mut app, ctx) = v1237_corner_fixture("v1237legacy");
    app.side_wins.corners = [3, 1, 0, 2]; // old pinwheel; BR renders as right
    frame(&mut app, &ctx, vec![]);
    let br = v1237_corner_ends(&app, 3);
    let tr = v1237_corner_ends(&app, 1);
    v1237_click_corner(&mut app, &ctx, 1, 3);
    let after = v1237_corner_ends(&app, 1);
    assert!(after.0 > tr.0 + 20.0 && after.1 < tr.1 - 20.0);
    let after = v1237_corner_ends(&app, 3);
    assert!((after.0 - br.0).abs() < 3.0 && (after.1 - br.1).abs() < 3.0,
        "a TR pick must not also move BR: {br:?} -> {after:?}");
    assert_eq!(crate::config::Config::load().side_wins.corners, [3, 3, 0, 1]);
}
