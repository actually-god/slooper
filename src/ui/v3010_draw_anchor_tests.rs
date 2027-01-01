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

/// Where outside `lo..hi` `new` is furthest from `old`, and by how many
/// cents. Looks closer and closer towards both edges, where a steep part
/// would hide between even steps. 2e-7 of the note is f32 rounding.
fn v3010_moved(new: &crate::midipat::NoteBend, old: &crate::midipat::NoteBend, lo: f32, hi: f32) -> (f32, f32) {
    let even = (0..=4000).map(|i| i as f32 / 4000.0);
    let close = (0..400).flat_map(|i| {
        let d = 2e-7 + 0.1 * (i as f32 / 400.0).powi(4);
        [lo - d, hi + d]
    });
    even.chain(close).filter(|t| (0.0..lo - 1e-7).contains(t) || (*t > hi + 1e-7 && *t <= 1.0))
        .map(|t| (t, (new.cents_at(t) - old.cents_at(t)).abs()))
        .fold((0.0, 0.0), |a, b| if b.1 > a.1 { b } else { a })
}

/// `new` goes through `pts` and keeps `old` outside them.
fn v3010_check(new: &crate::midipat::NoteBend, old: &crate::midipat::NoteBend, pts: &[(f32, f32)], what: &str) {
    let mut s = pts.to_vec();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (lo, hi) = (s[0].0, s[s.len() - 1].0);
    // A join takes this much of the edge inside.
    let slack = 1.1e-3;
    let (t, d) = v3010_moved(new, old, lo, hi);
    assert!(d <= 1.1, "{what}: {d} cents off at {t}, outside {lo}..{hi}: {new:?}");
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

/// Strokes that start and end in the middle of a steep part of the curve,
/// whose remainder is shorter than 1/1000 of the note.
#[test]
fn v3010_stroke_edge_on_a_steep_segment_keeps_the_pitch_outside_it() {
    use crate::midipat::{NBPt, NoteBend};
    for (tag, c) in [("straight", 0.0), ("settle", 2.0), ("rush", -2.0), ("smooth", f32::NAN)] {
        // A 1000 cent jump up around 0.45 and one down around 0.55.
        let len = if c.abs() == 2.0 { 0.02 } else { 0.0016 };
        let c = (!c.is_nan()).then_some(c);
        let old = NoteBend::new([
            NBPt::plain(0.0, 0.0),
            NBPt { t: 0.45 - len / 2.0, cents: 0.0, c: c.map(|_| 0.0) },
            NBPt { t: 0.45 + len / 2.0, cents: 1000.0, c },
            NBPt { t: 0.55 - len / 2.0, cents: 1000.0, c: c.map(|_| 0.0) },
            NBPt { t: 0.55 + len / 2.0, cents: 0.0, c },
            NBPt::plain(1.0, 200.0),
        ]);
        // Where each jump is half done.
        let half = |a: f32, b: f32| {
            let (mut a, mut b) = (a, b);
            let up = old.cents_at(a) < old.cents_at(b);
            for _ in 0..30 {
                let m = 0.5 * (a + b);
                if (old.cents_at(m) < 500.0) == up { a = m } else { b = m }
            }
            0.5 * (a + b)
        };
        let (lo, hi) = (half(0.45 - len / 2.0, 0.45 + len / 2.0), half(0.55 - len / 2.0, 0.55 + len / 2.0));
        let pts = [(lo, 800.0), (0.48, 700.0), (0.5, 600.0), (0.52, 700.0), (hi, 800.0)];
        v3010_all_ways(&format!("steep-{tag}"), &old, &pts, 6);
    }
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

/// Every stroke long enough to see is committed and keeps the rest of the
/// note, whatever the curve, and the result is saved whole.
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
    let mut most = 0;
    for round in 0..300 {
        let (shaped, simple) = (round % 2 == 1, round % 4 > 1);
        let mut nb = NoteBend::new((0..16).map(|i| NBPt {
            t: i as f32 / 15.0, cents: r() * 800.0 - 400.0, c: (shaped && i > 0).then(|| (r() * 4.0 - 2.0).round() / 2.0 + r() * 0.01 - 0.005),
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
            let (t, d) = v3010_moved(&new, &nb, from, to);
            assert!(d <= 1.5, "{d} cents off at {t}, outside {from}..{to}: {nb:?} -> {new:?}");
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
            assert!((a.t - b.t).abs() < 6e-7 && (a.cents - b.cents).abs() < 0.01, "{a:?} {b:?}");
        }
    }
    println!("most {most} points");
    assert!(most > 16, "{most}");
}
