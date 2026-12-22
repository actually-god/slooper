use super::tests::{frame, headless_app, test_time};
use super::*;

#[test]
fn v1187_drum_commit_allocations_do_not_scale_with_retained_rows() {
    let mut app = headless_app("v1187-drum-allocs");
    let count = |app: &mut App| crate::testing_alloc::allocs_during(|| app.drum_commit());
    let stock = count(&mut app);
    app.drum.ensure_rows(DRUM_MAX_PADS);
    let retained = count(&mut app);

    eprintln!("drum_commit allocations: stock={stock}, retained={retained}");
    assert_eq!(retained, stock, "extra empty rows must not be copied on commit");
}

#[test]
fn v1187_drum_commit_button_stamps_only_sounding_kit_rows() {
    let mut app = headless_app("v1187-drum-mixed");
    let path = app.rack[0].files[0].path.clone();
    let id = app.ensure_asset(&path).expect("load rack kick");
    app.show_rack = false;
    app.show_drums = true;
    app.drum.track = 1;
    app.follow_default = crate::tempo::Follow::Rhythm;
    app.kit_mut(1).truncate(3);
    for pad in &mut app.kit_mut(1)[..2] {
        pad.asset_path = path.to_string_lossy().into_owned();
    }
    app.kit_mut(1)[0].muted = true;
    app.drum.grid[0][0] = 100; // muted, assigned
    app.drum.grid[1][2] = 64;  // audible
    app.drum.grid[1][5] = 127; // audible
    app.drum.grid[2][0] = 100; // unassigned
    app.drum.grid[4][0] = 100; // row retained after pad deletion, not a kit pad
    let step = app.drum.step_samples(app.bar_samples(), app.beats());
    assert!(step > 0);

    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let button = out.shapes.iter().find_map(|cs| match &cs.shape {
        egui::Shape::Text(t) if t.galley.text() == "commit to track" => {
            let p = t.pos + t.galley.rect.center().to_vec2();
            cs.clip_rect.contains(p).then_some(p)
        }
        _ => None,
    }).expect("visible commit to track button");
    out.textures_delta.clear();
    let click = |pressed| egui::Event::PointerButton {
        pos: button, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(button), click(true)]);
    frame(&mut app, &ctx, vec![click(false)]);

    let lanes = &app.arr.tracks[1].lanes;
    assert_eq!(lanes.iter().map(|l| l.clips.len()).sum::<usize>(), 2);
    let hits: Vec<_> = lanes[1].clips.iter().map(|c| (c.asset, c.pos, c.gain, c.follow)).collect();
    assert_eq!(hits, [
        (id as u32, 2 * step, (64.0_f32 / 127.0).powi(2), crate::tempo::Follow::Rhythm),
        (id as u32, 5 * step, 1.0, crate::tempo::Follow::Rhythm),
    ]);
    assert_eq!(app.selected, 1);
    assert_eq!(app.sel_clips, [(1, 1, 0), (1, 1, 1)]);
    assert_eq!(app.status, "drums: 2 hits committed to track 2 (one lane per pad) — 2 hit(s) skipped: pad silent/muted");
}
