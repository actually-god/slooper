// v594 (card t_957d44de, UI sweep settings-header): SETTINGS / MIDI BINDINGS /
// MIDI MONITOR stacked header rows consolidated. Measured BEFORE (default
// 1440x853; identical x/y on the 853 fold and 560x380 min screens):
//   SETTINGS: heading row + search row + chip rows (first chip 47.5 px under
//             the heading top; header = 3 bands);
//   BINDINGS: caption + separator + search row + combo row + bind row
//             (caption top -> 'bound controls' top = 95 px; header = 5 rows);
//   MONITOR:  status row + a lone Clear row (2 rows).
// AFTER: SETTINGS heading+search share ONE row (first chip 25.5 px under the
// heading top, 2 bands); BINDINGS search+combo+bind share ONE wrapped row
// (caption top -> 'bound controls' top = 44 px); MONITOR Clear rides the status row (wrapped).
// Laws 3 (config controls in the top row), 6 (same widgets:
// target_search_inline), 10 (pin in the same commit).

/// One painted frame -> every text galley (trimmed string, absolute rect).
fn v594_texts(app: &mut App, ctx: &egui::Context, screen: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        ..Default::default()
    };
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let v: Vec<(String, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let g = t.galley.rect;
                let r = egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2());
                Some((t.galley.text().trim().to_string(), r))
            }
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn v594_settle(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let mut t = v594_texts(app, ctx, sz);
    for _ in 0..3 {
        t = v594_texts(app, ctx, sz);
    }
    t
}

/// Last galley with exactly this text whose centre x lies in `x0..x1`.
fn v594_find(t: &[(String, egui::Rect)], text: &str, x0: f32, x1: f32) -> Option<egui::Rect> {
    t.iter()
        .filter(|(s, r)| s == text && r.center().x >= x0 && r.center().x <= x1)
        .map(|(_, r)| *r)
        .next_back()
}

/// SETTINGS: the title and the search box share ONE row; the chip row sits
/// directly under it (no overlap) at default / 853 fold / min screens.
#[test]
fn v594_settings_title_and_search_share_one_row() {
    for (label, sz) in [
        ("default", egui::vec2(1440.0, 853.0)),
        ("fold853", egui::vec2(853.0, 600.0)),
        ("min", egui::vec2(560.0, 380.0)),
    ] {
        let mut app = headless_app("v594set");
        let ctx = egui::Context::default();
        app.show_settings = true;
        let t = v594_settle(&mut app, &ctx, sz);
        let title = v594_find(&t, "SETTINGS", 0.0, 120.0).unwrap_or_else(|| panic!("{label}: title"));
        let search = v594_find(&t, "search settings\u{2026}", 0.0, 420.0)
            .unwrap_or_else(|| panic!("{label}: search box hint"));
        let all = v594_find(&t, "all", 0.0, 60.0).unwrap_or_else(|| panic!("{label}: all chip"));
        eprintln!(
            "v594 {label}: title y {:.1}..{:.1} search y {:.1}..{:.1} all.top-title.top {:.1}",
            title.min.y,
            title.max.y,
            search.min.y,
            search.max.y,
            all.min.y - title.min.y
        );
        assert!(
            (title.center().y - search.center().y).abs() < 6.0,
            "{label}: title + search share one row ({title:?} vs {search:?})"
        );
        assert!(title.max.x <= search.min.x, "{label}: title and search do not overlap");
        // 2 stacked header bands (title+search, chips) - was 3 (title, search, chips).
        let mut bands: Vec<f32> = Vec::new();
        for r in [title, search, all] {
            if !bands.iter().any(|b| (b - r.center().y).abs() < 6.0) {
                bands.push(r.center().y);
            }
        }
        assert_eq!(bands.len(), 2, "{label}: SETTINGS header = title+search row + chip row: {bands:?}");
        assert!(all.min.y >= search.max.y - 1.0, "{label}: chip row sits under the shared row");
        assert!(
            all.min.y - title.min.y <= 32.0,
            "{label}: header regrew past 2 rows: {:.1}",
            all.min.y - title.min.y
        );
        // every control that was in a merged row is still painted.
        for n in ["all", "GUI", "monitoring", "preview", "projects", "MPE", "MIDI keys", "ports", "automation", "tuning"] {
            assert!(v594_find(&t, n, 0.0, 450.0).is_some(), "{label}: chip {n:?} stays reachable");
        }
    }
}

/// MIDI MONITOR: Clear rides the status row (no lone Clear row), still works,
/// and wraps (never overlaps) when the window is narrow.
#[test]
fn v594_monitor_clear_rides_status_row() {
    let mut app = headless_app("v594mon");
    let ctx = egui::Context::default();
    app.show_midi = true;
    let sz = egui::vec2(1440.0, 853.0);
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 2);
    app.side_wins.monitor = [560.0, 420.0, 760.0, 300.0];
    let t = v594_settle(&mut app, &ctx, sz);
    let status = t
        .iter()
        .find(|(s, _)| s.starts_with("no MIDI source linked"))
        .map(|(_, r)| *r)
        .expect("monitor status line paints");
    let clear = v594_find(&t, "Clear", 540.0, 1400.0).expect("Clear paints");
    eprintln!("v594 monitor: status {status:?} clear {clear:?}");
    assert!(
        (status.center().y - clear.center().y).abs() < 8.0,
        "Clear shares the status row: {status:?} vs {clear:?}"
    );
    assert!(status.max.x <= clear.min.x, "Clear does not overlap the status text");
    // Clear still works (reachable + echoes).
    app.midi_log.push_front(MidiLine {
        ts: "12:34:56".into(),
        type_name: "Note On",
        describe: "C4 vel 100 ch 0".into(),
        raw_hex: "90 3C 64".into(),
    });
    click_pt(&mut app, &ctx, clear.center());
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.midi_log.is_empty(), "Clear still empties the log");
    // narrow: the wrapped row folds (Clear wraps below) but never overlaps.
    app.side_wins.monitor = [560.0, 420.0, 200.0, 300.0];
    let t = v594_settle(&mut app, &ctx, sz);
    let clear = v594_find(&t, "Clear", 540.0, 1400.0).expect("narrow: Clear still painted");
    for (s, r) in &t {
        if s.starts_with("no MIDI source") || s.starts_with("waiting") {
            assert!(!r.intersects(clear.shrink(1.0)), "narrow: status {r:?} overlaps Clear {clear:?}");
        }
    }
}

/// MIDI BINDINGS: search + target combo + bind button share ONE wrapped row
/// under the caption (no separator, no per-control rows); wraps without
/// overlap when narrow.
#[test]
fn v594_bindings_search_combo_bind_share_one_row() {
    let mut app = headless_app("v594bnd");
    let ctx = egui::Context::default();
    app.show_binds = true;
    let sz = egui::vec2(1440.0, 853.0);
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 1);
    app.side_wins.binds = [560.0, 60.0, 760.0, 330.0];
    let t = v594_settle(&mut app, &ctx, sz);
    let cap = v594_find(&t, "project value bindings \u{b7} always linked to the main GUI", 540.0, 1400.0)
        .expect("caption");
    let search = v594_find(&t, "search", 540.0, 1400.0).expect("search label");
    let hint = v594_find(&t, "filter binding target", 540.0, 1400.0).expect("search hint");
    let combo = t
        .iter()
        .find(|(s, _)| s.starts_with("bind to > "))
        .map(|(_, r)| *r)
        .expect("target combo");
    let bind = v594_find(&t, "bind knob\u{2026}", 540.0, 1400.0).expect("bind button");
    let bound = v594_find(&t, "bound controls", 540.0, 1400.0).expect("bound controls caption");
    eprintln!("v594 binds: cap {cap:?} search {search:?} combo {combo:?} bind {bind:?} bound {bound:?}");
    let y0 = search.center().y;
    for r in [search, hint, combo, bind] {
        assert!((r.center().y - y0).abs() < 8.0, "search/combo/bind share one row: {r:?} vs y {y0}");
    }
    assert!(
        hint.max.x <= combo.min.x && combo.max.x <= bind.min.x + 1.0,
        "no overlap in the row: {hint:?} {combo:?} {bind:?}"
    );
    assert!(cap.max.y <= search.min.y + 1.0, "caption above the row");
    assert!(bound.min.y >= bind.max.y - 1.0, "bound-controls caption under the row");
    // header height: caption top -> bound-controls caption top.
    assert!(
        bound.min.y - cap.min.y <= 70.0,
        "binds header regrew: {:.1}",
        bound.min.y - cap.min.y
    );
    // narrow: wraps, never overlaps.
    app.side_wins.binds = [560.0, 60.0, 300.0, 330.0];
    let t = v594_settle(&mut app, &ctx, sz);
    let hdr: Vec<egui::Rect> = ["search", "filter binding target", "bind knob\u{2026}"]
        .iter()
        .filter_map(|n| v594_find(&t, n, 540.0, 1400.0))
        .collect();
    assert!(hdr.len() >= 2, "narrow: header controls still painted: {hdr:?}");
    for (i, a) in hdr.iter().enumerate() {
        for b in hdr.iter().skip(i + 1) {
            assert!(!a.shrink(1.0).intersects(b.shrink(1.0)), "narrow: {a:?} overlaps {b:?}");
        }
    }
}

/// Source pin (concat-split needles): the binds body uses the row-less search
/// (law 6, same widget as the automation manager) and the settings heading is
/// built INSIDE the first wrapped (search) row.
#[test]
fn v594_header_source_shape() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    // v1028 retarget (mirror rule): the binds body's CONTENT moved into
    // `value_binds_inner` when the wrapper adopted kit::floating_scroll (card
    // t_940aba7f); the search-shape contract is asserted on the inner body.
    let b0 = prod.find(concat!("fn value_binds_", "inner(")).expect("binds inner");
    let binds = &prod[b0..b0 + 2500];
    assert!(binds.contains(concat!("target_search_", "inline(ui, \"filter binding target\")")));
    assert!(!binds.contains(concat!("target_search_", "box(")), "no own search row");
    let s0 = prod.find(concat!("fn settings_", "panel(")).expect("settings_panel");
    let s1 = prod.find(concat!("fn settings_", "sect(")).expect("settings_sect");
    let sp = &prod[s0..s1];
    // v1064 retarget (mirror rule): the heading now rides kit::dialog_title.
    let needle = concat!("ui.heading(crate::kit::dialog_title(\"SET", "TINGS\")");
    assert_eq!(sp.matches(needle).count(), 1);
    let h = sp.find(needle).unwrap();
    let r = sp.find("horizontal_wrapped(|ui| {").unwrap();
    assert!(r < h, "the heading is built inside the first wrapped row, not before it");
}
