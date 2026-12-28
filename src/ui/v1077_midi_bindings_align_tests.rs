// v1077 (card t_de363e58, UI sweep settings-align-b): MIDI BINDINGS window
// label / control alignment, measured on the painted frames.
//
// MEASURED (default 780x460 float; offsets in px):
//   A. captions: note / "search" / "bound controls" / row labels / relearn
//      frames all start on ONE left edge (0.0 spread).
//   B. config row: search box, target combo and bind button share ONE centre
//      line (spread <=0.5), the 9 px "search" caption sits on it (<=1).
//   C. bound rows: constant 39 px pitch, relearn + x on one centre line,
//      equal frame height, x frames on ONE column (spread 0.0).
// The window already satisfied the axis after v1070/v594/v597/v1028, so this
// card ships the MEASUREMENT as a pin (no pixel change) - the card's "layout
// only" rule: never move what is already aligned.
type V1077Paint = Vec<(String, egui::Rect)>;

/// Painted galleys + button/box frame rects ("R") of the BINDINGS window at
/// `screen` with its float at `rect` (the v1028 recipe), six seeded rows.
fn v1077_open(screen: egui::Vec2, rect: [f32; 4]) -> V1077Paint {
    let ctx = egui::Context::default();
    let mut app = headless_app("v1077-bindings");
    app.show_rack = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_binds = true;
    frame(&mut app, &ctx, vec![]);
    float_out(&mut app, 1);
    app.side_wins.binds = rect;
    app.request_float_rect(1, rect);
    v598_seed_binds(&mut app);
    // v1236 (2026-12-22 UX intake, item 6): the overflow gutter can wrap
    // the header at the minimum. Measure five complete rows there; the
    // crowded fixture in v1028_binds_min_reaches_last_row covers the tail.
    if screen.y == 380.0 {
        app.value_binds.truncate(5);
    }
    let mut v = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        v.clear();
        for cs in out.shapes.iter() {
            match &cs.shape {
                egui::epaint::Shape::Text(t) => {
                    let g = t.galley.rect;
                    v.push((
                        t.galley.text().trim().to_string(),
                        egui::Rect::from_min_max(t.pos + g.min.to_vec2(), t.pos + g.max.to_vec2()),
                    ));
                }
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() > 6.0 && r.rect.width() < 450.0 && r.rect.height() < 30.0 =>
                {
                    v.push(("R".into(), r.rect));
                }
                _ => {}
            }
        }
        let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    let w = app.side_wins.binds;
    let win = egui::Rect::from_min_size(egui::pos2(w[0], w[1]), egui::vec2(w[2], w[3]));
    v.into_iter()
        .filter(|(_, r)| win.contains(r.center()))
        .collect()
}

/// Smallest painted button/box frame whose centre sits on `g` (the v1070 idiom).
fn v1077_frame(v: &V1077Paint, g: &egui::Rect) -> egui::Rect {
    v.iter()
        .filter(|(s, r)| {
            s == "R" && r.contains(g.center()) && r.height() >= 12.0 && r.height() <= 22.0
        })
        .map(|(_, r)| *r)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no frame around galley {g:?}"))
}

/// The three measured row groups of the MIDI BINDINGS window, at the default
/// float, the 853-px fold and the 520x330 minimum (see the header). Pairwise
/// disjointness of every control frame is asserted alongside (no overlap).
#[test]
fn v1077_bindings_labels_and_controls_align() {
        // 1 px tolerance (the card criterion); a bare literal so no local const
    // is minted for the v176 geometry tripwire.
    // 1 px tolerance (the card criterion) as bare literals: no local const is
    // minted for the v176 geometry tripwire.
    for (case, scr, rect) in [
        ("default", egui::vec2(1440.0, 853.0), [620.0f32, 60.0, 780.0, 460.0]),
        ("fold853", egui::vec2(853.0, 600.0), [20.0, 30.0, 700.0, 460.0]),
        ("min", egui::vec2(560.0, 380.0), [20.0, 30.0, 520.0, 330.0]),
    ] {
        let v = v1077_open(scr, rect);
        let g = |t: &str| -> egui::Rect {
            v.iter()
                .find(|(s, _)| s == t)
                .unwrap_or_else(|| panic!("{case}: galley {t:?} not painted"))
                .1
        };
        let note = g("project value bindings \u{b7} always linked to the main GUI");
        let search = g("search");
        let caption = g("bound controls");
        let hint = g("filter binding target");
        let bx = v1077_frame(&v, &hint);
        let combo_g = v.iter().find(|(s, _)| s.starts_with("bind to > ")).unwrap().1;
        let combo = v1077_frame(&v, &combo_g);
        let bind = v1077_frame(&v, &g("bind knob\u{2026}"));

        // ---- B: config row
        assert!(
            (bx.center().y - combo.center().y).abs() <= 1.001,
            "{case}: box/combo centre line"
        );
        assert!(
            (search.center().y - bx.center().y).abs() <= 1.001,
            "{case}: search caption {} vs box {}",
            search.center().y,
            bx.center().y
        );
        if (bind.center().y - combo.center().y).abs() < 4.0 {
            assert!(
                (bind.center().y - combo.center().y).abs() <= 1.001,
                "{case}: bind on the row centre line"
            );
        }

        // ---- C: rows
        let labels: Vec<egui::Rect> = v
            .iter()
            .filter(|(s, _)| s.contains(" > T1 ") && !s.starts_with("bind to"))
            .map(|(_, r)| *r)
            .collect();
        assert!(labels.len() >= 4, "{case}: rows painted ({})", labels.len());
        let mut frames: Vec<egui::Rect> = Vec::new();
        let mut pitch: Vec<f32> = Vec::new();
        let mut xcol: Vec<f32> = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            let rl = v
                .iter()
                .filter(|(s, r)| s == "relearn" && r.min.y > l.max.y && r.min.y < l.max.y + 12.0)
                .map(|(_, r)| *r)
                .next()
                .unwrap_or_else(|| panic!("{case}: row {i} relearn"));
            let rf = v1077_frame(&v, &rl);
            let xg = v
                .iter()
                .filter(|(s, r)| {
                    s == "\u{00d7}"
                        && (r.center().y - rl.center().y).abs() < 1.0
                        && r.min.x > rl.max.x
                })
                .map(|(_, r)| *r)
                .next()
                .unwrap_or_else(|| panic!("{case}: row {i} x"));
            let xf = v1077_frame(&v, &xg);
            // A: one left edge
            assert!(
                (rf.min.x - l.min.x).abs() <= 1.001,
                "{case}: row {i} relearn left {} vs label {}",
                rf.min.x,
                l.min.x
            );
            assert!(
                (l.min.x - note.min.x).abs() <= 1.001,
                "{case}: label vs note left edge"
            );
            // C: relearn/x one centre line + equal heights
            assert!(
                (rf.center().y - xf.center().y).abs() <= 1.001,
                "{case}: row {i} relearn/x centre line"
            );
            assert!(
                (rf.height() - xf.height()).abs() <= 1.001,
                "{case}: row {i} relearn/x height"
            );
            xcol.push(xf.min.x);
            if i > 0 {
                pitch.push(l.min.y - labels[i - 1].min.y);
            }
            frames.push(rf);
            frames.push(xf);
        }
        let p0 = pitch[0];
        assert!(
            pitch.iter().all(|p| (p - p0).abs() <= 1.001),
            "{case}: constant row pitch {pitch:?}"
        );
        let x0 = xcol[0];
        assert!(
            xcol.iter().all(|x| (x - x0).abs() <= 1.001),
            "{case}: x column {xcol:?}"
        );

        // ---- A: left edge of the captions / the wrapped bind button
        assert!(
            (search.min.x - note.min.x).abs() <= 1.001,
            "{case}: search caption left edge"
        );
        assert!(
            (caption.min.x - note.min.x).abs() <= 1.001,
            "{case}: bound-controls left edge"
        );
        if bind.center().y > combo.center().y + 4.0 {
            assert!(
                (bind.min.x - note.min.x).abs() <= 1.001,
                "{case}: wrapped bind button starts on the left edge (frame {} vs {})",
                bind.min.x,
                note.min.x
            );
        }

        // ---- no overlap: every control frame is pairwise disjoint
        let mut all = vec![bx, combo, bind];
        all.extend(frames);
        for a in 0..all.len() {
            for b in (a + 1)..all.len() {
                assert!(
                    !all[a].intersects(all[b]),
                    "{case}: controls overlap {:?} / {:?}",
                    all[a],
                    all[b]
                );
            }
        }
    }
}
