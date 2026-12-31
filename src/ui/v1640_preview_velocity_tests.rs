// v1640 (card t_a0eb8c54): placing, clicking and dragging a roll note
// previews it at the note's own velocity. Piano-strip and sampler-map keys
// have no note behind them and stay at 100.

/// (track, pitch, velocity) of every staged note-on, in track order.
fn v1640_voices(app: &App) -> Vec<(usize, u8, u8)> {
    let mut v: Vec<_> = app
        .backend
        .engine
        .audition_snapshot()
        .iter()
        .flat_map(|r| r.ev.iter().filter(|e| e.1 == 3).map(|e| (r.track, e.3, e.4)))
        .collect();
    v.sort_unstable();
    v
}

fn v1640_route(tag: &str, route: Vec<usize>) {
    let mut app = headless_app(tag);
    app.sample_rate = 44_100; // NULL engine: audition bookkeeping only
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    open_roll_headless(&mut app, &ctx);
    app.snap_on = false;
    app.preview_tracks = route.clone();
    app.preview_piano = route.is_empty(); // v1660: the piano is a pick
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.bpm = 120;
        r.pat.len_ticks = 1920;
        r.px_per_beat = 400.0;
        r.row_h = 9.0;
        r.scroll_sec = 0.0;
        r.vscroll_px = 0.0;
        r.new_vel = 20;
        r.pat.notes = vec![crate::midipat::Note {
            ch: 0,
            note: 24,
            vel: 37,
            press: 0,
            start: 480,
            len: 960,
            bend: None,
        }];
    }
    frame(&mut app, &ctx, vec![]);
    let c = painted_rect(&mut app, &ctx, (22, 22, 26)).expect("canvas");
    let gx0 = c.min.x + 58.0;
    let at = |x: f32, n: i32| egui::pos2(x, c.max.y - 10.0 - n as f32 * 9.0 - 9.0 + 4.0);
    let tracks = if route.is_empty() { vec![crate::audio::AUD_PV] } else { route };
    let check = |app: &App, note: u8, vel: u8, what: &str| {
        let want: Vec<_> = tracks.iter().map(|&t| (t, note, vel)).collect();
        assert_eq!(v1640_voices(app), want, "{tag}: {what} ({})", app.status);
    };
    // Press at the first row, visit the rest with the button held, release.
    let gesture = |app: &mut App, x: f32, rows: &[i32], vel: u8, what: &str| {
        let p = at(x, rows[0]);
        frame(app, &ctx, vec![moved(p), btn(p, egui::PointerButton::Primary, true)]);
        check(app, rows[0] as u8, vel, what);
        for &n in &rows[1..] {
            frame(app, &ctx, vec![moved(at(x + 2.0, n))]);
            check(app, n as u8, vel, what);
        }
        let p = at(x + 2.0, *rows.last().unwrap());
        frame(app, &ctx, vec![btn(p, egui::PointerButton::Primary, false)]);
        for _ in 0..40 {
            frame(app, &ctx, vec![]); // never a double-click with the next press
        }
        // v1630: the audio thread ends a released click itself.
        assert!(!app.backend.engine.audition_active(), "{tag}: {what}: released");
    };

    gesture(&mut app, c.min.x + 20.0, &[26], 100, "piano-strip key");
    gesture(&mut app, gx0 + 600.0, &[24], 37, "click a note");
    gesture(&mut app, gx0 + 600.0, &[24, 22, 23, 30, 24], 37, "drag a note");
    gesture(&mut app, gx0 + 100.0, &[28, 27, 29], 20, "place a note");
    let last = *app.piano_roll.as_ref().unwrap().pat.notes.last().unwrap();
    assert_eq!((last.note, last.vel), (29, 20), "{tag}: stored note");

    app.piano_roll.as_mut().unwrap().new_vel = 55;
    app.piano_roll.as_mut().unwrap().tool = Some(RollTool::Paint);
    gesture(&mut app, gx0 + 100.0, &[33], 55, "paint a note");
}

#[test]
fn v1640_note_preview_uses_note_velocity_default_route() {
    v1640_route("v1640def", vec![]);
}

#[test]
fn v1640_note_preview_uses_note_velocity_one_track() {
    v1640_route("v1640one", vec![0]);
}

#[test]
fn v1640_note_preview_uses_note_velocity_several_tracks() {
    v1640_route("v1640set", vec![0, 2]);
}

#[test]
fn v1640_sampler_map_key_stays_at_100() {
    let (mut app, ctx) = v56_open_sampler_map("v1640smap");
    app.sample_rate = 44_100;
    let (kx, ky, ..) = app.smap().probe.expect("map painted");
    let p = egui::pos2(smap_note_center(kx, 12), ky + 10.0);
    frame(&mut app, &ctx, vec![moved(p)]);
    click_pt(&mut app, &ctx, p);
    assert_eq!(v1640_voices(&app), [(0, 12, 100)], "{}", app.status);
}
