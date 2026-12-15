// v670 (card t_f1f702e9): the SELECT-ALL / ESCAPE / modifier-click matrix.
// Ctrl+A already selected clips (grid) and notes (focused roll); Escape let
// go of NOTHING. This pass closes the cells that were gaps: Ctrl+A over the
// mixer widens the TRACK selection, and a bare Escape clears the selection
// under the pointer (mixer tracks / rack asset / sampler lane / grid clips /
// roll notes) — while any popup, dialog, text field or mid-flight gesture
// keeps owning its own Escape. Every pin drives the real key through
// `frame_keys` → `handle_shortcuts` with the pointer resting on the surface.

fn v670_key(key: egui::Key, m: egui::Modifiers) -> Vec<egui::Event> {
    vec![
        egui::Event::ModifiersChanged(m),
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m },
        egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m },
    ]
}

fn v670_hover(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![moved(p)]);
}

/// A floating column-view mixer + a 4-clip grid; returns the mixer centre.
fn v670_mixer_rig(tag: &str) -> (App, egui::Context, egui::Pos2) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.n_tracks = 4;
    app.arr.insert(0, 0, Clip::new(0, 0));
    app.arr.insert(1, 0, Clip::new(0, 0));
    v335_float_columns(&mut app, [700.0, 80.0, 300.0, 260.0]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let panel = app.mix_panel_rect;
    assert!(!panel.is_negative(), "mixer panel published");
    (app, ctx, panel.center())
}

/// Ctrl+A with the pointer on the mixer selects EVERY track (the Ctrl/Shift
/// click set), never the clips behind it; away from the mixer it is still the
/// grid's select-all-clips (positive control for the old contract).
#[test]
fn v670_ctrl_a_over_mixer_selects_all_tracks() {
    let (mut app, ctx, mix) = v670_mixer_rig("v670ctrla");
    assert_eq!(app.track_sel, vec![0], "fixture: one track selected");
    v670_hover(&mut app, &ctx, mix);
    frame_keys(&mut app, &ctx, v670_key(egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(app.track_sel, vec![0, 1, 2, 3], "all tracks selected: {}", app.status);
    assert!(app.is_track_sel(app.selected), "active track stays a member");
    assert!(app.sel_clips.is_empty(), "clips untouched behind the mixer");
    // Positive control: pointer off the mixer = clip select-all, as ever.
    let mut app2 = headless_app("v670ctrla2");
    let ctx2 = egui::Context::default();
    frame(&mut app2, &ctx2, vec![]);
    app2.arr.insert(0, 0, Clip::new(0, 0));
    v670_hover(&mut app2, &ctx2, egui::pos2(2.0, 2.0));
    frame_keys(&mut app2, &ctx2, v670_key(egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(app2.sel_clips.len(), 1, "grid select-all unchanged");
}

/// Escape over the mixer with a multi-track selection collapses it to the
/// active track; with a single track it falls through to the clip selection.
#[test]
fn v670_escape_over_mixer_clears_track_selection() {
    let (mut app, ctx, mix) = v670_mixer_rig("v670escmix");
    app.select_track_click(2, true, false);
    app.select_one((0, 0, 0));
    assert_eq!(app.track_sel.len(), 2, "fixture: two tracks");
    v670_hover(&mut app, &ctx, mix);
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.track_sel, vec![2], "collapsed to the active track: {}", app.status);
    assert_eq!(app.sel_clips.len(), 1, "the first Escape only let go of the tracks");
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(app.sel_clips.is_empty(), "the next Escape clears the clips");
    assert_eq!(app.track_sel, vec![2], "single track stays selected (invariant)");
}

/// Grid: Escape clears the clip selection; with nothing selected it is inert.
#[test]
fn v670_escape_clears_grid_clip_selection() {
    let mut app = headless_app("v670escgrid");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.arr.insert(0, 0, Clip::new(0, 0));
    app.arr.insert(1, 0, Clip::new(0, 0));
    app.select_toggle((0, 0, 0));
    app.select_toggle((1, 0, 0));
    assert_eq!(app.sel_clips.len(), 2);
    v670_hover(&mut app, &ctx, egui::pos2(2.0, 2.0));
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(app.sel_clips.is_empty(), "Escape deselected: {}", app.status);
    assert!(app.sel_anchor.is_none(), "anchor reset with it");
    let st = app.status.clone();
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.status, st, "nothing selected = no echo, no-op");
}

/// Rack: Escape with the pointer on the rack clears the selected asset.
#[test]
fn v670_escape_clears_rack_asset_selection() {
    let mut app = headless_app("v670escrack");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let kick = app.rack[0].files[0].path.clone();
    let k = app.ensure_asset(std::path::Path::new(&kick)).expect("kick asset");
    app.sel_asset = Some(k);
    frame(&mut app, &ctx, vec![]);
    let at = galley_at(&mut app, &ctx, "kick").expect("kick row").center();
    v670_hover(&mut app, &ctx, at);
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.sel_asset, None, "asset deselected: {}", app.status);
    assert!(app.assets.len() > k, "the asset itself is untouched");
}

/// A popup / dialog owns Escape: with the value menu open the key does NOT
/// also wipe the selection behind it (one Escape = one thing closes).
#[test]
fn v670_escape_leaves_selection_while_a_popup_owns_it() {
    let mut app = headless_app("v670escpop");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.arr.insert(0, 0, Clip::new(0, 0));
    app.select_one((0, 0, 0));
    app.value_menu = Some((0, crate::automation::TARGET_TRACK_VOL.to_string(), 1.0, egui::pos2(300.0, 300.0)));
    v670_hover(&mut app, &ctx, egui::pos2(2.0, 2.0));
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.sel_clips.len(), 1, "popup open: selection survives Escape");
    // Palette open: same.
    app.value_menu = None;
    app.palette = Some((String::new(), 0));
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert_eq!(app.sel_clips.len(), 1, "palette owns Escape");
}

/// Piano roll: Escape lets go of the selected notes while the roll has focus
/// (mirror of its Ctrl+A); the grid's clip selection is not touched.
#[test]
fn v670_escape_clears_roll_note_selection() {
    let (mut app, ctx) = v166_open_roll("v670roll");
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 240, bend: None });
        r.pat.notes.push(crate::midipat::Note { ch: 0, note: 62, vel: 100, press: 0, start: 480, len: 240, bend: None });
        r.focused = true;
    }
    frame_keys(&mut app, &ctx, v670_key(egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(app.piano_roll.as_ref().unwrap().sel_notes.len(), 2, "Ctrl+A selects the notes");
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    let r = app.piano_roll.as_ref().unwrap();
    assert!(r.sel_notes.is_empty(), "Escape deselected: {}", app.status);
    assert_eq!(r.pat.notes.len(), 2, "notes themselves untouched");
}
