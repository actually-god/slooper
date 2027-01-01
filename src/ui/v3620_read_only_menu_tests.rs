// v3620 (card t_e8f26e4d): "Read only" in the track header's menu. Every pin
// right-clicks a painted header and clicks the painted entry.

/// Open the track menu at `head`. Returns where its "Read only" entry is and
/// whether the box beside it has a check mark.
fn v3620_menu(rig: &mut V3590Rig, head: egui::Pos2) -> (egui::Pos2, bool) {
    v1278_click(&mut rig.app, &rig.ctx, head, egui::PointerButton::Secondary);
    rig.frames(2);
    let shapes = v3590_shapes(rig);
    let mut rows = shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == "Read only" => Some(t.visual_bounding_rect()),
        _ => None,
    });
    let text = rows.next().expect("the menu has a Read only entry");
    assert!(rows.next().is_none(), "one entry");
    let in_box = |p: &egui::Pos2| text.y_range().expand(4.0).contains(p.y) && (1.0..24.0).contains(&(text.left() - p.x));
    let checked = shapes.iter().any(|s| matches!(&s.shape, Shape::Path(p) if p.points.len() == 3 && p.points.iter().all(in_box)));
    (text.center(), checked)
}

fn v3620_toggle(rig: &mut V3590Rig, head: egui::Pos2) {
    let (at, _) = v3620_menu(rig, head);
    v1278_click(&mut rig.app, &rig.ctx, at, egui::PointerButton::Primary);
    rig.frames(2);
    assert!(!v1278_menu_open(&mut rig.app, &rig.ctx), "the menu closes");
}

fn v3620_escape(rig: &mut V3590Rig) {
    v1283_key(&mut rig.app, &rig.ctx, egui::Key::Escape, Default::default());
}

fn v3620_on(app: &App) -> Vec<usize> {
    (0..MAX_LOOPS).filter(|&t| app.arr.tracks[t].read_only).collect()
}

#[test]
fn v3620_menu_switches_one_track_to_the_bus_view_and_back() {
    let bus = 1;
    let mut rig = v3590_rig("v3620-menu");
    let heads = [0, bus, 2].map(|t| v1283_head(&rig.app, t));
    for head in heads {
        assert!(!v3620_menu(&mut rig, head).1, "off on a new track");
        v3620_escape(&mut rig);
    }
    // With more tracks selected, still only the one under the pointer changes.
    rig.app.select_track_plain(0);
    rig.app.select_track_click(bus, true, false);
    rig.frames(2);
    let was = [0, bus, 2].map(|t| v3590_lanes(&mut rig, t));
    let arr = rig.app.arr.clone();

    v3620_toggle(&mut rig, heads[bus]);
    assert_eq!(v3620_on(&rig.app), [bus]);
    assert!(rig.app.status.starts_with("track 2: read only on"), "{}", rig.app.status);
    assert_eq!(v3590_names(&mut rig), [false, false], "the clips are hidden");
    assert_eq!(galley_centers(&mut rig.app, &rig.ctx, "T2 live output", true).len(), 1);
    for t in [0, 2] {
        assert!(v3590_lanes(&mut rig, t) == was[t], "track {} looks the same", t + 1);
    }
    let marks = heads.map(|head| {
        let on = v3620_menu(&mut rig, head).1;
        v3620_escape(&mut rig);
        on
    });
    assert_eq!(marks, [false, true, false], "only its own menu is checked");

    // The clips are protected: C clears the selected track, but not this one.
    rig.app.select_track_plain(bus);
    v1283_key(&mut rig.app, &rig.ctx, egui::Key::C, Default::default());
    assert!(rig.app.status.contains("read-only"), "{}", rig.app.status);
    assert_eq!(rig.app.arr.tracks[bus].lanes, arr.tracks[bus].lanes);

    rig.app.select_track_plain(0);
    rig.app.select_track_click(bus, true, false);
    v3620_toggle(&mut rig, heads[bus]);
    assert!(rig.app.status.starts_with("track 2: read only off"), "{}", rig.app.status);
    assert_eq!(rig.app.arr, arr, "nothing else changed");
    assert!([0, bus, 2].map(|t| v3590_lanes(&mut rig, t)) == was, "the clips are back");

    for (shift, on) in [(false, vec![bus]), (true, vec![])] {
        let cmd = egui::Modifiers { command: true, ctrl: true, shift, ..Default::default() };
        v1283_key(&mut rig.app, &rig.ctx, egui::Key::Z, cmd);
        assert_eq!(v3620_on(&rig.app), on, "Ctrl+Z, shift {shift}: {}", rig.app.status);
    }
    rig.app.select_track_plain(bus);
    v1283_key(&mut rig.app, &rig.ctx, egui::Key::C, Default::default());
    assert_ne!(rig.app.arr.tracks[bus].lanes, arr.tracks[bus].lanes, "editable again: {}", rig.app.status);
}

/// The track's own strip keeps working while the view is on.
#[test]
fn v3620_mixer_strip_stays_live_on_a_read_only_track() {
    let bus = 1;
    let mut rig = v3590_rig("v3620-mixer");
    let head = v1283_head(&rig.app, bus);
    v3620_toggle(&mut rig, head);
    assert_eq!(v3620_on(&rig.app), [bus]);
    let strip = v1278_strip(&rig.app, bus);
    let find = |rig: &mut V3590Rig, text: &str, exact: bool| {
        let all = galley_centers(&mut rig.app, &rig.ctx, text, exact);
        rig.frames(1);
        all.into_iter().find(|p| strip.contains(*p)).unwrap_or_else(|| panic!("{text:?} on the strip"))
    };
    for (row, value) in [
        ("vol ", (|app| app.trk_vol[1]) as fn(&App) -> u8),
        ("gain", |app| app.trk_gain[1]),
        ("pan ", |app| app.trk_pan[1]),
    ] {
        let was = value(&rig.app);
        let from = egui::pos2(find(&mut rig, "vol ", false).x + 60.0, find(&mut rig, row, false).y);
        let to = from + egui::vec2(20.0, 0.0);
        for events in [
            vec![moved(from), btn(from, egui::PointerButton::Primary, true)],
            vec![moved(to)],
            vec![btn(to, egui::PointerButton::Primary, false)],
        ] {
            frame_keys(&mut rig.app, &rig.ctx, events);
        }
        assert_ne!(value(&rig.app), was, "{row}: {}", rig.app.status);
    }
    let mute = find(&mut rig, "on", true);
    v1278_click(&mut rig.app, &rig.ctx, mute, egui::PointerButton::Primary);
    assert!(!rig.app.backend.engine.track_on(bus), "muted: {}", rig.app.status);
    let fx = find(&mut rig, "FX", false);
    v1278_click(&mut rig.app, &rig.ctx, fx, egui::PointerButton::Primary);
    rig.frames(2);
    assert!(rig.app.dyn_wins.iter().any(|w| matches!(w.kind, DynKind::Chain(t) if t == bus)), "{}", rig.app.status);
    assert_eq!(v3620_on(&rig.app), [bus], "still read only");
}

/// The mixer's columns open the same menu.
#[test]
fn v3620_mixer_column_has_the_same_toggle() {
    let mut rig = v3590_rig("v3620-column");
    v335_float_columns(&mut rig.app, [200.0, 60.0, 620.0, 600.0]);
    rig.frames(4);
    let head = rig.app.mix_geom.head[2].center();
    assert!(!v3620_menu(&mut rig, head).1);
    v3620_escape(&mut rig);
    v3620_toggle(&mut rig, head);
    assert_eq!(v3620_on(&rig.app), [2]);
    assert!(v3620_menu(&mut rig, head).1);
}
