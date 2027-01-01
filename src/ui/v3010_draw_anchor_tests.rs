// v3010 (card t_a97f1f6f): a pitch stroke in the piano roll starts where the
// button goes down and replaces only the part of the curve it covers. Rigs:
// v1800 (docked roll, canvas point of a tick), v377 (undo).

const V3010_OLD: [(f32, f32); 5] = [(0.0, 0.0), (0.2, 300.0), (0.5, -200.0), (0.8, 400.0), (1.0, 100.0)];

/// Notes 60 (four beats, curved) and 67 (sharing that curve), zoomed in on
/// the middle of note 60. `simple` picks the draw mode.
fn v3010_rig(tag: &str, curve: Option<&crate::midipat::NoteBend>, simple: bool) -> (App, egui::Context) {
    let (mut app, ctx) = v1800_rig(tag, &[(60, 0, 1920), (67, 0, 1920)]);
    app.nb_draw_mode = simple as u8;
    let r = app.piano_roll.as_mut().unwrap();
    if let Some(nb) = curve {
        r.pat.note_bends = vec![nb.clone()];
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
    // A join takes one file step inside the edge.
    let slack = 1.1e-3;
    for i in 0..=2000 {
        let t = i as f32 / 2000.0;
        if t < lo || t > hi {
            let d = (new.cents_at(t) - old.cents_at(t)).abs();
            assert!(d <= 4.0, "{what}: {d} cents off at {t}, outside {lo}..{hi}: {new:?}");
        }
    }
    for &(t, c) in &s {
        let d = (-4..=4).map(|k| (t + slack * k as f32 / 4.0).clamp(lo, hi))
            .map(|t| (new.cents_at(t) - c).abs()).fold(f32::MAX, f32::min);
        assert!(d <= 15.0, "{what}: {d} cents off the stroke at {t}: {new:?}");
    }
}

/// Draw `pts` on `old` in both modes and directions, then undo. The first
/// pressed point has to land on the note, so it starts on the curve.
fn v3010_all_ways(tag: &str, old: &crate::midipat::NoteBend, pts: &[(f32, f32)], min_points: usize) {
    for simple in [false, true] {
        for back in [false, true] {
            let what = format!("{tag} simple={simple} back={back}");
            let (mut app, ctx) = v3010_rig(&format!("v3010-{tag}-{simple}-{back}"), Some(old), simple);
            let before = v1780_roll(&app).pat.clone();
            let undo = v1800_undo_len(&app);
            let mut pts = pts.to_vec();
            if back {
                pts.reverse();
            }
            pts[0].1 = old.cents_at(pts[0].0);
            v3010_draw(&mut app, &ctx, &pts);
            let new = v3010_bend(&app, 60);
            assert!(app.status.contains("pitch curve on C4"), "{what}: {}", app.status);
            assert!(new != *old && new.pts.len() >= min_points, "{what}: {new:?}");
            // Simple is one segment: only its two ends are exact.
            let on: &[_] = if simple { &[pts[0], pts[pts.len() - 1]] } else { &pts };
            v3010_check(&new, old, on, &what);
            assert_eq!(v3010_bend(&app, 67), *old, "{what}: the note sharing the curve keeps it");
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
fn v3010_stroke_redraws_only_its_own_range_in_both_directions_and_modes() {
    let pts = [(0.4, 100.0), (0.45, 200.0), (0.5, 300.0), (0.55, 200.0), (0.6, 100.0)];
    v3010_all_ways("range", &crate::midipat::NoteBend::new(V3010_OLD), &pts, 5);
}

/// 16 points was the most a curve could hold.
#[test]
fn v3010_sixteen_point_curve_takes_a_redraw_and_keeps_the_rest() {
    for (tag, c) in [("smooth", None), ("shaped", Some(0.5))] {
        let old = crate::midipat::NoteBend::new((0..16).map(|i| crate::midipat::NBPt {
            t: i as f32 / 15.0,
            cents: if i % 2 == 0 { 0.0 } else { 90.0 },
            c: c.filter(|_| i > 0),
        }));
        assert_eq!(old.pts.len(), 16);
        // Between two of its points, where no old point makes room. The ends
        // are more than 4 px off the curve, so a release there is not on it.
        let pts = [(0.475, 200.0), (0.49, 250.0), (0.505, 300.0), (0.525, 150.0)];
        v3010_all_ways(&format!("between-{tag}"), &old, &pts, 18);
        // Over several of them.
        v3010_all_ways(&format!("over-{tag}"), &old, &[(0.4, 100.0), (0.5, 300.0), (0.65, 0.0)], 14);
    }
}

#[test]
fn v3010_stroke_on_a_plain_note_leaves_the_rest_in_tune() {
    for simple in [false, true] {
        let (mut app, ctx) = v3010_rig(&format!("v3010-plain-{simple}"), None, simple);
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
    let old = crate::midipat::NoteBend::new(V3010_OLD);
    let (mut app, ctx) = v3010_rig("v3010-turn", Some(&old), false);
    let c = old.cents_at(0.5);
    // Out to 0.62, back past the press, released at 0.4.
    v3010_draw(&mut app, &ctx, &[(0.5, c), (0.62, 300.0), (0.55, 300.0), (0.45, -400.0), (0.4, -400.0)]);
    let new = v3010_bend(&app, 60);
    v3010_check(&new, &old, &[(0.4, -400.0), (0.45, -400.0), (0.5, c)], "flip");
}

/// Every stroke long enough to see is committed, whatever the curve, and one
/// that grew past 16 points is saved whole.
#[test]
fn v3010_repeated_redraws_always_commit_and_are_saved_whole() {
    use crate::midipat::{NBPt, NoteBend};
    let mut s = 12345u64;
    let mut r = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / 16777216.0
    };
    let (mut most, mut rough, mut total) = (0, 0, 0);
    for round in 0..300 {
        let (shaped, simple) = (round % 2 == 1, round % 4 > 1);
        let mut nb = NoteBend::new((0..16).map(|i| NBPt {
            t: i as f32 / 15.0, cents: r() * 800.0 - 400.0, c: (shaped && i > 0).then(|| r() * 2.0 - 1.0),
        }));
        for _ in 0..8 {
            let (from, step) = (r() * 0.9, 0.001 + r() * 0.009);
            let mut live = vec![(from, nb.cents_at(from))];
            let mut c = live[0].1;
            for k in 1..=10 {
                c = (c + r() * 120.0 - 60.0).clamp(-2400.0, 2400.0);
                live.push((from + step * k as f32, c));
            }
            let (new, _, _) = pitch_stroke::redraw(Some(&nb), &live, None, simple, 0.11)
                .unwrap_or_else(|why| panic!("{why}: {live:?} on {nb:?}"));
            let to = live[10].0;
            // Steep pieces under two file steps may be off; nothing else.
            let off = (0..=4000).map(|k| k as f32 / 4000.0)
                .filter(|u| *u < from - 1.1e-3 || *u > to + 1.1e-3)
                .filter(|&u| (new.cents_at(u) - nb.cents_at(u)).abs() > 4.5).count();
            assert!(off <= 16, "{off}/4000 of the note changed outside {from}..{to}: {nb:?} -> {new:?}");
            rough += (off > 0) as u32;
            total += 1;
            nb = new;
        }
        most = most.max(nb.pts.len());
        let mut p = Pattern::new(120);
        p.notes.push(crate::midipat::Note { bend: Some(0), ..v386_note(60, 0, 1920) });
        p.note_bends.push(nb.clone());
        let f = std::env::temp_dir().join(format!("sp-v3010-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = Pattern::load_mid(&f).unwrap();
        std::fs::remove_file(&f).ok();
        let got = &q.note_bends[q.notes[0].bend.expect("curve") as usize];
        assert_eq!(got.pts.len(), nb.pts.len());
        for (a, b) in got.pts.iter().zip(&nb.pts) {
            assert!((a.t - b.t).abs() < 6e-4 && (a.cents - b.cents).abs() < 0.01, "{a:?} {b:?}");
        }
    }
    println!("most {most} points, {rough} of {total} strokes with a steep piece off");
    assert!(most > 16 && rough * 20 < total, "{most} {rough}/{total}");
}
