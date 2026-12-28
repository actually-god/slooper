// v680 (card t_a8643b2c): transport keys (Space / Home / End; Enter has no
// transport binding by default) from every window that is not a text-entry
// context, and never from behind a modal dialog.
//
// Observation seams: Space -> `Backend::transport_cmds` (PlayAll/StopAll sent;
// the NULL-audio manager is gone so `transport_on()` never moves), Home/End
// -> `app.goto_pos`.

fn v680_press(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    frame_keys(app, ctx, vec![key_ev(key, Default::default())]);
    frame_keys(app, ctx, vec![key_up(key, Default::default())]);
    frame_keys(app, ctx, vec![]);
}

fn v680_rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn v680_tc(app: &App) -> u64 {
    app.backend.transport_cmds.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fire all three keys; returns (space fired, home fired, end fired).
fn v680_fire(app: &mut App, ctx: &egui::Context) -> (bool, bool, bool) {
    let t0 = v680_tc(app);
    v680_press(app, ctx, egui::Key::Space);
    let space = v680_tc(app) > t0;
    app.goto_pos = None;
    v680_press(app, ctx, egui::Key::Home);
    let home = app.goto_pos.is_some();
    app.goto_pos = None;
    v680_press(app, ctx, egui::Key::End);
    let end = app.goto_pos.is_some();
    app.goto_pos = None;
    (space, home, end)
}

/// Positive control: the rig fires all three with nothing open, and the
/// observation seams are alive (so a later "false" means the key was held).
#[test]
fn v680_transport_keys_fire_on_the_bare_main_window() {
    let (mut app, ctx) = v680_rig("v680bare");
    assert_eq!(v680_fire(&mut app, &ctx), (true, true, true));
}

/// Every non-confirm dialog is keyboard-modal: Space must not start the
/// transport and Home/End must not seek behind it; closing it restores them.
#[test]
fn v680_dialogs_swallow_transport_keys() {
    type Open = fn(&mut App);
    type Close = fn(&mut App);
    let cases: Vec<(&str, Open, Close)> = vec![
        ("save prompt", |a| a.show_save_prompt = true, |a| a.show_save_prompt = false),
        ("load browser", |a| a.show_load = true, |a| a.show_load = false),
        ("load options", |a| {
            let pdir = std::env::temp_dir().join("sp-uity-v680dlg").join("projs");
            let _ = std::fs::remove_dir_all(&pdir);
            std::fs::create_dir_all(&pdir).unwrap();
            a.project_dir = pdir.display().to_string();
            a.do_save("v680proj");
            let path = crate::project::project_path(&pdir, "v680proj");
            a.start_project_load(&path);
            assert!(a.show_load_opts && a.pending_proj.is_some(), "fixture: chooser open");
        }, |a| {
            a.show_load_opts = false;
            a.pending_proj = None;
        }),
        ("track templates", |a| a.show_tpl = true, |a| a.show_tpl = false),
        ("export", |a| a.show_export = true, |a| a.show_export = false),
        ("rack rename", |a| a.rack_rename = Some(("x.wav".into(), "x".into(), false)), |a| a.rack_rename = None),
        ("track rename", |a| a.track_rename = Some((0, "x".into(), false)), |a| a.track_rename = None),
        ("rack new folder", |a| a.rack_newsub = Some((0, "d".into())), |a| a.rack_newsub = None),
        ("set value", |a| a.value_dialog = Some((0, crate::automation::TARGET_TRACK_VOL.into(), "1".into())), |a| a.value_dialog = None),
        ("drum commit notice", |a| a.drum_commit_note = Some("empty".into()), |a| a.drum_commit_note = None),
    ];
    for (name, open, close) in cases {
        let (mut app, ctx) = v680_rig("v680dlg");
        open(&mut app);
        frame_keys(&mut app, &ctx, vec![]);
        let got = v680_fire(&mut app, &ctx);
        assert_eq!(got, (false, false, false), "{name}: transport keys leaked behind the dialog");
        close(&mut app);
        frame_keys(&mut app, &ctx, vec![]);
        let got = v680_fire(&mut app, &ctx);
        assert_eq!(got, (true, true, true), "{name}: keys must work again once it closes");
    }
}

/// The primary windows and the dynamic subwindows are NOT modal: with each one
/// open (docked or floating) the transport keys still fire.
#[test]
fn v680_transport_keys_work_with_each_subwindow_open() {
    let (mut app, ctx) = v680_rig("v680wins");
    app.show_rack = true;
    app.show_mixer = true;
    app.show_binds = true;
    app.show_midi = true;
    app.show_drums = true;
    app.show_master = true;
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert!(!app.piano_roll.as_ref().unwrap().focused, "fixture: roll unfocused");
    assert_eq!(v680_fire(&mut app, &ctx), (true, true, true));
}

/// A FOCUSED roll owns Space (its preview transport — by design, v37 R3) but
/// Home / End were dead; they now move the playhead.
#[test]
fn v680_focused_roll_home_end_seek_and_space_stays_preview() {
    let (mut app, ctx) = v680_rig("v680roll");
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().focused = true;
    app.goto_pos = None;
    v680_press(&mut app, &ctx, egui::Key::End);
    assert!(app.goto_pos.is_some(), "End seeks while the roll is focused: {}", app.status);
    app.goto_pos = None;
    v680_press(&mut app, &ctx, egui::Key::Home);
    assert_eq!(app.goto_pos, Some(0), "Home seeks to the start while the roll is focused");
    let t0 = v680_tc(&app);
    v680_press(&mut app, &ctx, egui::Key::Space);
    assert_eq!(v680_tc(&app), t0, "Space stays the roll's preview transport, never the arrangement's");
}

/// Home/End passing through a focused roll must not hijack a learn cell.
#[test]
fn v680_focused_roll_home_end_respect_key_learn() {
    let (mut app, ctx) = v680_rig("v680learn");
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().focused = true;
    app.learning_slot = Some(MidiAction::idx(MidiAction::Metronome));
    app.goto_pos = None;
    v680_press(&mut app, &ctx, egui::Key::End);
    assert!(app.goto_pos.is_none(), "a listening key cell swallows End");
}

/// A Tab-focused widget activates on Space inside egui: the same press must
/// not ALSO start the transport. After the focus is released, Space plays.
#[test]
fn v680_space_on_a_focused_widget_does_not_also_play() {
    let (mut app, ctx) = v680_rig("v680focus");
    // Tab walks the keyboard focus onto the first focusable widget.
    v680_press(&mut app, &ctx, egui::Key::Tab);
    assert!(ctx.memory(|m| m.focused().is_some()), "fixture: Tab focused a widget");
    let t0 = v680_tc(&app);
    v680_press(&mut app, &ctx, egui::Key::Space);
    assert_eq!(v680_tc(&app), t0, "Space belongs to the focused widget, not the transport");
    let id = ctx.memory(|m| m.focused()).expect("still focused");
    ctx.memory_mut(|m| m.surrender_focus(id));
    frame_keys(&mut app, &ctx, vec![]);
    assert!(ctx.memory(|m| m.focused().is_none()), "fixture: focus released");
    v680_press(&mut app, &ctx, egui::Key::Space);
    assert!(v680_tc(&app) > t0, "no focused widget: Space plays");
}
