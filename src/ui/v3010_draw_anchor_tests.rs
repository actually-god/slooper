// v3010 (card t_a97f1f6f): a pitch stroke in the piano roll starts where the
// button goes down and replaces only the part of the curve it covers. Rigs:
// v1800 (docked roll, canvas point of a tick), v377 (undo).

const V3010_OLD: [(f32, f32); 5] = [(0.0, 0.0), (0.2, 300.0), (0.5, -200.0), (0.8, 400.0), (1.0, 100.0)];

/// Notes 60 (four beats, curved) and 67 (sharing that curve), zoomed in on
/// the middle of note 60. `simple` picks the draw mode.
fn v3010_rig(tag: &str, curve: bool, simple: bool) -> (App, egui::Context) {
    let (mut app, ctx) = v1800_rig(tag, &[(60, 0, 1920), (67, 0, 1920)]);
    app.nb_draw_mode = simple as u8;
    let r = app.piano_roll.as_mut().unwrap();
    if curve {
        r.pat.note_bends = vec![crate::midipat::NoteBend::new(V3010_OLD)];
        for n in &mut r.pat.notes {
            n.bend = Some(0);
        }
        r.pat.bake_bends();
    }
    r.px_per_beat *= 2.0;
    r.scroll_sec = 60.0 / r.pat.bpm as f64;
    app.roll_rebase();
    v1770_click(&mut app, &ctx, "Pitch curve");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

/// Canvas point at note fraction `t`, `cents` off row 60.
fn v3010_at(app: &App, t: f32, cents: f32) -> egui::Pos2 {
    let r = v1780_roll(app);
    let c = r.canvas_rect.unwrap();
    let scroll = (r.scroll_sec * r.pat.bpm as f64 / 60.0) as f32;
    let p = egui::pos2(
        c.min.x + 58.0 + (t * 4.0 - scroll) * r.px_per_beat,
        c.max.y - 10.0 + r.vscroll_px - r.row_h * (60.5 + cents / 100.0),
    );
    assert!(p.x > c.min.x + 58.0 && p.x < c.max.x - 10.0 && p.y > c.min.y + ROLL_RULER_H, "{p:?} on {c:?}");
    p
}

fn v3010_bend(app: &App, note: u8) -> crate::midipat::NoteBend {
    let pat = &v1780_roll(app).pat;
    let n = pat.notes.iter().find(|n| n.note == note).unwrap();
    pat.note_bends[n.bend.expect("a curve") as usize].clone()
}

/// Drag through `pts`, checking before the release that the preview covers
/// exactly the pressed-to-pointer range and the note is not yet changed.
fn v3010_draw(app: &mut App, ctx: &egui::Context, pts: &[(f32, f32)]) {
    let at: Vec<_> = pts.iter().map(|&(t, c)| v3010_at(app, t, c)).collect();
    let before = v1780_roll(app).pat.clone();
    let primary = egui::PointerButton::Primary;
    frame(app, ctx, vec![moved(at[0]), btn(at[0], primary, true)]);
    for p in &at[1..] {
        frame(app, ctx, vec![moved(*p)]);
    }
    let end = *at.last().unwrap();
    let accent = crate::kit::active_palette().accent;
    // `painted_lines` moves the pointer, which would move the pen.
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let near = |p: &egui::Pos2| (p.y - at[0].y).abs() < 120.0;
    let xs: Vec<f32> = out.shapes.iter().filter_map(|cs| match &cs.shape {
        egui::Shape::LineSegment { points, stroke } if stroke.color == accent && points.iter().all(near) => Some(*points),
        _ => None,
    }).flatten().map(|p| p.x).collect();
    let (lo, hi) = (xs.iter().copied().fold(f32::MAX, f32::min), xs.iter().copied().fold(f32::MIN, f32::max));
    let want = (at[0].x.min(end.x), at[0].x.max(end.x));
    assert!((lo - want.0).abs() < 1.0 && (hi - want.1).abs() < 1.0, "preview {lo}..{hi}, drawn {want:?}");
    assert_eq!(v1780_roll(app).pat, before, "nothing is committed before the release");
    frame(app, ctx, vec![btn(end, primary, false)]);
    for _ in 0..25 {
        frame(app, ctx, vec![]);
    }
}

/// `new` goes through `pts` and keeps `old` outside them.
fn v3010_check(new: &crate::midipat::NoteBend, old: &crate::midipat::NoteBend, pts: &[(f32, f32)], what: &str) {
    let mut s = pts.to_vec();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (lo, hi) = (s[0].0, s[s.len() - 1].0);
    // A pixel of rounding and the join at either edge.
    let slack = 0.003;
    for i in 0..=2000 {
        let t = i as f32 / 2000.0;
        if t < lo - slack || t > hi + slack {
            let d = (new.cents_at(t) - old.cents_at(t)).abs();
            assert!(d <= 4.0, "{what}: {d} cents off at {t}, outside {lo}..{hi}: {new:?}");
        }
    }
    for &(t, c) in &s {
        let t = t.clamp(lo + slack, hi - slack);
        let d = (new.cents_at(t) - c).abs();
        assert!(d <= 30.0, "{what}: {d} cents off the stroke at {t}: {new:?}");
    }
}

#[test]
fn v3010_stroke_redraws_only_its_own_range_in_both_directions_and_modes() {
    let old = crate::midipat::NoteBend::new(V3010_OLD);
    for simple in [false, true] {
        for back in [false, true] {
            let what = format!("simple={simple} back={back}");
            let (mut app, ctx) = v3010_rig(&format!("v3010-{simple}-{back}"), true, simple);
            let before = v1780_roll(&app).pat.clone();
            let undo = v1800_undo_len(&app);
            let mut pts = if simple {
                vec![(0.4, 100.0), (0.45, 150.0), (0.5, 200.0), (0.55, 250.0), (0.6, 300.0)]
            } else {
                vec![(0.4, 100.0), (0.45, 200.0), (0.5, 300.0), (0.55, 200.0), (0.6, 100.0)]
            };
            if back {
                pts.reverse();
            }
            // The press has to land on the note, so it starts on the curve.
            pts[0].1 = old.cents_at(pts[0].0);
            v3010_draw(&mut app, &ctx, &pts);
            let new = v3010_bend(&app, 60);
            assert!(app.status.contains("pitch curve on C4"), "{what}: {}", app.status);
            // Simple is one segment: only its two ends are exact.
            let on: &[_] = if simple { &[pts[0], pts[4]] } else { &pts };
            v3010_check(&new, &old, on, &what);
            assert_eq!(v3010_bend(&app, 67), old, "{what}: the note sharing the curve keeps it");
            let strip = |p: &Pattern| p.notes.iter().map(|n| (n.note, n.start, n.len, n.vel)).collect::<Vec<_>>();
            assert_eq!(strip(&v1780_roll(&app).pat), strip(&before), "{what}: notes stay");
            assert_eq!(v1800_undo_len(&app), undo + 1, "{what}: one undo step");
            v377_combo(&mut app, &ctx, egui::Key::Z, false);
            let pat = &v1780_roll(&app).pat;
            assert_eq!((&pat.notes, &pat.note_bends), (&before.notes, &before.note_bends), "{what}: undo");
        }
    }
}

#[test]
fn v3010_stroke_on_a_plain_note_leaves_the_rest_in_tune() {
    for simple in [false, true] {
        let (mut app, ctx) = v3010_rig(&format!("v3010-plain-{simple}"), false, simple);
        // Pressed 3 px above the note's middle: still in tune.
        let px = 300.0 / v1780_roll(&app).row_h;
        v3010_draw(&mut app, &ctx, &[(0.4, px), (0.5, 200.0), (0.6, 400.0)]);
        let new = v3010_bend(&app, 60);
        let flat = crate::midipat::NoteBend::default();
        v3010_check(&new, &flat, &[(0.4, 0.0), (0.5, 200.0), (0.6, 400.0)], "plain");
        assert_eq!(new.cents_at(0.39), 0.0);
        let ends = (new.pts[0].t, new.pts.last().unwrap().t);
        assert_eq!(ends, (0.0, 1.0), "the curve's dots span the note: {new:?}");
        assert!(v1780_roll(&app).pat.notes.iter().any(|n| n.note == 67 && n.bend.is_none()));
    }
}

#[test]
fn v3010_turning_back_shortens_or_flips_the_stroke() {
    let (mut app, ctx) = v3010_rig("v3010-turn", true, false);
    let old = crate::midipat::NoteBend::new(V3010_OLD);
    let c = old.cents_at(0.5);
    // Out to 0.62, back past the press, released at 0.4.
    v3010_draw(&mut app, &ctx, &[(0.5, c), (0.62, 300.0), (0.55, 300.0), (0.45, -400.0), (0.4, -400.0)]);
    let new = v3010_bend(&app, 60);
    v3010_check(&new, &old, &[(0.4, -400.0), (0.45, -400.0), (0.5, c)], "flip");
}

#[test]
fn v3010_full_curve_refuses_a_stroke_without_room_and_changes_nothing() {
    let (mut app, ctx) = v3010_rig("v3010-full", true, false);
    let full = crate::midipat::NoteBend::new((0..16).map(|i| (i as f32 / 15.0, if i % 2 == 0 { 0.0 } else { 90.0 })));
    app.piano_roll.as_mut().unwrap().pat.note_bends[0] = full.clone();
    app.roll_rebase();
    frame(&mut app, &ctx, vec![]);
    let undo = v1800_undo_len(&app);
    // Between two points: nothing is covered, so nothing is freed.
    v3010_draw(&mut app, &ctx, &[(0.475, 45.0), (0.49, 300.0), (0.52, 300.0)]);
    assert!(app.status.contains("no room"), "{}", app.status);
    assert_eq!((v3010_bend(&app, 60), v1800_undo_len(&app)), (full.clone(), undo));
    // Over several points there is room again.
    v3010_draw(&mut app, &ctx, &[(0.4, full.cents_at(0.4)), (0.5, 300.0), (0.65, 0.0)]);
    let new = v3010_bend(&app, 60);
    assert!(new != full && new.pts.len() <= 16, "{} {new:?}", app.status);
    v3010_check(&new, &full, &[(0.4, full.cents_at(0.4)), (0.65, 0.0)], "room");
}
