// v2620 (card t_ea93be11): an effect editor stays open, on its own effect and
// in its own place, through every chain edit that leaves the effect there.

use super::tests::{frame_keys, moved, v377_combo};
use super::v2460_ninth_slot_pins::{script, Rig};
use super::v2520_many_fx_editors_pins::{
    dock, frames, index, open_all, opened, place, rail, rect, rig, tile, turn_down, value, Slot, PROBE,
};
use super::*;

/// Tell copies of one effect apart by the position of their "out" knob.
fn mark(app: &mut App, (t, r): Slot, v: f32) {
    let inst = app.fx_live[t][r].clone().unwrap();
    let k = inst.editor_desc().params.iter().position(|p| p.label == "out").unwrap();
    inst.set_param(k, v);
    let rows = if t == FX_MASTER { &mut app.master_fx_rows } else { &mut app.fx_rows[t] };
    let ChainRow::Script { params, .. } = &mut rows[r] else { panic!("script row") };
    params[k] = v;
}

/// Every open editor: its chain, its effect, where its window is, docked or not.
type Shown = Vec<(usize, f32, egui::Rect, bool)>;

fn windows(app: &App) -> Shown {
    let mut v: Shown = opened(app)
        .into_iter()
        .map(|s| {
            let live = app.fx_live[s.0][s.1].as_ref().expect("live effect");
            assert!(Arc::ptr_eq(&app.fx_editor(s.0, s.1).unwrap().inst, live), "{s:?} edits a dead instance");
            (s.0, value(app, s, "out").0, rect(app, s), is_docked(app, index(app, s)))
        })
        .collect();
    v.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
    v
}

fn same(app: &App, want: &Shown, what: &str) {
    let now = windows(app);
    assert_eq!(now.len(), want.len(), "{what}: only {:?} are open", opened(app));
    for (n, w) in now.iter().zip(want) {
        assert_eq!((n.0, n.1, n.3), (w.0, w.1, w.3), "{what}: other effect or dock: {now:?} {want:?}");
        assert!((n.2.min - w.2.min).length() < 2.0, "{what}: moved from {:?} to {:?}", w.2, n.2);
        assert!((n.2.size() - w.2.size()).length() < 2.0, "{what}: resized from {:?} to {:?}", w.2, n.2);
    }
}

fn ready(app: &mut App, sample_rate: u32) {
    app.handle_evt(Evt::Ready { client_name: "slooper".into(), sample_rate });
}

type Edit = (&'static str, fn(&mut App, usize));

/// An effects folder of the test's own; the default one belongs to all tests.
fn use_folder(app: &mut App, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    app.fx_dir_edit = dir.display().to_string();
    dir
}

#[test]
fn v2620_editors_keep_effect_and_place_through_chain_edits() {
    for t in [0, FX_MASTER] {
        let slots = [(t, 0), (t, 1), (t, 2), (1, 0)];
        let (mut app, ctx) = rig(&format!("v2620keep{t}"), &slots, "overdrive");
        for (k, &s) in slots.iter().enumerate() {
            mark(&mut app, s, 0.2 + 0.2 * k as f32);
        }
        open_all(&mut app, &ctx, &slots);
        tile(&mut app, &ctx, &slots);
        dock(&mut app, &ctx, (t, 2));
        frames(&mut app, &ctx, 3);
        let want = windows(&app);
        assert_eq!(want.len(), 4);

        let edits: [Edit; 9] = [
            ("add", |a, t| a.add_fx_script(t, "chorus")),
            ("mute", |a, t| a.toggle_fx_bypass(t, 1)),
            ("move down", |a, t| a.move_fx_row(t, 0, 1)),
            ("move the docked one up", |a, t| a.move_fx_row(t, 2, -1)),
            ("add at the top", |a, t| {
                a.add_fx_script(t, "delay");
                a.place_added_row(t, 4, 0);
            }),
            ("move far", |a, t| a.place_added_row(t, 3, 1)),
            ("unmute", |a, t| a.toggle_fx_bypass(t, 1)),
            ("remove the first", |a, t| a.remove_fx_row(t, 0)),
            ("remove the last", |a, t| a.remove_fx_row(t, 3)),
        ];
        let steps = app.hist.undo_len();
        for (what, edit) in edits {
            edit(&mut app, t);
            frames(&mut app, &ctx, 4);
            same(&app, &want, &format!("chain {t}: {what}"));
        }
        let n = app.hist.undo_len() - steps;
        assert_eq!(n, edits.len(), "one step per edit");
        for shift in [false, true, false, true] {
            for k in 0..n {
                v377_combo(&mut app, &ctx, egui::Key::Z, shift);
                frames(&mut app, &ctx, 3);
                same(&app, &want, &format!("chain {t}: step {k}, redo {shift}: {}", app.status));
            }
        }
        // Not chain edits, but they build the chain anew all the same.
        if t != FX_MASTER {
            app.set_slot_sc_src(t, 1, 1 << 3);
            frames(&mut app, &ctx, 4);
            same(&app, &want, "sidechain pick");
        }
        ready(&mut app, 44_100);
        frames(&mut app, &ctx, 4);
        same(&app, &want, "audio start");
        app.rescan_fx();
        frames(&mut app, &ctx, 4);
        same(&app, &want, "rescan");
    }
}

/// The places of closed windows follow their effects as well.
#[test]
fn v2620_a_removed_effect_returns_to_its_place() {
    let slots = [(0, 0), (0, 1), (0, 2)];
    let (mut app, ctx) = rig("v2620back", &slots, "overdrive");
    open_all(&mut app, &ctx, &slots);
    tile(&mut app, &ctx, &slots);
    let was: Vec<_> = slots.iter().map(|&s| rect(&app, s)).collect();
    app.remove_fx_row(0, 1);
    app.remove_fx_row(0, 0);
    frames(&mut app, &ctx, 3);
    assert_eq!(opened(&app), [(0, 0)]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(opened(&app), [(0, 2)], "undo opens no window");
    open_all(&mut app, &ctx, &slots);
    for (s, was) in slots.into_iter().zip(was) {
        assert!((rect(&app, s).min - was.min).length() < 2.0, "{s:?}: {was:?} {:?}", rect(&app, s));
    }
}

/// The slider of an editor that outlived a rebuild is heard.
#[test]
fn v2620_the_slider_still_turns_what_plays() {
    let edits: [Edit; 5] = [
        ("audio start", |a, _| ready(a, 48_000)),
        ("add", |a, t| a.add_fx_script(t, "enhancer")),
        ("move", |a, t| a.move_fx_row(t, 0, 1)),
        ("undo", |a, _| {
            a.undo_project(); // the slider of the round before
            a.undo_project(); // the move
        }),
        ("sidechain pick", |a, t| a.set_slot_sc_src(t, 0, 1 << 3)),
    ];
    for t in [0, FX_MASTER] {
        let mut rig = Rig::new(&format!("v2620sound{t}"));
        script(&mut rig.app, t, "overdrive");
        rig.publish();
        rig.frames(2);
        rig.app.open_fx_editor(t, 0);
        rig.frames(4);
        let engine = rig.app.backend.engine.clone();
        engine.set_transport(true);
        let mut block = crate::audio::test_output_pump(&engine, 512);
        let mut play = move || (0..60).map(|_| block()).last().unwrap();
        for (what, edit) in edits {
            if t == FX_MASTER && what == "sidechain pick" {
                continue; // the master chain has none
            }
            edit(&mut rig.app, t);
            assert!(rig.publish() > 0, "{what}: the chain was built anew: {}", rig.app.status);
            rig.frames(4);
            let s = opened(&rig.app);
            assert_eq!(s.len(), 1, "chain {t}, {what}: the editor is open");
            mark(&mut rig.app, s[0], 1.0);
            rig.frames(1);
            let loud = play();
            assert!(loud > 0.01, "chain {t}, {what}: {loud}");
            rig.slide_to_zero("out");
            assert_eq!(value(&rig.app, s[0], "out"), (0.0, 0.0), "chain {t}, {what}: heard and saved value");
            let quiet = play();
            assert!(quiet < 1e-3, "chain {t}, {what}: still plays at {quiet} (was {loud})");
        }
    }
}

/// The same effects in the same slots, but not the ones the windows were for.
#[test]
fn v2620_replacing_a_chain_closes_its_editors() {
    let slots = [(0, 0), (0, 1), (1, 0), (FX_MASTER, 0)];
    let (mut app, ctx) = rig("v2620replace", &slots, "overdrive");
    app.tpl_name = "twin".into();
    app.track_template_save(0);
    open_all(&mut app, &ctx, &slots);
    app.track_template_apply(0, "twin");
    frames(&mut app, &ctx, 3);
    assert_eq!(opened(&app), [(1, 0), (FX_MASTER, 0)], "{}", app.status);
    open_all(&mut app, &ctx, &slots);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(opened(&app), [(1, 0), (FX_MASTER, 0)], "undo of the template: {}", app.status);

    open_all(&mut app, &ctx, &slots);
    let pr = app.build_project("same".into());
    let mut sel = LoadSel::all();
    sel.fx = false;
    app.apply_load(Path::new("."), &pr, &sel);
    frames(&mut app, &ctx, 3);
    assert_eq!(opened(&app), slots, "the effects were not loaded, so they are still there");
    app.apply_load(Path::new("."), &pr, &LoadSel::all());
    frames(&mut app, &ctx, 3);
    assert!(opened(&app).is_empty(), "{:?}", opened(&app));
}

#[test]
fn v2620_a_deleted_script_closes_only_its_editor() {
    let (mut app, ctx) = rig("v2620gone", &[], "overdrive");
    let file = use_folder(&mut app, "v2620gone-effects").join("v2620probe.rs");
    std::fs::write(&file, PROBE).unwrap();
    app.apply_fx_dir();
    let chains = [0, FX_MASTER];
    let slots: Vec<Slot> = chains.iter().flat_map(|&t| [(t, 0), (t, 1), (t, 2)]).collect();
    for t in chains {
        for stem in ["overdrive", "v2620probe", "overdrive"] {
            app.add_fx_script(t, stem);
        }
        mark(&mut app, (t, 0), 0.3);
        mark(&mut app, (t, 2), 0.6);
    }
    open_all(&mut app, &ctx, &slots);
    assert_eq!(opened(&app), slots);
    let mut want: Shown = Vec::new();
    for t in chains {
        want.push((t, 0.3, rect(&app, (t, 0)), false));
        want.push((t, 0.6, rect(&app, (t, 2)), false));
    }
    std::fs::remove_file(&file).unwrap();
    app.rescan_fx();
    frames(&mut app, &ctx, 4);
    assert_eq!(opened(&app), [(0, 0), (0, 1), (FX_MASTER, 0), (FX_MASTER, 1)]);
    same(&app, &want, "script deleted");

    // A slot whose script is missing, before a rescan drops the row.
    let ChainRow::Script { stem, .. } = &mut app.fx_rows[0][1] else { unreachable!() };
    *stem = "v2620-not-installed".into();
    app.rebuild_fx(0);
    assert!(app.fx_editor(0, 1).is_none() && app.fx_editor(0, 0).is_some());
    let ChainRow::Script { stem, .. } = &mut app.fx_rows[0][0] else { unreachable!() };
    *stem = "chorus".into();
    app.rebuild_fx(0);
    assert!(app.fx_editor(0, 0).is_none(), "another effect took the slot");
}

/// The script was edited, then the effects folder changed.
#[test]
fn v2620_an_open_editor_follows_a_rescan() {
    let (mut app, ctx) = rig("v2620rescan", &[], "overdrive");
    let dir = use_folder(&mut app, "v2620rescan-effects");
    std::fs::write(dir.join("v2620probe.rs"), PROBE).unwrap();
    app.apply_fx_dir();
    let slots = [(0, 0), (FX_MASTER, 0)];
    for (t, _) in slots {
        app.add_fx_script(t, "v2620probe");
    }
    open_all(&mut app, &ctx, &slots);
    std::fs::write(dir.join("v2620probe.rs"), PROBE.replace("Mouse probe", "Second probe")).unwrap();
    app.rescan_fx();
    frames(&mut app, &ctx, 2);
    for (t, r) in slots {
        let ed = app.fx_editor(t, r).expect("stays open");
        assert_eq!((ed.name.as_str(), ed.desc.name.as_str()), ("Second probe", "Second probe"), "chain {t}");
        assert_eq!(app.fx_live[t][r].as_ref().unwrap().editor_desc().name, "Second probe", "the new script runs");
    }

    let to = use_folder(&mut app, "v2620rescan-effects2");
    std::fs::copy(dir.join("v2620probe.rs"), to.join("v2620probe.rs")).unwrap();
    app.apply_fx_dir();
    frames(&mut app, &ctx, 2);
    assert_eq!(app.fx_registry.dir(), to);
    for ((t, r), name) in slots.into_iter().zip(["one", "two"]) {
        app.fx_editor_mut(t, r).expect("stays open").save_user_preset(name);
        assert!(fx::user_preset_path(&to, "v2620probe", name).is_file(), "saved in the folder in use");
        assert!(!fx::user_preset_path(&dir, "v2620probe", name).exists());
    }
}

#[test]
fn v2620_a_moved_editor_keeps_its_scroll_position() {
    let slots = [(0, 0), (0, 1)];
    let (mut app, ctx) = rig("v2620scroll", &slots, "overdrive");
    open_all(&mut app, &ctx, &slots);
    place(&mut app, &ctx, (0, 1), [900.0, 60.0, 460.0, 300.0]);
    place(&mut app, &ctx, (0, 0), [100.0, 60.0, 460.0, 300.0]);
    let at = rect(&app, (0, 0)).center();
    for _ in 0..40 {
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -40.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        frame_keys(&mut app, &ctx, vec![moved(at), wheel]);
    }
    frames(&mut app, &ctx, 20);
    let was = rail(&mut app, &ctx, (0, 0), "out");
    app.move_fx_row(0, 0, 1);
    frames(&mut app, &ctx, 4);
    let now = rail(&mut app, &ctx, (0, 1), "out");
    assert!((now.min - was.min).length() < 1.0, "{was:?} {now:?}");
    turn_down(&mut app, &ctx, (0, 1), &slots);
}
