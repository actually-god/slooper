// v2410 (card t_dc509e5f): status lines, hovers and dialog notes name the key
// an action is bound to now, and no key once it is cleared.

/// Default, moved, cleared.
const V2410_STATES: [&str; 3] = ["default", "moved", "cleared"];

/// Put `a` in one of the states through its Settings cell; `to` is the Ctrl
/// key it moves to.
fn v2410_bind(app: &mut App, ctx: &egui::Context, a: MidiAction, state: &str, to: egui::Key) {
    match state {
        "moved" => v2370_learn(app, ctx, a, to),
        "cleared" => {
            app.arm_key_slot(MidiAction::idx(a));
            v377_press(app, ctx, egui::Key::Delete);
            assert_eq!(app.short_keys[MidiAction::idx(a)], None, "{}", app.status);
        }
        _ => {}
    }
}

/// The text of the hover containing `needle` at `at`, as one line.
fn v2410_tip(app: &mut App, ctx: &egui::Context, at: egui::Pos2, needle: &str) -> String {
    let texts = hover_until_tip(app, ctx, at, &[needle]);
    let tip = texts.iter().map(|t| t.replace('\n', " ")).find(|t| t.contains(needle));
    tip.unwrap_or_else(|| panic!("no hover with {needle:?}: {texts:?}"))
}

#[test]
fn v2410_the_stroke_and_sweep_echoes_name_the_undo_key() {
    for (state, undo) in V2410_STATES.into_iter().zip([" \u{b7} Ctrl+Z", " \u{b7} Ctrl+U", ""]) {
        let mut app = headless_app(&format!("v2410stroke{state}"));
        let ctx = egui::Context::default();
        let (c, gx0) = v386_rig(&mut app, &ctx);
        v2410_bind(&mut app, &ctx, MidiAction::Undo, state, egui::Key::U);
        let says = |what: &str, does: &str| {
            if undo.is_empty() { what.to_owned() } else { format!("{what}{undo} {does}") }
        };
        let y = v386_row_y(c, 60);
        let (a, b) = (egui::pos2(gx0 + 85.0, y), egui::pos2(gx0 + 165.0, y));
        // A click ends in the watchdog, a drag in the canvas commit.
        for (pts, n) in [(vec![a], 1), (vec![b, b + egui::vec2(80.0, 0.0)], 3)] {
            for (button, verb, done) in [
                (egui::PointerButton::Primary, "painted", "undoes the stroke"),
                (egui::PointerButton::Secondary, "deleted", "undoes the sweep"),
            ] {
                // A right click ON a note is the single delete, so click beside it.
                let drag = pts.len() > 1;
                let off = if button == egui::PointerButton::Secondary && !drag { 200.0 } else { 0.0 };
                let at = |p: egui::Pos2| p + egui::vec2(off, 0.0);
                frame(&mut app, &ctx, vec![v386_shift(true), moved(at(pts[0]))]);
                frame(&mut app, &ctx, vec![btn(at(pts[0]), button, true)]);
                for p in &pts[1..] {
                    frame(&mut app, &ctx, vec![moved(at(*p))]);
                }
                frame(&mut app, &ctx, vec![btn(at(*pts.last().unwrap()), button, false)]);
                let status = app.status.clone();
                frame(&mut app, &ctx, vec![v386_shift(false)]);
                frame(&mut app, &ctx, vec![]);
                let status = if drag { status } else { app.status.clone() };
                let n = if off > 0.0 { 0 } else { n };
                assert_eq!(status, says(&format!("{verb} {n} note(s)"), done), "{state}, drag {drag}");
            }
            app.piano_roll.as_mut().unwrap().pat.notes.clear();
            for _ in 0..25 {
                frame(&mut app, &ctx, vec![]);
            }
        }
        // The legacy glide lane adds a count in the middle.
        assert_eq!(
            sweep_result_echo(&app.short_keys, 2, 1),
            says("deleted 2 note(s) + 1 glide(s)", "undoes the sweep"),
        );
    }
}

/// The undo echo names the undo key, then what redoes: the redo row's key, and
/// Shift with the undo key. Each named combo is pressed to show that it works.
#[test]
fn v2410_the_undo_echo_names_the_undo_and_redo_keys() {
    let z = |shift| (egui::Key::Z, shift);
    let u = |shift| (egui::Key::U, shift);
    let y = (egui::Key::Y, false);
    for (undo, redo, echo, works) in [
        ("default", "default", " \u{b7} Ctrl+Y or Ctrl+Shift+Z redoes", vec![y, z(true)]),
        ("moved", "default", " \u{b7} Ctrl+Y or Ctrl+Shift+U redoes", vec![y, u(true)]),
        ("default", "moved", " \u{b7} Ctrl+J or Ctrl+Shift+Z redoes", vec![(egui::Key::J, false), z(true)]),
        ("default", "cleared", " \u{b7} Ctrl+Shift+Z redoes", vec![z(true)]),
        ("cleared", "default", " \u{b7} Ctrl+Y redoes", vec![y]),
        ("cleared", "cleared", "", vec![]),
    ] {
        let (mut app, ctx) = v2370_rig(&format!("v2410undo{undo}{redo}"));
        v2410_bind(&mut app, &ctx, MidiAction::Undo, undo, egui::Key::U);
        v2410_bind(&mut app, &ctx, MidiAction::Redo, redo, egui::Key::J);
        frame_keys(&mut app, &ctx, vec![]);
        app.delete_selection();
        frame_keys(&mut app, &ctx, vec![]);
        for n in 0..works.len().max(1) {
            match undo {
                "default" => v377_combo(&mut app, &ctx, egui::Key::Z, false),
                "moved" => v377_combo(&mut app, &ctx, egui::Key::U, false),
                _ => app.undo_project(),
            }
            assert_eq!(v2370_clips(&app), 1, "undo {undo}, redo {redo}: {}", app.status);
            let key = match undo {
                "default" => " (Ctrl+Z)",
                "moved" => " (Ctrl+U)",
                _ => "",
            };
            let want = format!("undo{key} \u{b7} {} step(s) left{echo}", app.hist.undo_len());
            assert_eq!(app.status, want, "undo {undo}, redo {redo}");
            if let Some((key, shift)) = works.get(n) {
                v377_combo(&mut app, &ctx, *key, *shift);
                assert_eq!(v2370_clips(&app), 0, "{key:?} shift {shift} redoes: {}", app.status);
            }
        }
    }

    // Shift with the undo key belongs to another row: it does not redo.
    let (mut app, ctx) = v2370_rig("v2410undotaken");
    app.short_keys[MidiAction::idx(MidiAction::ToggleSnap)] = KeyBind::parse("Ctrl+Shift+Z");
    frame_keys(&mut app, &ctx, vec![]);
    app.delete_selection();
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.status.ends_with(" left \u{b7} Ctrl+Y redoes"), "{}", app.status);
}

#[test]
fn v2410_the_velocity_curve_echo_names_the_select_all_key() {
    for (state, all) in V2410_STATES.into_iter().zip(["Ctrl+A", "Ctrl+P", "select all"]) {
        let mut app = headless_app(&format!("v2410vel{state}"));
        let ctx = egui::Context::default();
        let (gx, bot) = v382_rig(&mut app, &ctx, 3);
        v2410_bind(&mut app, &ctx, MidiAction::SelectAllClips, state, egui::Key::P);
        app.vel_edit_mode = 1;
        app.piano_roll.as_mut().unwrap().sel_notes = vec![2];
        let y = bot - 100.0;
        v382_stroke(&mut app, &ctx, &[egui::pos2(gx + 5.0, y), egui::pos2(gx + 300.0, y)]);
        assert!(app.status.ends_with(&format!("\u{2014} {all} or deselect for all")), "{state}: {}", app.status);
    }
}

#[test]
fn v2410_the_automation_canvas_names_the_undo_key() {
    let names = [(" \u{b7} Ctrl+Z undoes", "Ctrl+Z"), (" \u{b7} Ctrl+U undoes", "Ctrl+U"), ("", "undo")];
    for (state, (echo, tip)) in V2410_STATES.into_iter().zip(names) {
        let (mut app, ctx, r) = v406_rig(&format!("v2410auto{state}"), false, "volume");
        v2410_bind(&mut app, &ctx, MidiAction::Undo, state, egui::Key::U);
        v406_stroke(&mut app, &ctx, r, &[(0.2, 0.3), (0.4, 0.7), (0.6, 0.4)]);
        assert!(app.status.starts_with("automation: freehand curve > "), "{}", app.status);
        assert!(app.status.ends_with(&format!("{echo} \u{b7} volume")), "{state}: {}", app.status);
        assert_eq!(app.status.contains("undoes"), !echo.is_empty(), "{state}: {}", app.status);
        let hover = v2410_tip(&mut app, &ctx, r.center() + egui::vec2(0.0, 40.0), "automation curve for");
        assert!(hover.contains(&format!("on release; {tip} takes it back)")), "{state}: {hover}");
    }
}

/// A selected curve point names the delete row's key; Backspace always works.
#[test]
fn v2410_a_curve_point_names_the_delete_key() {
    for (state, key) in V2410_STATES.into_iter().zip(["Delete", "Ctrl+B", "Backspace"]) {
        let (mut app, ctx, o) = v1690_rig(&format!("v2410point{state}"), &V1710_PTS);
        v2410_bind(&mut app, &ctx, MidiAction::DeleteSelection, state, egui::Key::B);
        v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]));
        assert!(app.status.contains(&format!("point \u{b7} {key} removes it \u{b7} ")), "{state}: {}", app.status);
    }
}

#[test]
fn v2410_the_top_bar_hovers_name_the_bound_key() {
    let rows = [
        (MidiAction::PlayAll, egui::Key::P, "Global transport", [" (space):", " (Ctrl+P):", ":"]),
        (MidiAction::Export, egui::Key::B, "open the export dialog", [" (E)", " (Ctrl+B)", ""]),
        (MidiAction::Undo, egui::Key::U, "Add a time section", ["Ctrl+Z", "Ctrl+U", "Undo"]),
    ];
    for (n, state) in V2410_STATES.into_iter().enumerate() {
        let (mut app, ctx) = v424_rig(&format!("v2410bar{state}"));
        for (a, key, ..) in rows {
            v2410_bind(&mut app, &ctx, a, state, key);
        }
        let label = crate::kit::transport_label("PLAY").text().to_owned();
        for ((.., head, texts), button) in rows.into_iter().zip([label.as_str(), "Export", "+ time"]) {
            let at = label_center(&mut app, &ctx, button).unwrap_or_else(|| panic!("{button} painted"));
            let tip = v2410_tip(&mut app, &ctx, at, head);
            if button == "+ time" {
                assert!(tip.ends_with(&format!(" {} takes it back.", texts[n])), "{state}: {tip}");
            } else if button == "Export" {
                assert_eq!(tip, format!("{head}{}", texts[n]), "{state}");
            } else {
                assert!(tip.starts_with(&format!("{head}{}", texts[n])), "{state}: {tip}");
            }
        }

        // The section's own menu.
        app.backend.engine.seek_to(V424_BAR);
        let add = label_center(&mut app, &ctx, "+ time").unwrap();
        click_pt(&mut app, &ctx, add);
        app.backend.engine.seek_to(0);
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        let tag = galley_at_last(&mut app, &ctx, "120 4/4").expect("marker tag");
        click_pt(&mut app, &ctx, tag.center());
        frame(&mut app, &ctx, vec![]);
        let remove = galley_at_last(&mut app, &ctx, "remove section").expect("remove button");
        let tip = v2410_tip(&mut app, &ctx, remove.center(), "Delete this time section");
        assert!(tip.ends_with(&format!(" {} brings it back.", rows[2].3[n])), "{state}: {tip}");
    }
}

/// The toolbar hovers of copy, paste, select all, duplicate and cut.
#[test]
fn v2410_the_toolbar_hovers_name_the_bound_key() {
    let rows = [
        ("Copy", MidiAction::CopyClips, "Ctrl+C", egui::Key::J, "Ctrl+J"),
        ("Paste", MidiAction::PasteClips, "Ctrl+V", egui::Key::P, "Ctrl+P"),
        ("Select all clips", MidiAction::SelectAllClips, "Ctrl+A", egui::Key::B, "Ctrl+B"),
        ("Duplicate", MidiAction::DuplicateSelection, "Ctrl+D", egui::Key::L, "Ctrl+L"),
        ("Cut", MidiAction::CutClips, "Ctrl+X", egui::Key::G, "Ctrl+G"),
    ];
    for state in V2410_STATES {
        let (mut app, ctx) = v1107_app(&format!("v2410tools{state}"));
        for id in ["paste", "select_all_clips", "duplicate", "cut"] {
            app.main_toolbar_visibility.insert(id.to_owned(), true);
        }
        for (_, a, _, key, _) in rows {
            v2410_bind(&mut app, &ctx, a, state, key);
        }
        for (label, _, default, _, new) in rows {
            // Leave the last icon and let the row settle.
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![moved(egui::pos2(900.0, 700.0))]);
            }
            let at = v1107_icon(&mut app, &ctx, label).expect(label).0.center();
            let tip = v2410_tip(&mut app, &ctx, at, "Right-click to choose visible tools.");
            let head = match state {
                "default" => format!("{label} (key: {default}) "),
                "moved" => format!("{label} (key: {new}) "),
                _ => format!("{label} "),
            };
            assert!(tip.starts_with(&head), "{state}: {tip}");
            assert_eq!(tip.contains("Ctrl+"), state != "cleared", "{state}: {tip}");
            assert!(!tip.contains("Ctrl+Z"), "{state}: {tip}");
        }
    }
}

#[test]
fn v2410_the_roll_hint_hover_names_the_undo_key() {
    let ends = [" \u{b7} Ctrl+Z undoes a whole stroke", " \u{b7} Ctrl+U undoes a whole stroke", "(Shift no longer does)"];
    for (state, end) in V2410_STATES.into_iter().zip(ends) {
        let (mut app, ctx) = v166_open_roll(&format!("v2410hint{state}"));
        v2410_bind(&mut app, &ctx, MidiAction::Undo, state, egui::Key::U);
        let hint = galley_at_last(&mut app, &ctx, "drag empty = draw").expect("hint line");
        let at = egui::pos2(hint.min.x + 20.0, hint.center().y);
        let tip = v2410_tip(&mut app, &ctx, at, "PAINTS a line of notes");
        assert!(tip.ends_with(end), "{state}: {tip}");
    }
}

/// Both sample dialogs name the key that takes their change back.
#[test]
fn v2410_the_sample_dialogs_name_the_undo_key() {
    for (state, key) in V2410_STATES.into_iter().zip(["Ctrl+Z", "Ctrl+U", "Undo"]) {
        let reset_note = format!("{key} brings them back.");
        let env_note = format!("{key} puts every envelope back.");

        let tag = format!("v2410reset{state}");
        let mut app = headless_app(&tag);
        let ctx = egui::Context::default();
        v2410_bind(&mut app, &ctx, MidiAction::Undo, state, egui::Key::U);
        let sample = v63_open_editor(&mut app, &ctx, &tag);
        app.sample_edits.insert(sample.clone(), SampleEdit { env_attack_ms: Some(0.0), ..Default::default() });
        app.se_apply(&sample);
        let reset = v170_click_target(&mut app, &ctx, "reset");
        click_pt(&mut app, &ctx, reset);
        frame(&mut app, &ctx, vec![]);
        assert!(v170_text_painted(&mut app, &ctx, "Reset sample?"), "{state}");
        assert!(v170_text_painted(&mut app, &ctx, &reset_note), "{state}: reset");

        let (mut app, ctx, ..) = v1079_open(&format!("v2410env{state}"));
        v2410_bind(&mut app, &ctx, MidiAction::Undo, state, egui::Key::U);
        v1079_set_source(&mut app, &ctx);
        let all = v1075_at(&mut app, &ctx, "apply to all");
        click_pt(&mut app, &ctx, all);
        frame(&mut app, &ctx, vec![]);
        let note = app.pending_confirm.as_ref().expect("asks").ask.note.clone().unwrap();
        assert!(note.contains(&env_note), "{state}: {note}");
    }
}

#[test]
fn v2410_empty_selection_notes_name_the_bound_key() {
    let split = [" \u{b7} S splits at the playhead", " \u{b7} Ctrl+B splits at the playhead", ""];
    let all = [", Ctrl+A selects all", ", Ctrl+P selects all", ""];
    for (n, state) in V2410_STATES.into_iter().enumerate() {
        let (mut app, ctx) = v2370_rig(&format!("v2410none{state}"));
        v2410_bind(&mut app, &ctx, MidiAction::SplitSelection, state, egui::Key::B);
        v2410_bind(&mut app, &ctx, MidiAction::SelectAllClips, state, egui::Key::P);
        app.sel_clips.clear();
        app.fire_midi_action(MidiAction::SplitSelection);
        assert_eq!(app.status, format!("split: select a clip first{}", split[n]), "{state}");
        // The nudge can come from any key or a MIDI pad.
        app.fire_midi_action(MidiAction::NudgeLeft);
        assert!(app.status.starts_with("nudge: select clips first") && !app.status.contains("arrow"), "{}", app.status);

        (app.show_export, app.export_sel) = (true, true);
        frame(&mut app, &ctx, vec![]);
        let want = format!("Nothing selected \u{2014} click clips (Ctrl+click adds{}).", all[n]);
        assert!(v170_text_painted(&mut app, &ctx, &want), "{state}: {want}");
    }
}

/// No shipped text spells out a default Ctrl combo: a rebind would make it
/// wrong. Ctrl+click and the like are mouse gestures, which are fixed.
#[test]
fn v2410_no_text_hardcodes_a_bindable_combo() {
    let mut combos: Vec<String> =
        SHORTCUT_DEFAULTS.iter().flatten().filter(|k| k.ctrl).map(|k| k.label()).collect();
    combos.push("Ctrl+Shift+Z".into());
    let names = |line: &str| {
        combos.iter().any(|c| {
            line.match_indices(c.as_str())
                .any(|(i, _)| !line[i + c.len()..].starts_with(|n: char| n.is_ascii_alphanumeric()))
        })
    };
    assert!(names("x Ctrl+Z undoes") && names("(Ctrl+Shift+S)") && !names("Ctrl+drag, Ctrl+Fx"));

    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut files = vec![ui.with_extension("rs"), ui.with_file_name("fxgui.rs"), ui.with_file_name("kit.rs")];
    files.extend(std::fs::read_dir(&ui).unwrap().map(|e| e.unwrap().path()).filter(|p| {
        let name = p.file_name().unwrap().to_string_lossy();
        // The audit's own reasons never reach the screen.
        name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "coverage_audit.rs"
    }));
    let mut seen = 0;
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        for (n, line) in src.lines().enumerate().take_while(|(_, l)| !l.starts_with("mod tests")) {
            seen += 1;
            let code = line.split("//").next().unwrap();
            assert!(!names(code), "{}:{}: name the bound key (see key_bind): {line}", path.display(), n + 1);
        }
    }
    assert!(seen > 50_000, "scanned only {seen} lines");
}
