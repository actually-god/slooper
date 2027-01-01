// v3520 (card t_cc7e860b): a read-only track keeps its clips. Every pin runs
// the same edit twice: with the flag on nothing changes and the status line
// says why, with it off the edit works. So no pin passes on a dead gesture.

use crate::mcp::testkit::{is_error, structured};

/// Track 1: clips at 0.0, just past 1.5, and at 3.0 s (0.75 s each), plus an
/// empty child lane. Track 2: one clip at 1.5 s. Snap is 0.5 s.
fn v3520_app(tag: &str) -> (App, egui::Context, u64) {
    let (mut app, ctx, sr) = v1275_app(tag);
    app.arr.tracks[0].lanes[0].clips[1].pos += 200;
    app.arr.add_lane(0);
    app.selected = 0;
    app.last_click_track = Some(0);
    (app, ctx, sr)
}

/// Run `edit` on track 1 with the flag on, then off.
fn v3520_twice(
    app: &mut App,
    ctx: &egui::Context,
    what: &str,
    mut edit: impl FnMut(&mut App, &egui::Context),
) {
    let base = app.arr.clone();
    for on in [true, false] {
        app.arr = base.clone();
        app.arr.tracks[0].read_only = on;
        app.cancel_grid_gestures();
        app.sel_clips.clear();
        app.sel_anchor = None;
        app.status.clear();
        for _ in 0..3 {
            frame_keys(app, ctx, vec![]);
        }
        edit(app, ctx);
        let same = app.arr.tracks[0].lanes == base.tracks[0].lanes;
        assert_eq!(same, on, "{what}, read-only {on}: {}", app.status);
        assert_eq!(app.arr.tracks[0].read_only, on, "{what} keeps the flag");
        if on {
            assert!(app.status.contains("read-only"), "{what} says why: {:?}", app.status);
        }
    }
    app.arr = base;
}

#[test]
fn v3520_pointer_edits_leave_a_read_only_track_alone() {
    let (mut app, ctx, _) = v3520_app("v3520-pointer");
    v3520_twice(&mut app, &ctx, "drag a clip", |app, ctx| {
        v1252_drag(app, ctx, 0, &[3.3, 3.9, 4.8]);
    });
    v3520_twice(&mut app, &ctx, "trim an edge", |app, ctx| {
        v1252_drag(app, ctx, 0, &[3.74, 3.6, 3.2]);
    });
    v3520_twice(&mut app, &ctx, "drag in from another track", |app, ctx| {
        let (from, to) = (v1252_at(app, 1, 1.8), v1252_at(app, 0, 1.8));
        frame_keys(app, ctx, vec![moved(from), btn(from, egui::PointerButton::Primary, true)]);
        frame_keys(app, ctx, vec![moved(from + egui::vec2(12.0, 0.0))]);
        frame_keys(app, ctx, vec![moved(to)]);
        frame_keys(app, ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    });
    v3520_twice(&mut app, &ctx, "drag a group over it", |app, ctx| {
        app.sel_clips = vec![(1, 0, 0), (2, 0, 0)];
        let a = app.sel_asset.unwrap() as u32;
        app.arr.tracks[2].lanes[0].clips = vec![Clip::new(a, 0)];
        frame_keys(app, ctx, vec![]);
        let (from, to) = (v1252_at(app, 1, 1.8), v1252_at(app, 0, 1.8));
        frame_keys(app, ctx, vec![moved(from), btn(from, egui::PointerButton::Primary, true)]);
        frame_keys(app, ctx, vec![moved(from + egui::vec2(12.0, 0.0))]);
        frame_keys(app, ctx, vec![moved(to)]);
        frame_keys(app, ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    });
    v3520_twice(&mut app, &ctx, "paint", |app, ctx| {
        app.asset_paint = true;
        v1252_drag(app, ctx, 0, &[5.1, 6.0, 7.2]);
        app.asset_paint = false;
    });
    v3520_twice(&mut app, &ctx, "sweep delete", |app, ctx| {
        let path = [v1252_at(app, 0, 1.0), v1252_at(app, 0, 0.3)];
        v1311_drag(app, ctx, &path);
    });
    v3520_twice(&mut app, &ctx, "rack drop", |app, ctx| {
        let (off, on) = (egui::pos2(4.0, 840.0), v1252_at(app, 0, 5.2));
        frame_keys(app, ctx, vec![moved(off), btn(off, egui::PointerButton::Primary, true)]);
        egui::DragAndDrop::set_payload(ctx, app.sel_asset.unwrap());
        frame_keys(app, ctx, vec![moved(on)]);
        frame_keys(app, ctx, vec![moved(on)]);
        frame_keys(app, ctx, vec![btn(on, egui::PointerButton::Primary, false)]);
    });
    let dir = std::env::temp_dir().join("sp-uity-v3520-pointer").join("in");
    let wav = write_test_wav(&dir, "zap.wav", 24_000, 0.2);
    v3520_twice(&mut app, &ctx, "file drop", |app, ctx| {
        let p = v1252_at(app, 0, 5.2);
        frame_files(app, ctx, vec![moved(p)], vec![wav.clone()]);
        frame(app, ctx, vec![moved(p)]);
    });
}

#[test]
fn v3520_commands_leave_a_read_only_track_alone() {
    let (mut app, ctx, sr) = v3520_app("v3520-commands");
    let slot = |app: &mut App, ids: &[usize], a: MidiAction| {
        app.sel_clips = ids.iter().map(|&c| (0, 0, c)).collect();
        app.fire_midi_action(a);
    };
    v3520_twice(&mut app, &ctx, "delete", |app, _| slot(app, &[0], MidiAction::DeleteSelection));
    v3520_twice(&mut app, &ctx, "cut", |app, _| slot(app, &[0], MidiAction::CutClips));
    v3520_twice(&mut app, &ctx, "cut leaves the clipboard", |app, _| {
        app.clipboard = None;
        slot(app, &[0], MidiAction::CutClips);
        assert_eq!(app.clipboard.is_none(), app.arr.tracks[0].read_only);
    });
    v3520_twice(&mut app, &ctx, "merge", |app, _| slot(app, &[0, 2], MidiAction::MergeSelection));
    v3520_twice(&mut app, &ctx, "duplicate", |app, _| slot(app, &[0], MidiAction::DuplicateSelection));
    v3520_twice(&mut app, &ctx, "nudge", |app, _| slot(app, &[2], MidiAction::NudgeRight));
    v3520_twice(&mut app, &ctx, "clear", |app, _| slot(app, &[], MidiAction::ClearSelected));
    v3520_twice(&mut app, &ctx, "clear by track", |app, _| slot(app, &[], MidiAction::ClearLoop(0)));
    v3520_twice(&mut app, &ctx, "split", |app, _| {
        app.backend.engine.seek_to(sr / 4);
        slot(app, &[0], MidiAction::SplitSelection);
    });
    v3520_twice(&mut app, &ctx, "paste", |app, _| {
        app.sel_clips = vec![(1, 0, 0)];
        app.clipboard_copy();
        app.last_click_track = Some(0);
        app.fire_midi_action(MidiAction::PasteClips);
    });
    v3520_twice(&mut app, &ctx, "quantize", |app, _| {
        app.sel_clips = vec![(0, 0, 1)];
        app.quantize_clips();
    });
    v3520_twice(&mut app, &ctx, "color", |app, _| {
        app.sel_clips = vec![(0, 0, 0)];
        app.color_selection(Some(2));
    });
    v3520_twice(&mut app, &ctx, "follow", |app, _| {
        app.sel_clips = vec![(0, 0, 0)];
        app.follow_selection(crate::tempo::Follow::Rhythm);
    });
    v3520_twice(&mut app, &ctx, "place asset", |app, _| app.place_selected_asset());
    v3520_twice(&mut app, &ctx, "add lane", |app, _| app.add_child_lane(0));
    v3520_twice(&mut app, &ctx, "remove lane", |app, _| app.request_lane_removal(0));
    v3520_twice(&mut app, &ctx, "drum commit", |app, _| {
        let hit = app.rack[0].files[0].path.clone();
        app.drum.track = 0;
        app.kit_mut(0)[0].asset_path = hit.to_string_lossy().into_owned();
        app.drum.grid[0][0] = 127;
        app.drum_commit();
    });
    // A selection that reaches onto a read-only track changes nothing at all.
    app.arr.tracks[0].read_only = true;
    let was = app.arr.clone();
    app.sel_clips = vec![(0, 0, 0), (1, 0, 0)];
    app.fire_midi_action(MidiAction::DeleteSelection);
    assert_eq!(app.arr, was, "{}", app.status);
    app.sel_clips = vec![(1, 0, 0)];
    app.fire_midi_action(MidiAction::DeleteSelection);
    assert!(app.arr.tracks[1].lanes[0].clips.is_empty(), "other tracks stay editable");
}

#[test]
fn v3520_clip_menu_and_clip_row_leave_a_read_only_track_alone() {
    let (mut app, ctx, _) = v3520_app("v3520-menu");
    v3520_twice(&mut app, &ctx, "menu: move to track", |app, ctx| {
        let p = v1252_at(app, 0, 3.3);
        rmb(app, ctx, p);
        for item in ["Move to track", "Track 3", "lane 1 (parent)"] {
            let at = galley_at_last(app, ctx, item).unwrap_or_else(|| panic!("{item}")).center();
            click_pt(app, ctx, at);
            frame(app, ctx, vec![]);
        }
        egui::Popup::close_all(ctx);
    });
    v3520_twice(&mut app, &ctx, "menu: clear", |app, ctx| {
        let p = v1252_at(app, 0, 5.3);
        rmb(app, ctx, p);
        click_last(app, ctx, "Clear this track's clips");
    });
    app.arr.tracks[0].lanes[0].clips[2].gain = 0.5;
    v3520_twice(&mut app, &ctx, "clip row: reset", |app, ctx| {
        app.select_one((0, 0, 2));
        frame(app, ctx, vec![]);
        let reset = galley_centers(app, ctx, "reset", true)[0];
        click_pt(app, ctx, reset);
    });
    // A MIDI clip shows its own fades.
    let mut pat = crate::midipat::Pattern::new(120);
    pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 480, bend: None });
    let k = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::midi(k, "notes".into(), std::path::PathBuf::new(), Arc::new(pat), false));
    app.arr.tracks[0].lanes[0].clips[2] = Clip::new(k, 3 * 48_000);
    for slider in ["gain", "fade in", "fade out"] {
    v3520_twice(&mut app, &ctx, &format!("clip row: {slider}"), |app, ctx| {
        app.select_one((0, 0, 2));
        frame(app, ctx, vec![]);
        let label = galley_centers(app, ctx, slider, true)[0];
        let from = label - egui::vec2(140.0, 0.0);
        frame_keys(app, ctx, vec![moved(from), btn(from, egui::PointerButton::Primary, true)]);
        frame_keys(app, ctx, vec![moved(from + egui::vec2(20.0, 0.0))]);
        frame_keys(app, ctx, vec![btn(from + egui::vec2(20.0, 0.0), egui::PointerButton::Primary, false)]);
    });
    }
}

/// The menu sits on lane 1 and removes lane 2 before it was drawn: this
/// crashed the app.
#[test]
fn v3520_menu_clear_on_a_track_with_a_child_lane_does_not_crash() {
    let (mut app, ctx, _) = v3520_app("v3520-child");
    assert_eq!(app.arr.tracks[0].lanes.len(), 2);
    let p = v1252_at(&app, 0, 5.3);
    rmb(&mut app, &ctx, p);
    click_last(&mut app, &ctx, "Clear this track's clips");
    assert_eq!(app.arr.tracks[0].lanes.len(), 1);
    assert!(app.arr.tracks[0].lanes[0].clips.is_empty());
}

/// The dots of an automation clip in the lane are handles too.
#[test]
fn v3520_lane_curve_edits_leave_a_read_only_track_alone() {
    let (mut app, ctx, sr) = v3520_app("v3520-curve");
    let k = v115_curve(&mut app, "v3520-curve", "track.vol", 0, 0) as usize;
    app.arr.tracks[0].lanes[0].clips.clear();
    app.arr.tracks[0].lanes[0].clips.push(Clip::new(k as u32, 5 * sr));
    let node = |t| crate::automation::Node { t, v: 1.0, c: 0.0 };
    let curve = crate::automation::Automation {
        target: "track.vol".into(),
        len_samples: 2 * sr as i64,
        nodes: vec![node(0), node(sr as i64), node(2 * sr as i64)],
    };
    for on in [true, false] {
        for what in ["add a point", "drag a dot", "remove a dot", "bend with the wheel"] {
            app.assets[k].set_curve(Arc::new(curve.clone()));
            app.arr.tracks[0].read_only = on;
            app.cancel_grid_gestures();
            for _ in 0..30 {
                frame_keys(&mut app, &ctx, vec![]);
            }
            let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, 0)).expect("lane").1;
            let (x0, sr, px) = (lane.min.x - app.hscroll, sr as f64, app.px_per_sec as f64);
            let clip = app.arr.tracks[0].lanes[0].clips[0];
            let body = lane_clip_rect(lane, x_of(x0, clip.pos, sr, px), x_of(x0, clip.end(curve.len_samples as u64), sr, px));
            let dot = auto_node_center(&app, &clip, &curve.nodes[1], x0, sr, px, body).expect("dot");
            match what {
                "add a point" => click_pt(&mut app, &ctx, dot + egui::vec2(50.0, 0.0)),
                "drag a dot" => {
                    let to = dot + egui::vec2(20.0, 8.0);
                    frame(&mut app, &ctx, vec![moved(dot), btn(dot, egui::PointerButton::Primary, true)]);
                    frame(&mut app, &ctx, vec![moved(dot + egui::vec2(12.0, 4.0))]);
                    frame(&mut app, &ctx, vec![moved(to)]);
                    frame(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
                }
                "remove a dot" => rmb(&mut app, &ctx, dot),
                _ => {
                    frame(&mut app, &ctx, vec![moved(dot)]);
                    frame(&mut app, &ctx, vec![v385_wheel(1.0, egui::Modifiers::NONE)]);
                }
            }
            frame(&mut app, &ctx, vec![]);
            egui::Popup::close_all(&ctx);
            let same = app.assets[k].automation.as_deref() == Some(&curve);
            assert_eq!(same, on, "{what}, read-only {on}: {}", app.status);
        }
    }
}

#[test]
fn v3520_recording_places_nothing_on_a_read_only_track() {
    let (mut app, ctx, sr) = v3520_app("v3520-record");
    let midi = RecSrc { audio: false, preview: false, midi: true, auto: true };
    app.rec_src[0] = midi;
    app.rec_src[1] = midi;
    app.arr.tracks[0].read_only = true;
    app.fire_midi_action(MidiAction::RecSelected);
    app.fire_midi_action(MidiAction::RecLoop(0));
    app.fire_midi_action(MidiAction::MidiRec(0));
    assert!(!app.midi_rec[0].armed && !app.auto_rec[0].armed, "{}", app.status);
    assert!(app.status.contains("read-only"), "{}", app.status);
    assert!(!app.backend.engine.transport_on(), "a refused take starts no transport");

    // In a multi-selection the other tracks still record.
    app.select_track_click(1, true, false);
    app.fire_midi_action(MidiAction::RecSelected);
    assert!(!app.midi_rec[0].armed && app.midi_rec[1].armed, "{}", app.status);
    assert!(app.status.contains("skipped track 1 (read-only)"), "{}", app.status);
    app.fire_midi_action(MidiAction::RecSelected);
    assert!(!app.midi_rec[1].armed);

    // The flag set while a take runs: the take is kept, no clip is placed.
    let take = |app: &mut App| {
        app.handle_evt(Evt::Take {
            track: 0,
            at: 9 * sr,
            data: vec![0.5; 4_800].into(),
            preview: false,
            device: None,
        });
    };
    let note = |app: &mut App, ctx: &egui::Context| {
        let mut pat = crate::midipat::Pattern::new(120);
        pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 480, bend: None });
        app.save_piano_roll(&mut pat, 0).expect("saved");
        frame_keys(app, ctx, vec![]);
    };
    for on in [true, false] {
        app.arr.tracks[0].read_only = on;
        let was = app.arr.tracks[0].lanes.clone();
        let assets = app.assets.len();
        take(&mut app);
        assert_eq!(app.assets.len(), assets + 1, "the take is never lost");
        assert_eq!(app.arr.tracks[0].lanes == was, on, "audio take, read-only {on}: {}", app.status);
        assert_eq!(app.status.contains("no clip was placed"), on, "{}", app.status);
        let was = app.arr.tracks[0].lanes.clone();
        note(&mut app, &ctx);
        assert_eq!(app.assets.len(), assets + 2, "the saved notes are kept");
        assert_eq!(app.arr.tracks[0].lanes == was, on, "roll save, read-only {on}: {}", app.status);

        let was = app.arr.tracks[0].lanes.clone();
        app.arr.tracks[0].read_only = false;
        app.toggle_midi_rec(0);
        app.arr.tracks[0].read_only = on;
        for msg in [
            MidiMsg::NoteOn { channel: 1, note: 60, velocity: 100 },
            MidiMsg::NoteOff { channel: 1, note: 60, velocity: 0 },
        ] {
            app.capture_midi_msg(&msg);
        }
        app.toggle_midi_rec(0);
        assert!(!app.midi_rec[0].armed, "a running take can always be stopped");
        assert_eq!(app.assets.len(), assets + 3, "the MIDI take is kept");
        assert_eq!(app.arr.tracks[0].lanes == was, on, "MIDI take, read-only {on}: {}", app.status);

        let was = app.arr.tracks[0].lanes.clone();
        let node = |t| crate::automation::Node { t, v: 1.0, c: 0.0 };
        app.bounce_auto_take(0, 0, "track.vol".into(), vec![node(0), node(4_800)], 4_800);
        assert_eq!(app.assets.len(), assets + 4, "the automation take is kept");
        assert_eq!(app.arr.tracks[0].lanes == was, on, "automation take, read-only {on}: {}", app.status);
    }
}

#[test]
fn v3520_removing_an_asset_keeps_clips_on_a_read_only_track() {
    let (mut app, ctx, _) = v3520_app("v3520-asset");
    let hit = app.rack[0].files[0].path.clone();
    let k = app.ensure_asset(std::path::Path::new(&hit)).unwrap();
    app.arr.insert(0, 0, Clip::new(k as u32, 0));
    app.arr.tracks[0].read_only = true;
    let was = app.arr.clone();
    app.request_asset_removal(k);
    app.request_rack_delete(&hit.to_string_lossy());
    assert!(app.pending_confirm.is_none(), "nothing to confirm");
    assert!(app.status.contains("read-only"), "{}", app.status);
    is_error(&mut app, "assets.remove", serde_json::json!({"asset": k}));
    is_error(&mut app, "assets.remove", serde_json::json!({"path": hit}));
    app.rack_del(&hit.to_string_lossy());
    assert_eq!(app.arr, was);
    assert!(std::path::Path::new(&hit).exists(), "the file stays on disk");
    app.arr.tracks[0].read_only = false;
    app.request_asset_removal(k);
    assert!(app.pending_confirm.is_some(), "asks again once the flag is off");
    frame(&mut app, &ctx, vec![]);
}

#[test]
fn v3520_mcp_clip_writes_refuse_a_read_only_track() {
    use serde_json::json;
    let (mut app, _ctx, sr) = v3520_app("v3520-mcp");
    let a = app.sel_asset.unwrap();
    let nodes = json!([{"t": 0, "v": 1.0}, {"t": 4800, "v": 1.0}]);
    let calls = [
        ("clips.move", json!({"track": 0, "lane": 0, "index": 2, "position": 9 * sr})),
        ("clips.move", json!({"track": 1, "lane": 0, "index": 0, "to_track": 0, "to_lane": 0})),
        ("clips.split", json!({"track": 0, "lane": 0, "index": 0, "position": sr / 4})),
        ("clips.trim", json!({"track": 0, "lane": 0, "index": 0, "end": sr / 2})),
        ("clips.delete", json!({"track": 0, "lane": 0, "index": 0})),
        ("assets.assign", json!({"target": "channel", "track": 0, "asset": a, "pos": 9 * sr})),
        ("automation.write", json!({"name": "ride", "target": "track.vol", "track": 0, "len_samples": 4800, "nodes": nodes})),
    ];
    let base = app.arr.clone();
    for (tool, args) in calls {
        app.arr = base.clone();
        app.arr.tracks[0].read_only = true;
        let was = (app.arr.clone(), app.assets.len());
        let e = is_error(&mut app, tool, args.clone());
        assert!(e["message"].as_str().unwrap().contains("read-only"), "{tool}: {e}");
        assert_eq!((app.arr.clone(), app.assets.len()), was, "{tool} changed something");
        app.arr.tracks[0].read_only = false;
        structured(&mut app, tool, args);
        assert_ne!(app.arr.tracks[0].lanes, base.tracks[0].lanes, "{tool} works with the flag off");
    }
    // A file is not imported either.
    app.arr.tracks[0].read_only = true;
    let wav = write_test_wav(&std::env::temp_dir().join("sp-uity-v3520-mcp").join("in"), "zap.wav", 4_800, 0.2);
    let n = app.assets.len();
    is_error(&mut app, "assets.assign", json!({"target": "channel", "track": 0, "path": wav.to_string_lossy()}));
    assert_eq!(app.assets.len(), n);
    app.rec_src[0] = RecSrc { audio: false, preview: false, midi: true, auto: false };
    is_error(&mut app, "mixer.set", json!({"control": "arm", "track": 0, "value": true}));
    is_error(&mut app, "automation.record", json!({"track": 0, "armed": true}));
    assert!(!app.midi_rec[0].armed && !app.auto_rec[0].armed);
}

#[test]
fn v3520_mixer_routing_and_undo_stay_live_on_a_read_only_track() {
    use serde_json::json;
    let (mut app, ctx, _) = v3520_app("v3520-mixer");
    app.arr.tracks[0].read_only = true;
    for (control, value) in [("vol", json!(40)), ("gain", json!(50)), ("pan", json!(20)), ("mute", json!(true))] {
        structured(&mut app, "mixer.set", json!({"control": control, "track": 0, "value": value}));
    }
    assert_eq!((app.trk_vol[0], app.trk_gain[0], app.trk_pan[0]), (40, 50, 20));
    assert!(!app.backend.engine.track_on(0), "muted");
    app.set_track_route(0, 1 << 2, false);
    assert_eq!((app.trk_route[0], app.trk_route_master[0]), (1 << 2, false));

    // Undo may bring back clips removed before the track became read-only.
    app.arr.tracks[0].read_only = false;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let was = app.arr.clone();
    app.clear_track(0);
    frame_keys(&mut app, &ctx, vec![]);
    app.arr.tracks[0].read_only = true;
    frame_keys(&mut app, &ctx, vec![]);
    app.undo_project();
    app.undo_project();
    assert_eq!(app.arr, was, "{}", app.status);
}

/// A new function that writes clips must ask the guard. The listed ones are
/// only reached through a guarded caller, or restore a whole project.
#[test]
fn v3520_every_clip_writer_asks_the_guard() {
    const REACHED_GUARDED: [&str; 7] = [
        "apply_clip_edge",     // lane_row (no edge handle), clips.trim
        "split_clips_at",      // split_selection, clips.split
        "insert_on_free_lane", // paste, place asset
        "paint_one",           // paint_begin
        "drag_keeps_spill",    // lane_row's clip drag
        "remove_asset_at",     // refuse_read_only_asset in each caller
        "apply_load",
    ];
    let writes = [
        ".arr.insert(", ".arr.place_auto(", ".arr.remove_", ".arr.move_clip", ".arr.clear_track(",
        ".arr.add_lane(", ".arr.tracks.get_mut(", ".arr.tracks.iter_mut(", ".add_lane();",
        ".clips.get_mut(", ".clips.push(", ".clips.insert(", "&mutself.arr", "&mutapp.arr",
    ];
    let ui = include_str!("../ui.rs").split("\nmod tests {").next().unwrap();
    let files = [ui, include_str!("mcp_clips.rs"), include_str!("mcp_mixer.rs"), include_str!("main_toolbar.rs"), include_str!("paint_erase.rs")];
    let (mut seen, mut open) = (0, Vec::new());
    for src in files {
        let code: Vec<&str> = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        for body in code.join("\n").split("fn ").skip(1) {
            let name: String = body.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let flat: String = body.split_whitespace().collect();
            if !writes.iter().any(|w| flat.contains(w)) {
                continue;
            }
            seen += 1;
            let asks = ["read_only", "writable(", "resolve("].iter().any(|g| flat.contains(g));
            if !asks && !REACHED_GUARDED.contains(&name.as_str()) {
                open.push(name);
            }
        }
    }
    assert!(seen > 20, "the scan found only {seen} writers");
    assert!(open.is_empty(), "these write clips without asking the read-only guard: {open:?}");
}
