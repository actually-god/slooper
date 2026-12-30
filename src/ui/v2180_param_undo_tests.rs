// v2180 (card t_d7f5e915): Ctrl+Z covers the parameters of built-in effects
// and instruments. The pins drag the painted sliders and press the real keys.

use super::tests::{frame_keys, headless_app, moved, test_time, v377_combo, v377_press, v377_rig};
use super::*;
use crate::history::Place;

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    }
}

/// The rail left of the painted caption `label`, and the caption.
fn rail(app: &mut App, ctx: &egui::Context, label: &str) -> (egui::Rect, egui::Rect) {
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let h = ctx.style_of(ctx.theme()).spacing.slider_rail_height;
    let cap = out.shapes.iter().rev().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text().trim() == label => Some(t.galley.rect.translate(t.pos.to_vec2())),
        _ => None,
    });
    let cap = cap.unwrap_or_else(|| panic!("{label:?} is not painted"));
    let rail = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Rect(r) if (r.rect.height() - h).abs() < 0.1
            && (r.rect.center().y - cap.center().y).abs() < 4.0
            && r.rect.max.x < cap.min.x => Some(r.rect),
        _ => None,
    });
    let rail = rail.max_by(|a, b| a.width().total_cmp(&b.width())).unwrap_or_else(|| panic!("no rail for {label:?}"));
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    (rail, cap)
}

/// Drag `label` across its rail. The last move arrives together with the
/// release, as it does when the mouse is let go in motion.
fn drag(app: &mut App, ctx: &egui::Context, label: &str) {
    let r = rail(app, ctx, label).0;
    let at = |t: f32| egui::pos2(egui::lerp(r.x_range(), t), r.center().y);
    frame_keys(app, ctx, vec![moved(at(0.5))]);
    frame_keys(app, ctx, vec![button(at(0.5), true)]);
    let steps = app.hist.undo_len();
    for t in [0.4, 0.35, 0.3] {
        frame_keys(app, ctx, vec![moved(at(t))]);
    }
    assert_eq!(app.hist.undo_len(), steps, "no step while the button is held");
    frame_keys(app, ctx, vec![moved(at(0.15)), button(at(0.15), false)]);
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
}

fn undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

/// (live value, saved value) of a parameter.
fn at(app: &App, place: Place, k: usize) -> (f32, f32) {
    let saved = match place {
        Place::Synth(t) => app.track_synth_params[t][k],
        _ => match &app.fx_rows[0][0] {
            ChainRow::Script { params, .. } => params[k],
            _ => panic!("script row"),
        },
    };
    (app.script_param(place, k).expect("live parameter"), saved)
}

fn both(v: f32) -> (f32, f32) {
    (v, v)
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// Give the null-audio engine what the audio thread would have received.
fn render(app: &App) -> f64 {
    let e = &app.backend.engine;
    e.set_project(
        Arc::new(app.assets.iter().map(|a| a.data.clone()).collect::<Vec<_>>()),
        Arc::new(app.arr.clone()),
        96_000,
    );
    e.set_midi_assets(Arc::new(app.assets.iter().map(|a| a.pattern.clone()).collect()));
    energy(&e.render_project().expect("render"))
}

fn fx_rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx, _) = v377_rig(tag);
    app.show_rack = false;
    app.add_fx_script(0, "overdrive");
    app.open_fx_editor(0, 0);
    app.hist.reset(); // adding the effect is a step of its own (v2170)
    for _ in 0..5 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.hist.undo_len(), 0);
    (app, ctx)
}

fn synth_rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.set_track_synth_stem(0, "fm");
    app.open_synth_window(0);
    for _ in 0..5 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

/// overdrive "out"
fn out() -> usize {
    5
}

/// fm "gain"
fn gain() -> usize {
    0
}

fn slot0() -> Place {
    param_history::slot_place(0, 0)
}

#[test]
fn v2180_effect_slider_drag_undoes_value_and_sound() {
    let (mut app, ctx) = fx_rig("v2180fx");
    let inst = app.fx_live[0][0].clone().unwrap();
    let slot = FxSlot::scripted(inst.clone(), inst.editor_desc().clone());
    app.backend.engine.set_track_fx(0, TrackFx { slots: Arc::new(vec![slot]) });
    let (v0, loud) = (inst.param(out()), render(&app));
    drag(&mut app, &ctx, "out");
    let (v1, quiet) = (inst.param(out()), render(&app));
    assert!(v1 < v0 * 0.5 && quiet > 0.0 && quiet < loud * 0.5, "the drag turned it down: {v0} {v1} {loud} {quiet}");
    assert_eq!(app.hist.undo_len(), 1, "one drag, one step");
    undo(&mut app, &ctx);
    assert!(app.status.starts_with("undo") && app.status.contains(" out"), "{}", app.status);
    assert_eq!((at(&app, slot0(), out()), app.hist.undo_len()), (both(v0), 0));
    assert!((render(&app) / loud - 1.0).abs() < 1e-3, "the sound is back");
    redo(&mut app, &ctx);
    assert_eq!(at(&app, slot0(), out()), both(v1), "redo is where the button was released");
    assert!((render(&app) / quiet - 1.0).abs() < 1e-3);
}

#[test]
fn v2180_instrument_slider_drag_undoes_value_and_sound() {
    let (mut app, ctx) = synth_rig("v2180synth");
    let mut p = Pattern::new(120);
    p.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 960, bend: None });
    let id = app.mcp05_test_add_pattern_asset("n", "n.mid".into());
    app.assets[id].pattern = Some(Arc::new(p));
    app.arr.insert(0, 0, Clip::new(id as u32, 0));
    let e = app.backend.engine.clone();
    e.set_sample_rate(48_000);
    e.set_track_synth(0, app.track_synth_inst[0].clone());
    frame_keys(&mut app, &ctx, vec![]);
    let steps = app.hist.undo_len();
    let (place, loud) = (Place::Synth(0), render(&app));
    let v0 = at(&app, place, gain()).0;
    drag(&mut app, &ctx, "gain");
    let ((v1, _), quiet) = (at(&app, place, gain()), render(&app));
    assert!(v1 < v0 * 0.5 && loud > 0.0 && quiet < loud * 0.5, "{v0} {v1} {loud} {quiet}");
    assert_eq!(app.hist.undo_len(), steps + 1);
    undo(&mut app, &ctx);
    assert!(app.status.contains(" gain"), "{}", app.status);
    assert_eq!(at(&app, place, gain()), both(v0));
    assert!((render(&app) / loud - 1.0).abs() < 1e-2, "the sound is back");
    redo(&mut app, &ctx);
    assert_eq!(at(&app, place, gain()), both(v1));
}

#[test]
fn v2180_parameter_steps_keep_their_place_among_clip_edits() {
    let (mut app, ctx) = fx_rig("v2180order");
    let now = |a: &App| (a.arr.tracks[0].lanes[0].clips.len(), at(a, slot0(), out()).0);
    let v0 = now(&app).1;
    drag(&mut app, &ctx, "out");
    let v1 = now(&app).1;
    app.select_one((0, 0, 0));
    v377_press(&mut app, &ctx, egui::Key::Delete);
    assert!(app.mcp05_fx_set_param(0, 0, out(), 1.5));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((now(&app), app.hist.undo_len()), ((0, 1.5), 3), "MCP counts as an edit");
    for want in [(0, v1), (1, v1), (1, v0)] {
        undo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
    }
    for want in [(1, v1), (0, v1), (0, 1.5)] {
        redo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
    }
}

#[test]
fn v2180_typing_and_wheel_runs_are_one_step_each() {
    let (mut app, ctx) = synth_rig("v2180type");
    let place = Place::Synth(0);
    let v0 = at(&app, place, gain()).0;
    let (r, cap) = rail(&mut app, &ctx, "gain");
    let value = egui::pos2((r.max.x + cap.min.x) * 0.5, cap.center().y);
    for ev in [vec![moved(value)], vec![button(value, true)], vec![button(value, false)], vec![], vec![]] {
        frame_keys(&mut app, &ctx, ev);
    }
    assert!(ctx.text_edit_focused(), "the value box is open");
    let steps = app.hist.undo_len();
    for c in ["0", ".", "2", "5"] {
        frame_keys(&mut app, &ctx, vec![egui::Event::Text(c.into())]);
        frame_keys(&mut app, &ctx, vec![]);
    }
    v377_press(&mut app, &ctx, egui::Key::Enter);
    assert_eq!((at(&app, place, gain()), app.hist.undo_len()), (both(0.25), steps + 1));
    undo(&mut app, &ctx);
    assert_eq!(at(&app, place, gain()), both(v0));

    let steps = app.hist.undo_len();
    let notch = |app: &mut App, v: f32| {
        frame_keys(app, &ctx, vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move, modifiers: Default::default(),
        }]);
        let old = app.script_param(place, gain()).unwrap();
        app.apply_synth_script_native(0, gain(), v);
        app.hold_edit(&ctx);
        app.record_param(place, gain(), old, v);
        frame_keys(app, &ctx, vec![]);
    };
    for v in [0.5, 0.4, 0.3] {
        notch(&mut app, v);
    }
    assert_eq!(app.hist.undo_len(), steps, "the run is still going");
    for _ in 0..40 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.hist.undo_len(), steps + 1);
    undo(&mut app, &ctx);
    assert_eq!(at(&app, place, gain()), both(v0));
}

#[test]
fn v2180_only_the_users_own_edits_are_recorded() {
    let (mut app, ctx) = fx_rig("v2180who");
    app.set_track_synth_stem(0, "fm");
    let knob = crate::midi::MidiBind { ty: 1, ch: 0, d1: 21 };
    for (target, place, k) in [("fx:0:5", slot0(), out()), ("synth:0", Place::Synth(0), gain())] {
        app.value_binds.push(crate::config::ValueBind { target: target.into(), track: 0, bind: knob, kind: 0, lo: 0, hi: 127 });
        frame_keys(&mut app, &ctx, vec![]);
        let steps = app.hist.undo_len();
        app.apply_value_binds(&knob, Some(127));
        let live = at(&app, place, k).0;
        app.apply_value_binds(&knob, Some(0));
        frame_keys(&mut app, &ctx, vec![]);
        assert_ne!(at(&app, place, k).0, live, "{target}: the knob works");
        assert_eq!(app.hist.undo_len(), steps, "{target}: playing a MIDI knob is not an edit");

        assert!(app.apply_user_value(0, target, "50"));
        frame_keys(&mut app, &ctx, vec![]);
        assert_eq!(app.hist.undo_len(), steps + 1, "{target}: a typed value is");
        undo(&mut app, &ctx);
        assert_eq!(at(&app, place, k), both(0.0), "{target}: back to where the knob left it");
    }
    assert!(app.mcp05_synth_set_param(0, gain(), 0.7));
    undo(&mut app, &ctx);
    assert_eq!(at(&app, Place::Synth(0), gain()), both(0.0), "MCP");
}

#[test]
fn v2180_presets_and_defaults_are_one_step() {
    let (mut app, ctx) = fx_rig("v2180preset");
    app.set_track_synth_stem(0, "fm");
    let place = Place::Synth(0);
    for (k, v) in [(0, 0.3), (1, 5.0), (2, 9.0)] {
        assert!(app.mcp05_synth_set_param(0, k, v));
    }
    frame_keys(&mut app, &ctx, vec![]);
    let (tuned, steps) = (app.track_synth_params[0].clone(), app.hist.undo_len());
    app.synth_preset_defaults(0);
    frame_keys(&mut app, &ctx, vec![]);
    assert_ne!(app.track_synth_params[0], tuned);
    assert_eq!(app.hist.undo_len(), steps + 1);
    undo(&mut app, &ctx);
    assert_eq!(app.track_synth_params[0], tuned);
    assert_eq!(app.script_param(place, 2), Some(9.0));

    let old = [at(&app, slot0(), 0).0, at(&app, slot0(), 2).0];
    app.mcp05_fx_apply_preset(0, 0, &[("drive".into(), 0.9), ("tone".into(), 0.1)]).unwrap();
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), steps + 1);
    undo(&mut app, &ctx);
    assert_eq!([at(&app, slot0(), 0), at(&app, slot0(), 2)], old.map(both));
}

#[test]
fn v2180_parameter_steps_survive_moving_and_removing_their_slot() {
    let (mut app, ctx) = fx_rig("v2180slots");
    app.add_fx_script(0, "chorus");
    let v = |a: &App, slot: usize| a.script_param(param_history::slot_place(0, slot), 0);
    let v0 = v(&app, 0);
    assert!(app.mcp05_fx_set_param(0, 0, 0, 0.9));
    frame_keys(&mut app, &ctx, vec![]);
    app.move_fx_row(0, 0, 1);
    frame_keys(&mut app, &ctx, vec![]);
    app.remove_fx_row(0, 1);
    frame_keys(&mut app, &ctx, vec![]);
    let chorus = v(&app, 0);
    undo(&mut app, &ctx);
    assert_eq!((v(&app, 0), v(&app, 1)), (chorus, Some(0.9)), "the slot is back as it was");
    undo(&mut app, &ctx);
    assert_eq!((v(&app, 0), v(&app, 1)), (Some(0.9), chorus));
    undo(&mut app, &ctx);
    assert_eq!((v(&app, 0), v(&app, 1)), (v0, chorus), "and its older step still works");
    redo(&mut app, &ctx);
    redo(&mut app, &ctx);
    assert_eq!((v(&app, 0), v(&app, 1)), (chorus, Some(0.9)));
}

#[test]
fn v2180_another_instrument_never_gets_the_old_ones_steps() {
    let (mut app, ctx) = synth_rig("v2180swap");
    assert!(app.mcp05_synth_set_param(0, gain(), 0.1));
    frame_keys(&mut app, &ctx, vec![]);
    let steps = app.hist.undo_len();
    let tuned = app.track_synth_params[0].clone();
    app.set_track_synth_stem(0, "pad");
    let pad = app.track_synth_params[0].clone();
    assert_eq!(app.hist.undo_len(), steps + 1, "the swap is a step of its own (v2430)");
    undo(&mut app, &ctx);
    assert_eq!(app.track_synth_params[0], tuned, "it brings fm back first");
    undo(&mut app, &ctx);
    assert_ne!(at(&app, Place::Synth(0), gain()), both(0.1));
    redo(&mut app, &ctx);
    redo(&mut app, &ctx);
    assert_eq!(app.track_synth_params[0], pad);
}

#[test]
fn v2180_master_and_sidechain_amount_undo() {
    let (mut app, ctx) = fx_rig("v2180master");
    app.add_fx_script(FX_MASTER, "overdrive");
    app.open_fx_editor(FX_MASTER, 0);
    for _ in 0..5 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let place = param_history::slot_place(FX_MASTER, 0);
    let v0 = app.script_param(place, out());
    drag(&mut app, &ctx, "out");
    assert_ne!(app.script_param(place, out()), v0);
    undo(&mut app, &ctx);
    assert_eq!(app.script_param(place, out()), v0);
    let ChainRow::Script { params, .. } = &app.master_fx_rows[0] else { panic!("script row") };
    assert_eq!(Some(params[out()]), v0, "the saved master row follows");

    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let steps = app.hist.undo_len();
    let on = super::tests::galley_at_last(&mut app, &ctx, "Sidechain off").expect("sidechain toggle").center();
    for ev in [vec![moved(on)], vec![button(on, true)], vec![button(on, false)], vec![], vec![]] {
        frame_keys(&mut app, &ctx, ev);
    }
    let duck = |a: &App| a.fx_live[0][0].as_ref().unwrap().sc_duck_amount();
    assert_eq!((duck(&app), app.hist.undo_len()), (Some(1.0), steps + 1));
    undo(&mut app, &ctx);
    assert_eq!(duck(&app), Some(0.0), "{}", app.status);
    assert!(app.status.contains("sidechain amount"), "{}", app.status);
}

#[test]
fn v2180_canvas_knob_drag_is_one_step_and_animation_is_none() {
    let (mut app, ctx) = fx_rig("v2180canvas");
    app.add_fx_script(0, "space_echo");
    app.open_fx_editor(0, 1);
    for _ in 0..5 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let knob = {
        let probe = crate::fxgui::KIT_PROBE.lock().unwrap();
        let all = probe.borrow();
        all.iter().rev().find(|(l, _)| l.starts_with("time ")).expect("the time knob").1.center()
    };
    let time = |a: &App| a.script_param(param_history::slot_place(0, 1), 0).unwrap();
    let v0 = time(&app);
    frame_keys(&mut app, &ctx, vec![moved(knob)]);
    frame_keys(&mut app, &ctx, vec![button(knob, true)]);
    for dy in [10.0, 20.0, 30.0] {
        frame_keys(&mut app, &ctx, vec![moved(knob - egui::vec2(0.0, dy))]);
    }
    let end = knob - egui::vec2(0.0, 40.0);
    frame_keys(&mut app, &ctx, vec![moved(end), button(end, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    let v1 = time(&app);
    assert!(v1 > v0, "the knob turned: {v0} {v1}");
    assert_eq!(app.hist.undo_len(), 2, "the added slot and the drag");

    // the canvas moves the parameter in a frame without any input
    app.fx_editors.last_mut().unwrap().pending.push((0, v1 * 0.5));
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 2, "animation is not an edit");
    undo(&mut app, &ctx);
    assert_eq!(time(&app), v0);
}

/// Calls that arrive together run in one frame, and may meet a user's drag.
#[test]
fn v2180_every_mcp_call_is_its_own_step() {
    use crate::mcp::testkit::structured;
    use serde_json::json;
    let (mut app, ctx) = fx_rig("v2180mcp");
    let (drive, tone) = (at(&app, slot0(), 0).0, at(&app, slot0(), 2).0);
    for (param, value) in [(0, 0.9), (0, 0.2), (2, 0.1)] {
        structured(&mut app, "plugin.param.set", json!({"track": 0, "row": 0, "param": param, "value": value}));
    }
    assert_eq!(app.hist.undo_len(), 3);
    let now = |a: &App| [at(a, slot0(), 0).0, at(a, slot0(), 2).0];
    for want in [[0.2, tone], [0.9, tone], [drive, tone]] {
        undo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
    }
    let pos = egui::pos2(720.0, 840.0);
    frame_keys(&mut app, &ctx, vec![moved(pos), button(pos, true)]);
    app.record_param(slot0(), out(), 0.8, 0.5); // a drag under way
    structured(&mut app, "plugin.param.set", json!({"track": 0, "row": 0, "param": 0, "value": 0.9}));
    frame_keys(&mut app, &ctx, vec![button(pos, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 2);
}
