// v2390 (card t_00b0e421): what the default keys already did beyond the plain
// press, before they moved into the key table. This file passes on the code
// from before the move as well.

/// Hold `key` for `frames` frames (egui marks all but the first as repeats).
fn v2390_hold(app: &mut App, ctx: &egui::Context, key: egui::Key, m: egui::Modifiers, frames: usize) {
    for n in 0..frames {
        let mut ev = vec![key_ev(key, m)];
        if n == 0 {
            ev.insert(0, egui::Event::ModifiersChanged(m));
        }
        frame_keys(app, ctx, ev);
    }
    frame_keys(app, ctx, vec![key_up(key, m), egui::Event::ModifiersChanged(Default::default())]);
}

/// Ctrl alone, with Shift, with Alt.
fn v2390_ctrl_variants() -> [egui::Modifiers; 3] {
    let ctrl = egui::Modifiers::COMMAND;
    [ctrl, egui::Modifiers { shift: true, ..ctrl }, egui::Modifiers { alt: true, ..ctrl }]
}

#[test]
fn v2390_unchanged_ctrl_keys_in_the_arranger() {
    for m in v2390_ctrl_variants() {
        let (mut app, ctx) = v2370_rig("v2390oldarr");
        v2390_hold(&mut app, &ctx, egui::Key::D, m, 3);
        assert_eq!(v2370_clips(&app), 4, "{m:?}: a held key keeps duplicating: {}", app.status);
        app.sel_clips.clear();
        v2390_hold(&mut app, &ctx, egui::Key::A, m, 1);
        assert_eq!(app.sel_clips.len(), 4, "{m:?}: {}", app.status);
        v2390_hold(&mut app, &ctx, egui::Key::M, m, 1);
        assert_eq!(v2370_clips(&app), 1, "{m:?}: {}", app.status);
        v2390_hold(&mut app, &ctx, egui::Key::K, m, 1);
        assert!(app.palette.is_some(), "{m:?}");
        v2390_hold(&mut app, &ctx, egui::Key::K, m, 1);
        assert!(app.palette.is_none(), "{m:?}");
    }
}

#[test]
fn v2390_unchanged_delete_keys_in_the_arranger() {
    let ctrl = egui::Modifiers::COMMAND;
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        for (m, acts) in [
            (egui::Modifiers::NONE, true), (egui::Modifiers::SHIFT, true), (ctrl, false), (egui::Modifiers::ALT, false),
        ] {
            let (mut app, ctx) = v2370_rig("v2390olddel");
            v2390_hold(&mut app, &ctx, key, m, 1);
            assert_eq!(v2370_clips(&app), usize::from(!acts), "{key:?} {m:?}: {}", app.status);
        }
    }
}

#[test]
fn v2390_unchanged_keys_in_the_piano_roll() {
    let (mut app, ctx) = v1101_toolbar_app("v2390oldroll");
    let _ = v386_rig(&mut app, &ctx);
    let reset = |app: &mut App| {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(60, 0, 100)];
        (r.sel_notes, r.focused) = (vec![0], true);
    };
    let count = |app: &App| {
        let r = app.piano_roll.as_ref().unwrap();
        (r.pat.notes.len(), r.sel_notes.len())
    };
    for m in v2390_ctrl_variants() {
        reset(&mut app);
        v2390_hold(&mut app, &ctx, egui::Key::D, m, 3);
        assert_eq!(count(&app).0, 4, "{m:?}: a held key keeps duplicating: {}", app.status);
        app.piano_roll.as_mut().unwrap().sel_notes.clear();
        v2390_hold(&mut app, &ctx, egui::Key::A, m, 1);
        assert_eq!(count(&app), (4, 4), "{m:?}: {}", app.status);
        // Merge is a clip command: nothing happens to the notes or the clips.
        v2390_hold(&mut app, &ctx, egui::Key::M, m, 1);
        assert_eq!((count(&app), v2370_clips(&app)), ((4, 4), 1), "{m:?}: {}", app.status);
    }
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        for m in [egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::ALT, egui::Modifiers::COMMAND] {
            reset(&mut app);
            v2390_hold(&mut app, &ctx, key, m, 1);
            assert_eq!(count(&app).0, 0, "{key:?} {m:?}: {}", app.status);
        }
    }
}

/// Over the automation canvas duplicate and delete act on the nodes; select
/// all, merge and the palette have no node meaning and work as elsewhere.
#[test]
fn v2390_unchanged_keys_on_the_automation_canvas() {
    for m in v2390_ctrl_variants() {
        let (mut app, ctx, c) = v630_auto_app("v2390oldauto");
        app.arr.insert(0, 0, Clip::new(app.arr.tracks[0].lanes[0].clips[0].asset, 400_000));
        v670_hover(&mut app, &ctx, c);
        let n = v630_n_nodes(&app);
        v2390_hold(&mut app, &ctx, egui::Key::D, m, 3);
        assert_eq!((v630_n_nodes(&app), v2370_clips(&app)), (n + 3, 2), "{m:?}: {}", app.status);
        v2390_hold(&mut app, &ctx, egui::Key::A, m, 1);
        assert_eq!(app.sel_clips.len(), 2, "{m:?}: {}", app.status);
        v2390_hold(&mut app, &ctx, egui::Key::M, m, 1);
        assert_eq!((v630_n_nodes(&app), v2370_clips(&app)), (n + 3, 1), "{m:?}: {}", app.status);
        v2390_hold(&mut app, &ctx, egui::Key::K, m, 1);
        assert!(app.palette.is_some(), "{m:?}");
    }
}
