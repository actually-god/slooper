// v1681 (card t_117fa555): piano-roll pitch curvature reaches -2..=+2, so a
// segment can change almost instantly. Drawn trail, playback events and the
// MIDI export lane all read the one law (`automation::warp_wide`).

/// Two-point curve 0 -> 300 cents with curvature `c` on the arriving point.
fn v1681_curve(c: f32) -> crate::midipat::NoteBend {
    crate::midipat::NoteBend::new(vec![
        crate::midipat::NBPt::plain(0.0, 0.0),
        crate::midipat::NBPt::shaped(1.0, 300.0, c),
    ])
}

/// Exported bend value in semitones holding at `tick`.
fn v1681_export_st(pat: &crate::midipat::Pattern, tick: u32) -> f32 {
    let lane = pat.bake_bends_for_export();
    let val = lane.iter().rfind(|b| b.at <= tick).map_or(8192, |b| b.val);
    (val as f32 - 8192.0) / 8191.0 * crate::midipat::BEND_FULL_ST
}

/// Played bend value in semitones holding at `sample`.
fn v1681_played_st(pat: &crate::midipat::Pattern, sample: u64) -> f32 {
    crate::audio::pattern_curve_events(pat, 48_000)
        .iter()
        .rfind(|e| e.0 <= sample)
        .map_or(0.0, |e| crate::audio::curve_st(e.3, e.4))
}

/// Highest and lowest painted trail height between `x_lo` and `x_hi`, in cents.
fn v1681_trail_cents(app: &mut App, ctx: &egui::Context, x_lo: f32, x_hi: f32) -> Vec<f32> {
    let (from, to) = {
        let r = app.piano_roll.as_ref().unwrap();
        (r.nb_pts[0].2, r.nb_pts[1].2)
    };
    painted_lines(app, ctx)
        .iter()
        .filter(|(_, col)| *col == COL_ROLL_SEL)
        .flat_map(|(p, _)| p.iter())
        .filter(|p| p.x >= x_lo - 0.01 && p.x <= x_hi + 0.01)
        .map(|p| (from.y - p.y) / (from.y - to.y) * 300.0)
        .collect()
}

fn v1681_wheel(app: &mut App, ctx: &egui::Context, at: egui::Pos2, dir: f32, notches: usize) {
    for _ in 0..notches {
        frame(
            app,
            ctx,
            vec![
                moved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, dir),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn v1681_curve_range_extremes_change_within_one_percent() {
    let up = v1681_curve(2.0);
    assert!(up.cents_at(0.01) >= 0.95 * 300.0, "+2 at 1%: {}", up.cents_at(0.01));
    assert_eq!(up.cents_at(0.0), 0.0);
    let down = v1681_curve(-2.0);
    assert!(down.cents_at(0.99) <= 0.05 * 300.0, "-2 at 99%: {}", down.cents_at(0.99));
    assert_eq!(down.cents_at(1.0), 300.0);
    // The growth past 1 is geometric and monotone, with no step at |c| = 1.
    let mid: Vec<f32> = [1.0, 1.001, 1.25, 1.5, 1.75, 2.0]
        .iter()
        .map(|&c| v1681_curve(c).cents_at(0.05))
        .collect();
    assert!((mid[1] - mid[0]).abs() < 0.5, "continuous at 1: {mid:?}");
    assert!(mid.windows(2).all(|w| w[1] > w[0]), "steeper with c: {mid:?}");
}

#[test]
fn v1681_curve_range_inner_amounts_evaluate_bit_identical() {
    for i in -100..=100 {
        let c = i as f32 / 100.0;
        for j in 0..=200 {
            let u = j as f32 / 200.0;
            let old = if c >= 0.0 {
                1.0 - (1.0 - u).powf(1.0 + 2.0 * c)
            } else {
                u.powf(1.0 - 2.0 * c)
            };
            let got = crate::automation::warp_wide(c, u);
            assert_eq!(got.to_bits(), old.to_bits(), "c={c} u={u}");
        }
    }
    // Automation keeps the old range.
    for (wide, edge) in [(2.0f32, 1.0f32), (-2.0, -1.0)] {
        let (a, b) = (crate::automation::warp(wide, 0.3), crate::automation::warp(edge, 0.3));
        assert_eq!(a.to_bits(), b.to_bits(), "automation clamps {wide}");
    }
}

#[test]
fn v1681_curve_range_wheel_drawn_played_and_exported_agree() {
    let mut app = headless_app("v1681wheel");
    let ctx = egui::Context::default();
    v105_curve_rig(&mut app, &ctx);
    let dot = app.piano_roll.as_ref().unwrap().nb_pts[1].2;
    let x0 = app.piano_roll.as_ref().unwrap().nb_pts[0].2.x;
    let one_percent = (dot.x - x0) * 0.01;
    let shape = |app: &App| app.piano_roll.as_ref().unwrap().pat.note_bends[0].pts[1].c;

    v1681_wheel(&mut app, &ctx, dot, 1.0, 20);
    assert_eq!(shape(&app), Some(2.0), "wheel reaches +2: {}", app.status);
    let drawn = v1681_trail_cents(&mut app, &ctx, x0, x0 + one_percent + 3.0);
    assert!(drawn.iter().any(|&c| c >= 0.95 * 300.0), "drawn +2 jumps at once: {drawn:?}");
    let pat = app.piano_roll.as_ref().unwrap().pat.clone();
    assert!(v1681_played_st(&pat, 240) >= 0.95 * 3.0, "played +2: {}", v1681_played_st(&pat, 240));
    // 1% of 480 ticks is 4.8; the lane holds one value per tick.
    assert!(v1681_export_st(&pat, 4) >= 0.95 * 3.0, "export +2: {}", v1681_export_st(&pat, 4));

    v1681_wheel(&mut app, &ctx, dot, -1.0, 40);
    assert_eq!(shape(&app), Some(-2.0), "wheel reaches -2: {}", app.status);
    let early = v1681_trail_cents(&mut app, &ctx, x0, dot.x - one_percent - 0.5);
    assert!(!early.is_empty(), "trail painted");
    assert!(early.iter().all(|&c| c <= 0.05 * 300.0), "drawn -2 stays flat: {early:?}");
    let end = v1681_trail_cents(&mut app, &ctx, dot.x, dot.x);
    assert!(end.iter().any(|&c| c >= 0.95 * 300.0), "drawn -2 reaches the end node: {end:?}");
    let pat = app.piano_roll.as_ref().unwrap().pat.clone();
    assert!(v1681_played_st(&pat, 23_760) <= 0.05 * 3.0, "played -2 at 99%");
    assert!(v1681_played_st(&pat, 23_999) >= 0.95 * 3.0, "played -2 arrives: {}", v1681_played_st(&pat, 23_999));
    assert!(v1681_export_st(&pat, 475) <= 0.05 * 3.0, "export -2 at 99%: {}", v1681_export_st(&pat, 475));
    assert!(v1681_export_st(&pat, 479) >= 0.95 * 3.0, "export -2 arrives: {}", v1681_export_st(&pat, 479));
    assert_eq!(v1681_export_st(&pat, 480), 0.0, "bend handed back at the note end");
}

#[test]
fn v1681_curve_range_amounts_above_one_survive_save_and_reload() {
    for c in [1.0f32, 1.7, 2.0, -1.3, -2.0] {
        let mut p = crate::midipat::Pattern::new(120);
        p.note_bends.push(v1681_curve(c));
        p.notes.push(crate::midipat::Note {
            ch: 0,
            note: 60,
            vel: 100,
            press: 0,
            start: 0,
            len: 480,
            bend: Some(0),
        });
        let f = std::env::temp_dir().join(format!("sp-v1681rt-{}.mid", std::process::id()));
        p.save_mid(&f).unwrap();
        let q = crate::midipat::Pattern::load_mid(&f).unwrap();
        std::fs::remove_file(&f).ok();
        let nb = &q.note_bends[q.notes[0].bend.expect("curve re-linked") as usize];
        assert_eq!(nb.pts[1].c, Some(c), "amount survives reload");
        assert_eq!(q.bake_bends_for_export(), p.bake_bends_for_export(), "re-export of c={c}");
    }
}
