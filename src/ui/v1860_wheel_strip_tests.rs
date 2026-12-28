// v1860 (card t_81b7b400): the roll shows a recorded pitch wheel in the strip
// under the notes and leaves it alone until the user edits it there.

const V1860_CAPTION: &str = "recorded pitch wheel";

/// The open roll with a wheel ride 0 -> 6 -> 0 st (ticks 480, 960, 1440) and
/// one note. Returns the strip's center line and the x of tick 0.
fn v1860_roll(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let c = v52_roll_rig(app, ctx);
    let r = app.piano_roll.as_mut().unwrap();
    r.pat.notes.push(v386_note(60, 0, 1920));
    r.pat.bends = v1860_wheel();
    r.focused = true;
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
    egui::pos2(c.min.x + 58.0, c.max.y - 10.0 - 23.0)
}

fn v1860_wheel() -> Vec<crate::midipat::Bend> {
    [(480, 0.0), (960, 6.0), (1440, 0.0)]
        .map(|(at, st)| crate::midipat::Bend { ch: 2, val: crate::midipat::st_to_bend(st), at })
        .to_vec()
}

fn v1860_pat(app: &App) -> &Pattern {
    &app.piano_roll.as_ref().unwrap().pat
}

/// Strip position of a tick (160 px per beat) and a pitch.
fn v1860_at(o: egui::Pos2, tick: u32, st: f32) -> egui::Pos2 {
    egui::pos2(o.x + tick as f32 / 3.0, o.y - st / 12.0 * (46.0 * 0.42))
}

fn v1860_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    frame_keys(app, ctx, vec![moved(p)]);
    frame_keys(app, ctx, vec![moved(p), btn(p, b, true)]);
    frame_keys(app, ctx, vec![btn(p, b, false)]);
    frame_keys(app, ctx, vec![]);
}

#[test]
fn v1860_wheel_strip_converts_only_when_a_dot_is_dragged() {
    let mut app = headless_app("v1860drag");
    let ctx = egui::Context::default();
    let o = v1860_roll(&mut app, &ctx);
    let shown = |app: &mut App| painted_texts(app, &ctx).iter().any(|t| t.starts_with(V1860_CAPTION));
    assert!(shown(&mut app), "the strip names what it shows");

    // Looking at it, clicking its line and dot, or deleting a note: all kept.
    let dot = v1860_at(o, 1440, 0.0);
    v1860_click(&mut app, &ctx, v1860_at(o, 600, 1.5), egui::PointerButton::Primary);
    v1860_click(&mut app, &ctx, dot, egui::PointerButton::Primary);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![0];
    frame_keys(&mut app, &ctx, v124_tap(egui::Key::Delete));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(v1860_pat(&app).notes.len(), 0, "{}", app.status);
    assert_eq!((v1860_pat(&app).bends.clone(), v1860_pat(&app).bend_segs.len()), (v1860_wheel(), 0));

    // Dragging the last dot turns the wheel into glides on its channel.
    let to = egui::pos2(dot.x + 160.0, dot.y);
    frame_keys(&mut app, &ctx, vec![moved(dot)]);
    frame_keys(&mut app, &ctx, vec![btn(dot, egui::PointerButton::Primary, true)]);
    frame_keys(&mut app, &ctx, vec![moved(to)]);
    frame_keys(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    let p = v1860_pat(&app);
    assert_eq!((p.bends.len(), p.bend_segs.len()), (0, 2));
    assert!(p.bend_segs[1].t1 > 1440 && p.glide_bends.iter().all(|b| b.ch == 2));
    assert!(!shown(&mut app), "now it is the glide strip");

    // One undo brings the recording back.
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v1860_pat(&app).bends.clone(), v1860_pat(&app).bend_segs.len()), (v1860_wheel(), 0));
    assert!(v1860_pat(&app).glide_bends.is_empty());
}

#[test]
fn v1860_wheel_is_deleted_on_request_not_by_a_sweep() {
    let mut app = headless_app("v1860del");
    let ctx = egui::Context::default();
    let o = v1860_roll(&mut app, &ctx);
    let on_line = v1860_at(o, 720, 3.0);

    // A Shift+right-drag across the strip deletes glides, not a recording.
    let (a, b) = (v1860_at(o, 600, 6.0), v1860_at(o, 1300, -6.0));
    frame(&mut app, &ctx, vec![v386_shift(true), moved(a)]);
    frame(&mut app, &ctx, vec![btn(a, egui::PointerButton::Secondary, true)]);
    frame(&mut app, &ctx, vec![moved(b)]);
    frame(&mut app, &ctx, vec![btn(b, egui::PointerButton::Secondary, false)]);
    frame(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(v1860_pat(&app).bends, v1860_wheel());

    // Its menu names it and deletes it.
    v1860_click(&mut app, &ctx, on_line, egui::PointerButton::Secondary);
    click_last(&mut app, &ctx, "Delete recorded wheel (Shift+RMB)");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1860_pat(&app).lane_bends().count(), 0);
    assert_eq!(app.status, "recorded wheel deleted");
    assert_eq!(v1860_pat(&app).notes.len(), 1, "the note stays");
}

#[test]
fn v1860_merging_clips_keeps_curves_glides_and_wheel_apart() {
    use crate::midipat::{BendSeg, NoteBend};
    let mut app = headless_app("v1860merge");
    clear_canvas(&mut app);
    app.backend.engine.set_sample_rate(48_000);
    app.sample_rate = 48_000;
    let mut add = |pos: u64, wheel: bool| {
        let mut p = Pattern::new(120);
        p.len_ticks = 1920;
        p.notes.push(crate::midipat::Note { bend: Some(0), ..v386_note(60, 0, 480) });
        p.note_bends = vec![NoteBend::new([(0.0, 0.0), (1.0, if wheel { 100.0 } else { 200.0 })])];
        if wheel {
            p.bends = v1860_wheel();
        } else {
            p.bend_segs = vec![BendSeg { t0: 960, v0: 0.0, t1: 1440, v1: 3.0, curve: 50.0 }];
            p.bake_bends();
        }
        let id = app.assets.len() as u32;
        let asset = crate::assets::Asset::midi(id, "m".into(), std::path::PathBuf::new(), Arc::new(p), false);
        app.assets.push(asset);
        app.arr.insert(0, 0, crate::arrange::Clip::new(id, pos));
    };
    add(0, true);
    add(96_000, false); // one bar later
    app.sel_clips = vec![(0, 0, 0), (0, 0, 1)];
    app.merge_selection();
    let p = app.assets.last().unwrap().pattern.clone().expect("a MIDI merge");
    let ends: Vec<f32> =
        p.notes.iter().map(|n| p.note_bends[n.bend.expect("keeps its curve") as usize].cents_at(1.0)).collect();
    assert_eq!(ends, [100.0, 200.0]);
    assert_eq!(p.bends, v1860_wheel(), "only the recorded wheel");
    assert_eq!(p.bend_segs, [BendSeg { t0: 2880, v0: 0.0, t1: 3360, v1: 3.0, curve: 50.0 }]);
    assert_eq!(p.glide_bends.first().map(|b| b.at), Some(2880), "and the glide is baked for playback");
}
