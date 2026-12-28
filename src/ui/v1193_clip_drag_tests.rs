use super::*;
use super::tests::frame;

fn check_drag(target_track: usize, tag: &str) {
    let mut app = headless_app(tag);
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.show_master = false;
    let ctx = egui::Context::default();
    let path = app.rack[0].files[0].path.clone();
    let asset = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    let source = (0, 0, 0);
    let destination = (target_track, 1, 1);
    app.arr.insert(0, 0, Clip::new(asset, 0));
    app.arr.add_lane(target_track);
    app.arr.insert(target_track, 1, Clip::new(asset, 48_000));
    app.select_one(source);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);

    let point = |track, lane| {
        let rect = app.lane_rects.iter()
            .find_map(|(id, rect)| (*id == (track, lane)).then_some(rect))
            .expect("painted lane");
        egui::pos2(rect.min.x + 240.0, rect.center().y)
    };
    let from = point(0, 0);
    let to = point(target_track, 1);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    frame(&mut app, &ctx, vec![button(from, true)]);
    assert_eq!(app.sel_clips, [source]);
    assert_eq!(app.sel_anchor, Some(source));
    assert!(app.drag_clip.is_some(), "press inside the source clip must arm the drag");
    let storage = app.sel_clips.as_ptr();

    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    assert!(app.arr.tracks[0].lanes[0].clips.is_empty());
    assert_eq!(app.arr.tracks[target_track].lanes[1].clips[1].asset, asset);
    assert_eq!(app.sel_clips, [destination]);
    assert_eq!(app.sel_anchor, Some(destination));
    let &(t, lane, index, _, _) = &app.drag_clip.as_ref().expect("drag still held").items[0];
    assert_eq!((t, lane, index), destination);
    assert_eq!(app.sel_clips.as_ptr(), storage, "relocation must reuse selection storage");

    frame(&mut app, &ctx, vec![button(to, false)]);
    assert!(app.drag_clip.is_none(), "release ends the move");
    assert_eq!(app.sel_clips, [destination]);
}

#[test]
fn v1193_in_track_clip_drag_keeps_selection_storage() {
    check_drag(0, "v1193-in-track");
}

#[test]
fn v1193_cross_track_clip_drag_keeps_selection_storage() {
    check_drag(1, "v1193-cross-track");
}
