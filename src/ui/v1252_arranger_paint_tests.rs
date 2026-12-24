// v1252 (card t_29103735): the arranger Paint tool, driven through the real
// toolbar icon and real lane drags.

/// 100 px = one second; 1/4 snap at 120 bpm = 0.5 s. The painted asset is
/// 0.75 s, so each snapped copy steps 1.0 s.
fn v1252_app(tag: &str) -> (App, egui::Context, usize, u64) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    app.arr.tracks[0].lanes[0].clips.clear();
    app.deselect_clips();
    let sr = app.sample_rate as u64;
    let a = app.assets.len();
    app.assets.push(crate::assets::Asset::audio(
        a as u32, "brush".into(), std::path::PathBuf::new(),
        vec![0.25; (sr * 3 / 4) as usize].into(), false,
    ));
    app.sel_asset = Some(a);
    app.px_per_sec = 100.0;
    app.snap_on = true;
    app.snap_sub = SUBDIVISIONS.iter().position(|(_, n)| *n == "quarter note").expect("quarter row");
    app.main_toolbar_visibility.insert("paint".into(), true);
    // `frame_keys` runs the shortcut pass, which observes undo history every
    // frame as the live app does; the first one seeds the base.
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx, a, sr)
}

fn v1252_click_icon(app: &mut App, ctx: &egui::Context) {
    let icon = toolbar_icon_probe(app, ctx, 1440.0, "Paint").expect("Paint icon");
    assert!(!icon.disabled && icon.vector, "Paint is a live vector icon");
    v1101_toolbar_click(app, ctx, icon.rect.center(), egui::PointerButton::Primary);
}

/// Screen point `secs` into lane `(t, 0)`.
fn v1252_at(app: &App, t: usize, secs: f32) -> egui::Pos2 {
    let r = app.lane_rects.iter().find(|(id, _)| *id == (t, 0)).expect("lane rect").1;
    egui::pos2(r.min.x - app.hscroll + secs * app.px_per_sec, r.center().y + 6.0)
}

/// Press, move through each point, release, then one idle frame.
fn v1252_drag(app: &mut App, ctx: &egui::Context, t: usize, secs: &[f32]) -> egui::CursorIcon {
    let pts: Vec<egui::Pos2> = secs.iter().map(|s| v1252_at(app, t, *s)).collect();
    frame_keys(app, ctx, vec![moved(pts[0]), btn(pts[0], egui::PointerButton::Primary, true)]);
    for p in &pts[1..] {
        frame_keys(app, ctx, vec![moved(*p)]);
    }
    let last = *pts.last().unwrap();
    let cursor = v386_frame_cursor(app, ctx, vec![moved(last)]);
    frame_keys(app, ctx, vec![btn(last, egui::PointerButton::Primary, false)]);
    frame_keys(app, ctx, vec![]);
    cursor
}

fn v1252_starts(app: &App, t: usize, sr: u64) -> Vec<f64> {
    let mut v: Vec<f64> = app.arr.tracks[t].lanes[0]
        .clips
        .iter()
        .map(|c| c.pos as f64 / sr as f64)
        .collect();
    v.sort_by(f64::total_cmp);
    v
}

#[test]
fn v1252_paint_drag_places_back_to_back_copies_as_one_undo_step() {
    let (mut app, ctx, a, sr) = v1252_app("v1252-drag");
    v1252_click_icon(&mut app, &ctx);
    assert!(app.asset_paint, "icon arms Paint");
    let steps = app.hist.undo_len();
    let cursor = v1252_drag(&mut app, &ctx, 0, &[0.2, 0.9, 2.1, 3.4]);
    assert_eq!(app.hist.undo_len(), steps + 1, "the whole stroke commits once");
    assert_eq!(cursor, ROLL_PAINT_CURSOR, "distinct paint cursor");
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0, 2.0, 3.0]);
    assert!(app.arr.tracks[0].lanes[0].clips.iter().all(|c| c.asset == a as u32));
    assert_eq!(app.arr.tracks[0].lanes.len(), 1, "no child lane spawned");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(v1252_starts(&app, 0, sr).is_empty(), "one drag is one undo step");
}

#[test]
fn v1252_paint_click_places_one_and_never_stacks() {
    let (mut app, ctx, a, sr) = v1252_app("v1252-click");
    app.arr.insert(1, 0, Clip::new(a as u32, 2 * sr));
    frame(&mut app, &ctx, vec![]);
    v1252_click_icon(&mut app, &ctx);
    v1252_drag(&mut app, &ctx, 0, &[1.7]);
    assert_eq!(v1252_starts(&app, 0, sr), [1.5], "one copy, in the pressed grid cell");
    // Rightward across the clip at 2.0..2.75 s: the slot that would overlap
    // it is skipped and painting resumes past it.
    v1252_drag(&mut app, &ctx, 1, &[0.1, 4.2]);
    assert_eq!(v1252_starts(&app, 1, sr), [0.0, 1.0, 2.0, 3.0, 4.0]);
    assert_eq!(app.arr.tracks[1].lanes.len(), 1);
    // A press on an existing clip neither stacks, moves nor trims it.
    let before = app.arr.tracks[0].lanes[0].clips.clone();
    v1252_drag(&mut app, &ctx, 0, &[1.8]);
    assert_eq!(app.arr.tracks[0].lanes[0].clips, before, "occupied press changes nothing");
}

#[test]
fn v1252_paint_leftward_and_snap_off_step_by_asset_length() {
    let (mut app, ctx, _, sr) = v1252_app("v1252-free");
    app.snap_on = false;
    v1252_click_icon(&mut app, &ctx);
    v1252_drag(&mut app, &ctx, 0, &[3.0, 1.4]);
    let got = v1252_starts(&app, 0, sr);
    assert_eq!(got.len(), 4, "leftward stroke reaches the slot under the pointer: {got:?}");
    for pair in got.windows(2) {
        assert!((pair[1] - pair[0] - 0.75).abs() < 1e-6, "back to back: {got:?}");
    }
    assert!((got[3] - 3.0).abs() < 0.02, "anchored on the press: {got:?}");
}

#[test]
fn v1252_paint_works_for_midi_and_automation_assets() {
    let (mut app, ctx, _, sr) = v1252_app("v1252-kinds");
    let mut pat = crate::midipat::Pattern::new(120);
    pat.len_ticks = 480; // one beat
    let midi = app.assets.len();
    app.assets.push(crate::assets::Asset::midi(
        midi as u32, "m".into(), std::path::PathBuf::new(), std::sync::Arc::new(pat), false,
    ));
    let auto = app.assets.len();
    let mut curve = crate::assets::Asset::audio(
        auto as u32, "au".into(), std::path::PathBuf::new(), Vec::new().into(), false,
    );
    let body = crate::automation::Automation {
        target: "track.vol".into(),
        len_samples: sr as i64,
        nodes: Vec::new(),
    };
    curve.automation = Some(std::sync::Arc::new(body));
    app.assets.push(curve);
    v1252_click_icon(&mut app, &ctx);
    for (t, k) in [(0, midi), (1, auto)] {
        app.sel_asset = Some(k);
        v1252_drag(&mut app, &ctx, t, &[0.1, 2.2]);
        let clips = &app.arr.tracks[t].lanes[0].clips;
        assert!(clips.len() >= 3 && clips.iter().all(|c| c.asset == k as u32), "{clips:?}");
        let len = app.asset_len(k as u32);
        assert!(clips.windows(2).all(|w| w[0].end(len) <= w[1].pos), "no stacking: {clips:?}");
    }
}

#[test]
fn v1252_paint_escape_icon_and_hiding_turn_it_off() {
    let (mut app, ctx, _, sr) = v1252_app("v1252-off");
    v1252_click_icon(&mut app, &ctx);
    v377_press(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.asset_paint, "Esc disarms");
    v1252_click_icon(&mut app, &ctx);
    v1252_click_icon(&mut app, &ctx);
    assert!(!app.asset_paint, "icon disarms");
    // Off: a lane drag is the ordinary marquee/scrub and places nothing.
    v1252_drag(&mut app, &ctx, 0, &[0.2, 2.5]);
    assert!(v1252_starts(&app, 0, sr).is_empty());
    v1252_click_icon(&mut app, &ctx);
    open_arranger_tool_picker(&mut app, &ctx);
    // "Paint notes" is the row above; the last match is the plain "Paint" row.
    let row = galley_at_last(&mut app, &ctx, "Paint").expect("Paint checklist row");
    click_pt(&mut app, &ctx, row.center());
    assert!(!app.asset_paint, "hiding the icon disarms");
}
