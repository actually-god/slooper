// v1790 (card t_c581b804): nudge, transpose and octave buttons on the piano
// roll's toolbar. Rigs: v1750 (docked roll), v1120 (icon probe, picker),
// v1770 (key parity in one undo step), v1780 (history).

/// Each button and its key, in registry order.
const V1790_TOOLS: [(&str, egui::Key); 6] = [
    ("Nudge notes earlier", egui::Key::ArrowLeft),
    ("Nudge notes later", egui::Key::ArrowRight),
    ("Transpose down", egui::Key::ArrowDown),
    ("Transpose up", egui::Key::ArrowUp),
    ("Octave down", egui::Key::PageDown),
    ("Octave up", egui::Key::PageUp),
];

/// Docked roll on a sixteenth grid (120 ticks) with all six buttons shown,
/// over a project that has an undo step of its own.
fn v1790_rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v1750_docked_roll(tag);
    (app.snap_on, app.snap_sub, app.snap_custom) = (true, 3, None);
    for id in ["nudge_notes_earlier", "nudge_notes_later", "transpose_notes_down",
               "transpose_notes_up", "octave_notes_down", "octave_notes_up"] {
        app.roll_toolbar_visibility.insert(id.into(), true);
    }
    v1780_project_edit(&mut app, &ctx);
    (app, ctx)
}

/// From `notes` with `sel` selected, `label`'s button does what its key does,
/// in one roll undo step, and the project stays as it was. Returns the notes
/// and the selection it leaves.
fn v1790_parity(
    app: &mut App, ctx: &egui::Context, label: &str, notes: &[(u8, u32)], sel: &[usize],
) -> (Vec<(u8, u32)>, Vec<usize>) {
    let key = V1790_TOOLS.iter().find(|t| t.0 == label).unwrap().1;
    let project = (v1780_hist(app)[2..].to_vec(), *v1780_clip(app));
    let (pat, sel, ..) = v1770_same_as_key(app, ctx, label, v1770_key(key, Default::default()), |app| {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = notes.iter().map(|&(note, start)| v386_note(note, start, 100)).collect();
        r.sel_notes = sel.to_vec();
        r.hist.reset();
    });
    assert!((v1780_hist(app)[2..].to_vec(), *v1780_clip(app)) == project, "{label}: the project is untouched");
    (v1770_starts(&pat), sel)
}

#[test]
fn v1790_docked_buttons_are_opt_in_and_sit_between_invert_and_quantize() {
    let (mut app, ctx) = v1750_docked_roll("v1790-order");
    for (label, _) in V1790_TOOLS {
        assert!(v1120_roll_icon(&mut app, &ctx, label).is_none(), "{label}: hidden until the picker shows it");
    }
    let last = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().0;
    for label in std::iter::once("Invert selection").chain(V1790_TOOLS.map(|t| t.0)) {
        let tail = v1120_row_tail(&app, last);
        v1120_open_roll_picker(&mut app, &ctx, tail);
        let entry = painted_text_rect(&ctx, &mut app, label).expect("checklist row");
        click_pt(&mut app, &ctx, entry.center());
        assert_eq!(app.status, format!("Roll toolbar: {label} shown"));
        v377_press(&mut app, &ctx, egui::Key::Escape);
        frame(&mut app, &ctx, vec![]);
    }
    let row = ["Deselect notes", "Invert selection"].into_iter().chain(V1790_TOOLS.map(|t| t.0)).chain(["Quantize notes"]);
    let icons: Vec<_> = row.map(|l| v1120_roll_icon(&mut app, &ctx, l).expect(l).0).collect();
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left() && w[0].top() == w[1].top()), "{icons:?}");
    assert_eq!(Config::load().roll_toolbar_visibility.len(), 7, "the choices are saved");
}

#[test]
fn v1790_docked_nudge_buttons_match_the_left_and_right_keys() {
    let (mut app, ctx) = v1790_rig("v1790-nudge");
    // The first selected note is off the grid: it lands on the next line and
    // the other one keeps its distance.
    let notes = [(60, 250), (64, 480), (67, 960)];
    for (label, want) in [
        ("Nudge notes earlier", [(60, 240), (64, 470), (67, 960)]),
        ("Nudge notes later", [(60, 360), (64, 590), (67, 960)]),
    ] {
        assert_eq!(v1790_parity(&mut app, &ctx, label, &notes, &[0, 1]), (want.to_vec(), vec![0, 1]), "{label}");
    }
    app.snap_on = false;
    for (label, start) in [("Nudge notes earlier", 249), ("Nudge notes later", 251)] {
        assert_eq!(v1790_parity(&mut app, &ctx, label, &notes[..1], &[0]).0, [(60, start)], "{label}: snap off");
    }
}

#[test]
fn v1790_docked_transpose_buttons_match_the_down_and_up_keys() {
    let (mut app, ctx) = v1790_rig("v1790-transpose");
    let notes = [(60, 240), (64, 480), (67, 960)];
    for (label, want) in [
        ("Transpose down", [(59, 240), (64, 480), (66, 960)]),
        ("Transpose up", [(61, 240), (64, 480), (68, 960)]),
    ] {
        assert_eq!(v1790_parity(&mut app, &ctx, label, &notes, &[0, 2]), (want.to_vec(), vec![0, 2]), "{label}");
    }
}

#[test]
fn v1790_docked_octave_buttons_match_page_down_and_page_up() {
    let (mut app, ctx) = v1790_rig("v1790-octave");
    let notes = [(60, 240), (64, 480), (67, 960)];
    for (label, want) in [
        ("Octave down", [(48, 240), (52, 480), (67, 960)]),
        ("Octave up", [(72, 240), (76, 480), (67, 960)]),
    ] {
        assert_eq!(v1790_parity(&mut app, &ctx, label, &notes, &[0, 1]), (want.to_vec(), vec![0, 1]), "{label}");
    }
    // One selected note replaces the note it lands on; the other has no room
    // and stays.
    for (label, notes, want) in [
        ("Octave down", [(60, 240), (48, 240), (5, 960)], [(48, 240), (5, 960)]),
        ("Octave up", [(60, 240), (72, 240), (120, 960)], [(72, 240), (120, 960)]),
    ] {
        assert_eq!(v1790_parity(&mut app, &ctx, label, &notes, &[0, 2]), (want.to_vec(), vec![0, 1]), "{label}");
    }
}

#[test]
fn v1790_buttons_say_so_at_the_edge_and_add_no_undo_step() {
    let (mut app, ctx) = v1790_rig("v1790-edge");
    for (label, note, start, echo) in [
        ("Nudge notes earlier", 60, 0, "nudge: already at the pattern start"),
        ("Transpose down", 0, 240, "nudge: clamped at the keybed"),
        ("Transpose up", 127, 240, "nudge: clamped at the keybed"),
        ("Octave down", 11, 240, "octave down \u{b7} 0 note(s) \u{b7} clamped at the keybed"),
        ("Octave up", 116, 240, "octave up \u{b7} 0 note(s) \u{b7} clamped at the keybed"),
    ] {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(note, start, 100)];
        r.sel_notes = vec![0];
        r.hist.reset();
        frame(&mut app, &ctx, vec![]);
        assert_eq!(v1770_click(&mut app, &ctx, label), echo);
        let r = v1780_roll(&app);
        assert_eq!((v1770_starts(&r.pat), r.hist.undo_len()), (vec![(note, start)], 0), "{label}");
    }
}

#[test]
fn v1790_buttons_are_disabled_with_a_reason_when_nothing_is_selected() {
    let (mut app, ctx) = v1790_rig("v1790-empty");
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    // The tooltip follows a rebound nudge key.
    app.short_keys[MidiAction::idx(MidiAction::NudgeLeft)] = Some(KeyBind::bare(egui::Key::F8));
    frame(&mut app, &ctx, vec![]);
    let before = (v1770_state(&app), v1780_hist(&app));
    for (label, key) in V1790_TOOLS {
        let key = if label == "Nudge notes earlier" { egui::Key::F8 } else { key };
        let title = format!("{label} (key: {key:?})");
        let (icon, disabled, ..) = v1120_roll_icon(&mut app, &ctx, label).expect(label);
        assert!(disabled, "{label}");
        let tips = hover_until_tip(&mut app, &ctx, icon.center(), &[&title]);
        assert!(tips.iter().any(|s| s.starts_with(&title) && s.contains("no notes selected")), "{label}: {tips:?}");
        app.status.clear();
        click_pt(&mut app, &ctx, icon.center());
        frame(&mut app, &ctx, vec![]);
        assert_eq!(((v1770_state(&app), v1780_hist(&app)), app.status.as_str()), (before.clone(), ""), "{label}");
    }
}
