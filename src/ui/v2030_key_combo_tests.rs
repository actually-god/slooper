use super::tests::{click_pt, frame, frame_keys, headless_app, label_center};
use super::*;
use egui::{Key, Modifiers};

/// Press and release as the window sends them, with the modifier state the
/// fixed Ctrl commands read (`frame_keys` alone does not set it).
fn press(app: &mut App, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
    let ev = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    let held = egui::Event::ModifiersChanged(modifiers);
    let up = egui::Event::ModifiersChanged(Modifiers::NONE);
    frame_keys(app, ctx, vec![held, ev(true)]);
    frame_keys(app, ctx, vec![ev(false), up]);
}

fn learn(app: &mut App, ctx: &egui::Context, a: MidiAction, key: Key, m: Modifiers) {
    app.arm_key_slot(MidiAction::idx(a));
    press(app, ctx, key, m);
}

fn bound(app: &App, a: MidiAction) -> Option<String> {
    app.short_keys[MidiAction::idx(a)].map(KeyBind::label)
}

const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };

fn table(entries: &[(usize, &str)], width: usize) -> Vec<Option<String>> {
    let mut t = vec![None; width];
    for (i, name) in entries {
        t[*i] = Some((*name).to_owned());
    }
    t
}

/// Open Settings and click the go-to-start key cell, so it listens.
fn click_goto_start_cell(app: &mut App, ctx: &egui::Context) {
    super::tests::dock_settings(app);
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![egui::Event::PointerMoved(egui::pos2(100.0, 400.0))]);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -6.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    let mut cell = None;
    for _ in 0..160 {
        cell = label_center(app, ctx, "Home");
        if cell.is_some() {
            break;
        }
        frame(app, ctx, vec![wheel.clone()]);
    }
    click_pt(app, ctx, cell.expect("the go-to-start key cell"));
}

/// The Settings cell itself: click it, hold Ctrl, press J. The cell reads the
/// combo, a restart keeps it, and it fires the action.
#[test]
fn v2030_settings_cell_learns_a_ctrl_combo() {
    let mut app = headless_app("v2030cell");
    let ctx = egui::Context::default();
    click_goto_start_cell(&mut app, &ctx);
    // A real keyboard reports Ctrl as a key of its own first.
    press(&mut app, &ctx, Key::ControlLeft, Modifiers::COMMAND);
    assert!(app.learning_slot.is_some(), "Ctrl alone is not a binding: {}", app.status);
    press(&mut app, &ctx, Key::J, Modifiers::COMMAND);
    assert!(app.status.contains("bound key Ctrl+J"), "{}", app.status);
    assert!(label_center(&mut app, &ctx, "Ctrl+J").is_some(), "the cell reads the combo");

    let mut app = App::new(Backend::start());
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(bound(&app, MidiAction::GotoStart).as_deref(), Some("Ctrl+J"), "kept over a restart");
    app.goto_pos = None;
    press(&mut app, &ctx, Key::J, Modifiers::NONE);
    assert_eq!(app.goto_pos, None, "bare J is not Ctrl+J");
    press(&mut app, &ctx, Key::J, Modifiers::COMMAND);
    assert_eq!(app.goto_pos, Some(0), "the combo fires");
    app.goto_pos = None;
    press(&mut app, &ctx, Key::J, Modifiers::CTRL);
    assert_eq!(app.goto_pos, Some(0), "Ctrl also matches without the platform command flag");
}

/// The same path for Shift, and for Cmd as a Mac sends it (no Ctrl flag; Cmd
/// is the platform's Ctrl, so it is saved and shown under that name).
#[test]
fn v2030_settings_cell_learns_shift_and_cmd_combos() {
    let cmd = Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE };
    let cmd_shift = Modifiers { shift: true, ..cmd };
    for (held, m, name) in [
        (Key::ShiftLeft, Modifiers::SHIFT, "Shift+J"),
        (Key::ShiftLeft, CTRL_SHIFT, "Ctrl+Shift+J"),
        (Key::SuperLeft, cmd, "Ctrl+J"),
        (Key::SuperLeft, cmd_shift, "Ctrl+Shift+J"),
    ] {
        let mut app = headless_app("v2030shiftcmd");
        let ctx = egui::Context::default();
        click_goto_start_cell(&mut app, &ctx);
        press(&mut app, &ctx, held, m);
        assert!(app.learning_slot.is_some(), "{held:?} alone is not a binding: {}", app.status);
        press(&mut app, &ctx, Key::J, m);
        assert!(label_center(&mut app, &ctx, name).is_some(), "the cell reads {name}: {}", app.status);
        let slot = MidiAction::idx(MidiAction::GotoStart);
        assert_eq!(crate::config::Config::load().shortcuts[slot].as_deref(), Some(name), "{m:?} in the file");

        let mut app = App::new(Backend::start());
        let ctx = egui::Context::default();
        frame_keys(&mut app, &ctx, vec![]);
        assert_eq!(bound(&app, MidiAction::GotoStart).as_deref(), Some(name), "{m:?} after a restart");
        app.goto_pos = None;
        press(&mut app, &ctx, Key::J, Modifiers::NONE);
        assert_eq!(app.goto_pos, None, "bare J is not {name}");
        press(&mut app, &ctx, Key::J, m);
        assert_eq!(app.goto_pos, Some(0), "{m:?} fires {name}");
    }
}

/// J, Ctrl+J, Shift+J and Ctrl+Shift+J are four bindings; each fires only its
/// own action, and a taken combo is refused.
#[test]
fn v2030_same_key_with_other_modifiers_is_another_binding() {
    let mut app = headless_app("v2030four");
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    let combos = [Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT, CTRL_SHIFT];
    for (t, m) in combos.iter().enumerate() {
        learn(&mut app, &ctx, MidiAction::Select(t + 4), Key::J, *m);
        assert_eq!(app.learning_slot, None, "{}", app.status);
    }
    for (t, m) in combos.iter().enumerate() {
        app.selected = 0;
        press(&mut app, &ctx, Key::J, *m);
        assert_eq!(app.selected, t + 4, "{m:?}");
    }

    let free = MidiAction::ToggleSnap;
    learn(&mut app, &ctx, free, Key::J, Modifiers::COMMAND);
    assert!(app.status.contains("Ctrl+J is already bound"), "{}", app.status);
    assert_eq!(bound(&app, free), None);
    assert_eq!(app.learning_slot, Some(MidiAction::idx(free)), "still listening");

    // Without its own Shift binding, Shift on a plain key is ignored as before.
    app.short_keys[MidiAction::idx(MidiAction::Select(6))] = None;
    press(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    app.selected = 0;
    press(&mut app, &ctx, Key::J, Modifiers::SHIFT);
    assert_eq!(app.selected, 4, "Shift+J falls back to J");
}

/// Shift makes an arrow nudge coarse, unless Shift+arrow is itself bound.
#[test]
fn v2030_shift_arrow_binding_wins_over_the_coarse_nudge() {
    let mut app = headless_app("v2030nudge");
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::ArrowLeft, Modifiers::SHIFT);
    assert!(app.status.starts_with("nudge:"), "coarse nudge: {}", app.status);
    learn(&mut app, &ctx, MidiAction::Select(5), Key::ArrowLeft, Modifiers::SHIFT);
    app.status.clear();
    press(&mut app, &ctx, Key::ArrowLeft, Modifiers::SHIFT);
    assert_eq!(app.selected, 5);
    assert!(!app.status.starts_with("nudge:"), "not both: {}", app.status);
}

/// A combo another row holds is refused, and offering it to a listening cell
/// does not run that row's command.
#[test]
fn v2030_taken_combos_are_refused_and_do_not_run() {
    let mut app = headless_app("v2030fixed");
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    let a = MidiAction::ToggleSnap;
    for (key, m, name) in [
        (Key::S, Modifiers::COMMAND, "Ctrl+S"),
        (Key::S, CTRL_SHIFT, "Ctrl+Shift+S"),
        (Key::F, Modifiers::COMMAND, "Ctrl+F"),
        (Key::Num0, Modifiers::COMMAND, "Ctrl+0"),
        (Key::K, Modifiers::COMMAND, "Ctrl+K"),
    ] {
        learn(&mut app, &ctx, a, key, m);
        assert!(app.status.contains(&format!("{name} is already bound")), "{}", app.status);
        let ran = app.show_save_prompt || app.palette.is_some() || app.rack_search.is_some();
        assert!(!ran, "{name} ran its command");
    }
    // The shipped app gets Ctrl+C as a clipboard event with no key.
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.status.contains("Ctrl+C is already bound"), "{}", app.status);
    assert_eq!(bound(&app, a), None);
    press(&mut app, &ctx, Key::J, Modifiers { alt: true, ..Modifiers::NONE });
    assert_eq!(bound(&app, a), None, "Alt combos cannot be bound: {}", app.status);
    // Controls: the cell is still live, and Ctrl+K works once it is done.
    press(&mut app, &ctx, Key::J, Modifiers::COMMAND);
    assert_eq!(bound(&app, a).as_deref(), Some("Ctrl+J"));
    press(&mut app, &ctx, Key::K, Modifiers::COMMAND);
    assert!(app.palette.is_some(), "{}", app.status);
}

/// Undo and Redo always hold a Ctrl combo, whichever way the key was pressed.
#[test]
fn v2030_history_slots_stay_ctrl_combos() {
    let mut app = headless_app("v2030hist");
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(bound(&app, MidiAction::Undo).as_deref(), Some("Ctrl+Z"));
    assert_eq!(bound(&app, MidiAction::Redo).as_deref(), Some("Ctrl+Y"));
    learn(&mut app, &ctx, MidiAction::Undo, Key::U, Modifiers::NONE);
    assert_eq!(bound(&app, MidiAction::Undo).as_deref(), Some("Ctrl+U"));

    let step = |app: &mut App, key, modifiers| {
        let mut hit = None;
        let ev = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let raw = egui::RawInput { events: vec![ev], ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| hit = undo_combo(ui.ctx(), &app.short_keys));
        out.textures_delta.clear();
        hit
    };
    assert_eq!(step(&mut app, Key::U, Modifiers::NONE), None);
    assert_eq!(step(&mut app, Key::U, Modifiers::COMMAND), Some(false));
    assert_eq!(step(&mut app, Key::U, CTRL_SHIFT), Some(true), "Shift + undo redoes");
    // Another slot bound to exactly that combo owns it.
    app.short_keys[MidiAction::idx(MidiAction::ToggleSnap)] = KeyBind::parse("Ctrl+Shift+U");
    assert_eq!(step(&mut app, Key::U, CTRL_SHIFT), None);
}

/// Tables saved before combos load to the same bindings.
#[test]
fn v2030_old_tables_load_unchanged() {
    let at = |t: &[Option<String>], a| load_short_keys(t)[MidiAction::idx(a)].map(KeyBind::label);
    let now = table(&[(0, "Q"), (1, "!"), (90, "F7"), (108, "U"), (109, "S")], N_ACTIONS);
    assert_eq!(at(&now, MidiAction::RecSelected).as_deref(), Some("Q"));
    assert_eq!(at(&now, MidiAction::ClearSelected), None, "\"!\" stays unbound");
    assert_eq!(at(&now, MidiAction::GotoStart).as_deref(), Some("F7"));
    assert_eq!(at(&now, MidiAction::GotoEnd).as_deref(), Some("End"), "null takes the default");
    assert_eq!(at(&now, MidiAction::Undo).as_deref(), Some("Ctrl+U"), "a rebound undo key");
    assert_eq!(at(&now, MidiAction::Redo).as_deref(), Some("Ctrl+S"), "kept, though no longer learnable");
    // An unbound marker moves with its action when the table is migrated.
    let old = table(&[(138, "!"), (139, "F8")], 152);
    assert_eq!(at(&old, MidiAction::GotoStart), None);
    assert_eq!(at(&old, MidiAction::GotoEnd).as_deref(), Some("F8"));
}

/// Saved names read back exactly; modifiers may come in any order.
#[test]
fn v2030_saved_names_roundtrip() {
    for key in Key::ALL.iter().copied().filter(|k| key_bind::bindable(*k)) {
        for (ctrl, shift) in [(false, false), (true, false), (false, true), (true, true)] {
            let b = KeyBind { key, ctrl, shift };
            assert_eq!(KeyBind::parse(&b.saved()), Some(b), "{}", b.saved());
        }
    }
    assert_eq!(KeyBind::bare(Key::Num1).saved(), "Num1", "bare names did not change");
    assert_eq!(KeyBind::parse("Shift+Ctrl+J").unwrap().saved(), "Ctrl+Shift+J");
    for bad in ["Ctrl+", "Ctrl+Delete", "Ctrl+ControlLeft", "ctrl+J", "!", ""] {
        assert_eq!(KeyBind::parse(bad), None, "{bad:?}");
    }
}

/// A focused piano roll passes the go-to pair through as combos too.
#[test]
fn v2030_focused_roll_passes_a_goto_combo() {
    let mut app = headless_app("v2030roll");
    let ctx = egui::Context::default();
    app.piano_roll = Some(Box::new(super::tests::v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    learn(&mut app, &ctx, MidiAction::GotoStart, Key::J, Modifiers::COMMAND);
    assert_eq!(bound(&app, MidiAction::GotoStart).as_deref(), Some("Ctrl+J"));
    app.goto_pos = None;
    for (m, want) in [(Modifiers::NONE, None), (Modifiers::COMMAND, Some(0))] {
        app.piano_roll.as_mut().unwrap().focused = true;
        press(&mut app, &ctx, Key::J, m);
        assert_eq!(app.goto_pos, want, "{m:?}");
    }
}

/// A cell armed over a focused roll takes the key; the roll does not see it.
#[test]
fn v2030_learning_over_a_focused_roll_keeps_the_notes() {
    let mut app = headless_app("v2030rolldel");
    let ctx = egui::Context::default();
    let mut roll = super::tests::v166_roll_rig();
    roll.pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 240, bend: None });
    roll.sel_notes = vec![0];
    app.piano_roll = Some(Box::new(roll));
    frame_keys(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().focused = true;
    learn(&mut app, &ctx, MidiAction::GotoStart, Key::Delete, Modifiers::NONE);
    assert_eq!(bound(&app, MidiAction::GotoStart), None, "Delete cleared the cell");
    let notes = |app: &App| app.piano_roll.as_ref().unwrap().pat.notes.len();
    assert_eq!(notes(&app), 1, "the roll kept its note");
    // Control: with no cell listening the same key deletes the note.
    app.piano_roll.as_mut().unwrap().focused = true;
    press(&mut app, &ctx, Key::Delete, Modifiers::NONE);
    assert_eq!(notes(&app), 0);
}

/// The longest combo is still painted whole in the narrowest window.
#[test]
fn v2030_longest_combo_fits_the_settings_row() {
    let mut app = headless_app("v2030wide");
    let ctx = egui::Context::default();
    (app.show_rack, app.show_mixer) = (false, false);
    // v3490: the floating window at its default width, tall enough for every row.
    let i = app.dyn_reg(DynKind::Settings, SETTINGS_TITLE.into());
    app.dyn_wins[i - 4].rect = [0.0, 46.0, SETTINGS_W, 3300.0];
    app.show_settings = true;
    app.short_keys[MidiAction::idx(MidiAction::NudgeRight)] = KeyBind::parse("Ctrl+Shift+ArrowRight");
    for width in [560.0, 853.0, 1440.0] {
        let mut seen = None;
        for n in 0..12 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 3400.0))),
                time: Some(super::tests::test_time()),
                // Narrower than the window wants to be: scroll it sideways.
                events: if width < SETTINGS_W && n > 3 {
                    vec![egui::Event::PointerMoved(egui::pos2(200.0, 900.0)), egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(-60.0, 0.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: Modifiers::NONE,
                    }]
                } else {
                    vec![]
                },
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
            seen = out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Ctrl+Shift+ArrowRight" => {
                    Some((t.galley.rect.translate(t.pos.to_vec2()), c.clip_rect))
                }
                _ => None,
            });
            out.textures_delta.clear();
        }
        let (text, clip) = seen.expect("the cell is painted");
        assert!(text.max.x <= clip.max.x && text.max.x <= width, "{width}: {text:?} in {clip:?}");
    }
}
