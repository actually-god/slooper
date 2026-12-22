// v1028 (card t_940aba7f, UI sweep settings-scroll): acceptance pins for the
// shared-scroll conversion of the MIDI BINDINGS / MIDI MONITOR bodies (the
// v598 overlap sweep routed the min-size unreachable-controls findings here:
// binds last-row buttons never painted; monitor top controls clipped at the
// float floor) and the SETTINGS reachability contract. The SETTINGS helper
// restyle was tried and REVERTED (it clamped the panel's content-width area
// and broke the v302/v210/v307 contracts — see `settings_panel`). Idiom
// copied from v596/v505: published extent (content, viewport), the v596
// bar-track filter, fits-vs-overflow polarity, wheel-to-end reachability,
// and split-needle source checks that the two bodies ride the ONE shared
// `kit::solid_scroll` helper (law 6 — no twin).

/// (content, viewport) published by a body's scroll wrapper.
fn v1028_extent(ctx: &egui::Context, key: &str) -> (egui::Vec2, egui::Vec2) {
    ctx.data(|d| d.get_temp(egui::Id::new(key)))
        .unwrap_or_else(|| panic!("{key} scroll extent not published"))
}

/// The binds/monitor pin's run() shape: (extent, bar rects, owned galleys).
type V1028Run = ((egui::Vec2, egui::Vec2), Vec<egui::Rect>, Vec<(String, egui::Rect, egui::Rect)>);

/// One frame pass -> (painted galleys, raw Shape::Rect rects). The galley
/// law is the v598 mesh law (painted mesh bounds, not galley.rect).
fn v1028_frame(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> (Vec<(String, egui::Rect, egui::Rect)>, Vec<egui::Rect>) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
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
                let r =
                    egui::Rect::from_min_max(t.pos + mb.min.to_vec2(), t.pos + mb.max.to_vec2());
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

/// Floor-sliver bar rule: at the 80x70 float floor the scroll area's
/// effective clip collapses to the body band (the v35 sliver reality —
/// clipped body beats locked size) while the bar track is sized to the
/// area's DESIRED viewport and hangs past the frame. The bar's VISIBLE part
/// is what the acceptance criterion cares about: it must intersect the
/// window and sit at the right-edge band. (The binds 520x330 and the
/// settings runs assert full containment instead — healthy there.)
fn v1028_vbar_edge(rects: &[egui::Rect], viewport_h: f32, outer: egui::Rect) -> Vec<egui::Rect> {
    rects
        .iter()
        .copied()
        .filter(|b| {
            b.height() >= viewport_h - 2.0
                && b.width() <= 20.0
                && outer.intersects(*b)
                && b.center().x >= outer.max.x - 26.0
        })
        .collect()
}

/// The v596 vertical-bar-track filter (tall + narrow), RESTRICTED to shapes
/// inside `region` (the window rect / the panel's band): the main GUI's
/// central separator is also tall+narrow and would false-positive the "no
/// bar when it fits" asserts from under the float. The 4 px expansion absorbs
/// the frame's sub-pixel rounding (a floor-size window's bar track can hang
/// ~1 px past the window rect).
fn v1028_vbars(rects: &[egui::Rect], viewport_h: f32, region: egui::Rect) -> Vec<egui::Rect> {
    let region = region.expand(4.0);
    rects
        .iter()
        .copied()
        .filter(|b| {
            b.height() >= viewport_h - 2.0 && b.width() <= 20.0 && region.contains_rect(*b)
        })
        .collect()
}

/// Galleys whose clip lies inside the float's outer rect (v598 ownership).
fn v1028_owned(
    t: &[(String, egui::Rect, egui::Rect)],
    outer: egui::Rect,
) -> Vec<&(String, egui::Rect, egui::Rect)> {
    t.iter().filter(|(_, _, c)| outer.contains_rect(*c)).collect()
}

/// The v596 "shown" idiom, exact text: the galley exists AND sits fully
/// inside its clip rect (a fully clipped control emits no galley at all).
fn v1028_shown(texts: &[(String, egui::Rect, egui::Rect)], needle: &str) -> bool {
    texts.iter().any(|(t, g, c)| {
        t == needle
            && g.min.x >= c.min.x - 0.5
            && g.max.x <= c.max.x + 0.5
            && g.min.y >= c.min.y - 0.5
            && g.max.y <= c.max.y + 0.5
    })
}

/// Same, galley TEXT STARTS WITH the needle (the settings footer row).
fn v1028_shown_prefix(texts: &[(String, egui::Rect, egui::Rect)], needle: &str) -> bool {
    texts.iter().any(|(t, g, c)| {
        t.starts_with(needle)
            && g.min.x >= c.min.x - 0.5
            && g.max.x <= c.max.x + 0.5
            && g.min.y >= c.min.y - 0.5
            && g.max.y <= c.max.y + 0.5
    })
}

/// Same, but the galley TEXT CONTAINS the needle AND sits fully inside its
/// clip (log rows are rich-text galleys whose exact text depends on the
/// fold state).
fn v1028_shown_contains(texts: &[(String, egui::Rect, egui::Rect)], needle: &str) -> bool {
    texts.iter().any(|(t, g, c)| {
        t.contains(needle)
            && g.min.x >= c.min.x - 0.5
            && g.max.x <= c.max.x + 0.5
            && g.min.y >= c.min.y - 0.5
            && g.max.y <= c.max.y + 0.5
    })
}

/// v1028 ACCEPTANCE PIN 1 (MIDI BINDINGS, R1+R4+R5): at the DEFAULT float
/// size the seeded six-bind list fits — the extent covers it and NO bar
/// paints. At the v598 minimum float (520x330) the body overflows, paints a
/// bar, the extent covers the full natural content (the × row's content
/// bottom measured at the default open — the v596 yardstick), and
/// wheel-to-end brings the LAST row's × button fully into the viewport: the
/// exact control the v598 sweep proved unreachable (never painted) before
/// this fix.
#[test]
fn v1028_binds_min_reaches_last_row() {
    let run = |screen: egui::Vec2,
               rect: [f32; 4],
               wheel_frames: usize|
     -> V1028Run {
        let mut app = headless_app("v1028bnd");
        let ctx = egui::Context::default();
        app.show_binds = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 1);
        // The writer-side rect mechanism (v305): store + staged request +
        // hold — WITHOUT the request the existing Area keeps its old size
        // and the frame's write-back rolls the store rect back (the
        // "resize acks but the window never changes" class).
        app.side_wins.binds = rect;
        app.request_float_rect(1, rect);
        v598_seed_binds(&mut app);
        // The forced-rect frame can leave the POSITION drifted (the title-bar
        // pivot re-apply class); the write-back keeps side_wins fresh, so
        // ownership + the wheel anchor read the LIVE rect after settle, and
        // the size is asserted against the request (the pin's whole point is
        // the minimum size).
        let mut outer =
            egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let mut texts = Vec::new();
        let mut rects = Vec::new();
        for f in 0..(4 + wheel_frames) {
            let mut ev = Vec::new();
            if f == 3 {
                let live = app.side_wins.binds;
                assert!(
                    (live[2] - rect[2]).abs() <= 2.0 && (live[3] - rect[3]).abs() <= 2.0,
                    "the forced rect landed: live {live:?} vs requested {rect:?}"
                );
                outer = egui::Rect::from_min_size(
                    egui::pos2(live[0], live[1]),
                    egui::vec2(live[2], live[3]),
                );
            }
            if f >= 4 {
                ev = v598_wheel(outer.center(), -60.0);
            }
            let (t, r) = v1028_frame(&mut app, &ctx, screen, ev);
            texts = t;
            rects = r;
        }
        let e = v1028_extent(&ctx, VB_SCROLL_EXTENT);
        (
            e,
            v1028_vbars(&rects, e.1.y, outer),
            v1028_owned(&texts, outer).into_iter().cloned().collect(),
        )
    };
    // Default open (1440x853): fits — no bar (R4), and the × row's content
    // bottom IS the natural content bottom (offset 0: content coords =
    // window coords - clip.min.y).
    let ((c, v), bars, texts) = run(egui::vec2(1440.0, 853.0), [620.0, 60.0, 780.0, 460.0], 0);
    assert!(c.y <= v.y + 1.0 && c.x <= v.x + 1.0, "default open fits: {c:?} vs {v:?}");
    assert!(bars.is_empty(), "no bar when it fits: {bars:?}");
    let xb = texts
        .iter()
        .filter(|(t, _, _)| t == "\u{00d7}")
        .map(|(_, g, c)| g.max.y - c.min.y)
        .fold(f32::MIN, f32::max);
    assert!(
        xb > f32::MIN / 2.0,
        "the × buttons paint at the default open (owned: {})",
        texts.len()
    );
    // Minimum float (the v598 finding's size): overflow + painted bar +
    // extent covering the full natural content.
    let min_screen = egui::vec2(560.0, 380.0);
    let min_rect = [20.0, 30.0, 520.0, 330.0];
    let ((c2, v2), bars2, _) = run(min_screen, min_rect, 0);
    assert!(c2.y > v2.y + 1.0, "min float overflows: {c2:?} vs {v2:?}");
    assert!(
        !bars2.is_empty(),
        "the overflowing body paints a scrollbar: {bars2:?}"
    );
    assert!(
        c2.y >= xb - 2.0,
        "extent {c2:?} covers the full natural content (× bottom {xb})"
    );
    // Wheeled to the end: the LAST row's × is fully inside the viewport.
    let ((_, _), _, texts2) = run(min_screen, min_rect, 30);
    assert!(
        v1028_shown(&texts2, "\u{00d7}"),
        "wheel-to-end brings the last row's × into the viewport"
    );
}

/// v1028 ACCEPTANCE PIN 2 (MIDI MONITOR, R1-class+R4+R5): with a short log
/// at the default float size the body fits — no bar, Clear paints. At the
/// card-family minimum (520x330 on the 560x380 screen — the v598 SIZES
/// table's "min", where the routed finding lives) the seeded monitor
/// overflows, paints a CONTAINED bar, Clear is visible at offset 0 with its
/// content bottom as the reachability yardstick, and wheel-to-end brings
/// the newest log rows fully into the viewport. Before the fix the top
/// controls sat OUTSIDE the log-only area (the Clear button and the log
/// never painted together at the small sizes). The 80x70 float floor is a
/// smoke case only: at the sliver the window-frame geometry degrades by
/// the pre-existing v35 doctrine (clipped body beats locked size — the
/// scroll area's desired viewport hangs past the sliver frame), so the pin
/// asserts the scroll ENGAGES there (extent overflow) and no more.
#[test]
fn v1028_monitor_floor_reaches_clear_and_log() {
    let run = |screen: egui::Vec2,
               rect: [f32; 4],
               wheel_frames: usize,
               small_log: bool|
     -> V1028Run {
        let mut app = headless_app("v1028mon");
        let ctx = egui::Context::default();
        app.show_midi = true;
        frame(&mut app, &ctx, vec![]);
        float_out(&mut app, 2);
        // v305 writer-side rect mechanism (see the binds pin).
        app.side_wins.monitor = rect;
        app.request_float_rect(2, rect);
        if small_log {
            app.show_rack = false;
            app.show_binds = false;
            app.show_mixer = false;
            app.midi_log.push_front(MidiLine {
                ts: "12:00:02".into(),
                type_name: "Control Change",
                describe: "CC 7 val 100 ch 0".into(),
                raw_hex: "B0 07 64".into(),
            });
            app.midi_log.push_front(MidiLine {
                ts: "12:00:01".into(),
                type_name: "Note On",
                describe: "C4 vel 100 ch 0".into(),
                raw_hex: "90 3C 64".into(),
            });
        } else {
            v598_seed_monitor(&mut app);
        }
        // LIVE-rect ownership + wheel anchor (see the binds pin).
        let mut outer =
            egui::Rect::from_min_size(egui::pos2(rect[0], rect[1]), egui::vec2(rect[2], rect[3]));
        let mut anchor = outer.center();
        let mut texts: Vec<(String, egui::Rect, egui::Rect)> = Vec::new();
        let mut rects = Vec::new();
        for f in 0..(4 + wheel_frames) {
            let mut ev = Vec::new();
            if f == 3 {
                let live = app.side_wins.monitor;
                assert!(
                    (live[2] - rect[2]).abs() <= 2.0 && (live[3] - rect[3]).abs() <= 2.0,
                    "the forced rect landed: live {live:?} vs requested {rect:?}"
                );
                outer = egui::Rect::from_min_size(
                    egui::pos2(live[0], live[1]),
                    egui::vec2(live[2], live[3]),
                );
                // The v596 anchor recipe: a PAINTED galley inside the window
                // (its clip is the scroll band). At the sliver floor
                // outer.center() lands on the title/head chrome — ABOVE the
                // ~22px body band — and the wheel never reaches the area.
                if let Some((_, g, c)) = texts.iter().find(|(_, _, c)| outer.contains_rect(*c)) {
                    anchor = g.center().clamp(c.min, c.max);
                }
            }
            if f >= 4 {
                ev = v598_wheel(anchor, -60.0);
            }
            let (t, r) = v1028_frame(&mut app, &ctx, screen, ev);
            texts = t;
            rects = r;
        }
        let e = v1028_extent(&ctx, MON_SCROLL_EXTENT);
        (
            e,
            if rect[3] <= 70.0 {
                // Floor run: the sliver bar rule (see v1028_vbar_edge).
                v1028_vbar_edge(&rects, e.1.y, outer)
            } else {
                v1028_vbars(&rects, e.1.y, outer)
            },
            v1028_owned(&texts, outer).into_iter().cloned().collect(),
        )
    };
    // Default open + short log: fits — no bar (R4), Clear paints.
    let ((c, v), bars, texts) =
        run(egui::vec2(1440.0, 853.0), [620.0, 490.0, 780.0, 350.0], 0, true);
    assert!(c.y <= v.y + 1.0, "short log fits at the default open: {c:?} vs {v:?}");
    assert!(bars.is_empty(), "no bar when it fits: {bars:?}");
    assert!(v1028_shown(&texts, "Clear"), "Clear paints when it fits");
    // The card-family minimum (the v598 "min" case): overflow + contained
    // bar + Clear visible at offset 0 (its content bottom = the
    // reachability yardstick).
    let min_screen = egui::vec2(560.0, 380.0);
    let min_rect = [20.0, 30.0, 520.0, 330.0];
    let ((c2, v2), bars2, texts2) = run(min_screen, min_rect, 0, false);
    assert!(c2.y > v2.y + 1.0, "min overflows: {c2:?} vs {v2:?}");
    assert!(
        !bars2.is_empty(),
        "the overflowing body paints a scrollbar: {bars2:?}"
    );
    let clear = texts2
        .iter()
        .find(|(t, _, _)| t == "Clear")
        .expect("Clear paints at offset 0 at the minimum size");
    let clear_bottom = clear.1.max.y - clear.2.min.y;
    assert!(
        c2.y >= clear_bottom - 2.0,
        "extent {c2:?} covers the Clear button's position ({clear_bottom})"
    );
    // Wheeled to the end: the newest log rows are fully inside the viewport.
    let (_, _, texts3) = run(min_screen, min_rect, 30, false);
    assert!(
        v1028_shown_contains(&texts3, "Note On"),
        "wheel-to-end brings the newest log rows into the viewport"
    );
    // Sliver-floor smoke (the v35 degraded class): the scroll ENGAGES.
    let ((c3, v3), _, _) = run(min_screen, [20.0, 30.0, 90.0, 70.0], 0, false);
    assert!(
        c3.y > v3.y + 1.0,
        "the 80x70 floor still scrolls: {c3:?} vs {v3:?}"
    );
}

/// v1028 ACCEPTANCE PIN 3 (SETTINGS reachability contract): the panel keeps
/// its PRE-EXISTING vertical ScrollArea (the shared-helper restyle was tried
/// and reverted — it clamped the area to the band and broke the v302 slack
/// law + the v210/v307 keybinding click geometry; see the `settings_panel`
/// comment). The card's ask for this surface is that the footer — the v91
/// footer law's LAST block, after every section — stays reachable at the
/// default open: it is NOT shown at offset 0, and wheel-to-end brings it
/// into the viewport (the scroll range reaches the full content).
#[test]
fn v1028_settings_footer_reaches_wheel() {
    let screen = egui::vec2(1440.0, 853.0);
    let run = |wheel_frames: usize| -> Vec<(String, egui::Rect, egui::Rect)> {
        let mut app = headless_app("v1028set");
        let ctx = egui::Context::default();
        app.show_settings = true;
        app.show_rack = false;
        app.show_binds = false;
        app.show_midi = false;
        app.show_mixer = false;
        let mut texts = Vec::new();
        for f in 0..(4 + wheel_frames) {
            let mut ev = Vec::new();
            if f >= 4 {
                ev = v598_wheel(egui::pos2(200.0, screen.y * 0.5), -60.0);
            }
            let (t, _r) = v1028_frame(&mut app, &ctx, screen, ev);
            texts = t;
        }
        texts
    };
    let texts = run(0);
    assert!(
        !v1028_shown_prefix(&texts, "version: v"),
        "premise: the footer is below the fold at offset 0"
    );
    let texts2 = run(40);
    assert!(
        v1028_shown_prefix(&texts2, "version: v"),
        "wheel-to-end brings the v91 footer (the last block) into the viewport"
    );
}

/// v1028 source polarity (v596 idiom, split needles so neither polarity can
/// pass vacuously off its own assert literal): the BINDINGS and MONITOR
/// bodies ride the ONE shared `kit::solid_scroll` helper with their own
/// id_salts, the retired plain-ScrollArea twins are GONE from the monitor
/// body, and SETTINGS KEEPS its pre-existing vertical area (the helper
/// restyle was tried and reverted — it broke the v302 slack law and the
/// v210/v307 keybinding click geometry; see the `settings_panel` comment).
#[test]
fn v1028_shared_helper_source_polarity() {
    let prod = v178_prod();
    let vb = v86_fn_region(prod, "fn value_binds_body(");
    assert!(
        vb.contains(concat!("kit::solid_", "scroll(")),
        "binds body uses the shared helper"
    );
    assert!(vb.contains(concat!("vb_body_", "scroll")), "the ONE binds id_salt");
    let mb = v86_fn_region(prod, "fn monitor_body(");
    assert!(
        mb.contains(concat!("kit::solid_", "scroll(")),
        "monitor body uses the shared helper"
    );
    assert!(
        mb.contains(concat!("midi_monitor_", "scroll")),
        "the ONE monitor id_salt"
    );
    let mi = v86_fn_region(prod, "fn monitor_inner(");
    assert!(
        !mi.contains(concat!("egui::ScrollArea::", "vertical()")),
        "the retired inner log twin is gone from monitor_inner"
    );
    let sb = v86_fn_region(prod, "fn settings_panel(");
    assert!(
        sb.contains(concat!("egui::ScrollArea::", "vertical()")),
        "settings KEEPS its pre-existing vertical area"
    );
    assert!(
        !sb.contains(concat!("kit::solid_", "scroll(")),
        "the reverted helper wrapper stays out of settings_panel"
    );
}