// v2520 (card t_2079089e): editors of built-in effects stay open side by side.
// The pins use the painted windows: drag their sliders, click their buttons.

use super::tests::{clear_canvas, frame_keys, headless_app, moved, test_time};
use super::*;
use crate::mcp::testkit::{is_error, structured};
use serde_json::{json, Value};

pub(super) type Slot = (usize, usize);

pub(super) fn frames(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame_keys(app, ctx, vec![]);
    }
}

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    }
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    for ev in [moved(at), button(at, true), button(at, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    for ev in [moved(from), button(from, true), moved(from.lerp(to, 0.5)), moved(to), button(to, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

/// Two overdrives on track 1, one on track 2 and one on MASTER.
const FOUR: [Slot; 4] = [(0, 0), (0, 1), (1, 0), (FX_MASTER, 0)];

pub(super) fn rig(tag: &str, slots: &[Slot], stem: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    clear_canvas(&mut app);
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    for &(t, _) in slots {
        app.add_fx_script(t, stem);
    }
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    frames(&mut app, &ctx, 3);
    (app, ctx)
}

pub(super) fn open_all(app: &mut App, ctx: &egui::Context, slots: &[Slot]) {
    for &(t, r) in slots {
        app.open_fx_editor(t, r);
        frames(app, ctx, 4);
    }
}

pub(super) fn opened(app: &App) -> Vec<Slot> {
    let mut v: Vec<Slot> = app.fx_editors.iter().map(|e| (e.loop_i, e.slot)).collect();
    v.sort_unstable();
    v
}

pub(super) fn index(app: &App, (t, r): Slot) -> usize {
    win_slot(app, &DynKind::Fx(t, r).key()).unwrap_or_else(|| panic!("no window for {t}:{r}"))
}

pub(super) fn rect(app: &App, s: Slot) -> egui::Rect {
    let i = index(app, s);
    let [x, y, w, h] = if is_docked(app, i) { app.dock_rects[i] } else { win_rect(app, i) };
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

pub(super) fn place(app: &mut App, ctx: &egui::Context, s: Slot, r: [f32; 4]) {
    let i = index(app, s);
    *win_rect_mut(app, i) = r;
    app.request_float_rect(i, r);
    frames(app, ctx, 3);
}

/// The slider rail in front of the caption `label` inside window `s`.
pub(super) fn rail(app: &mut App, ctx: &egui::Context, s: Slot, label: &str) -> egui::Rect {
    let window = rect(app, s);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let h = ctx.style_of(ctx.theme()).spacing.slider_rail_height;
    let cap = out.shapes.iter().rev().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text().trim() == label => {
            Some(t.galley.rect.translate(t.pos.to_vec2())).filter(|r| window.contains_rect(*r))
        }
        _ => None,
    });
    let cap = cap.unwrap_or_else(|| panic!("{s:?}: {label:?} is not painted in {window:?}"));
    let rail = out.shapes.iter().filter_map(|c| match &c.shape {
        egui::Shape::Rect(r)
            if (r.rect.height() - h).abs() < 0.1
                && (r.rect.center().y - cap.center().y).abs() < 4.0
                && window.contains_rect(r.rect)
                && r.rect.max.x < cap.min.x =>
        {
            Some(r.rect)
        }
        _ => None,
    });
    let rail = rail.max_by(|a, b| a.width().total_cmp(&b.width())).expect("slider rail");
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    rail
}

/// (heard, saved) value of `label` in a slot.
pub(super) fn value(app: &App, (t, r): Slot, label: &str) -> (f32, f32) {
    let inst = app.fx_live[t][r].as_ref().unwrap();
    let k = inst.editor_desc().params.iter().position(|p| p.label == label).unwrap();
    let rows = if t == FX_MASTER { &app.master_fx_rows } else { &app.fx_rows[t] };
    let ChainRow::Script { params, .. } = &rows[r] else { panic!("script row") };
    (inst.param(k), params[k])
}

/// Turn "out" down in the window of `s`; no other slot may change.
pub(super) fn turn_down(app: &mut App, ctx: &egui::Context, s: Slot, all: &[Slot]) {
    let before: Vec<_> = all.iter().map(|&o| value(app, o, "out")).collect();
    let r = rail(app, ctx, s, "out");
    drag(app, ctx, r.center(), r.left_center() + egui::vec2(r.width() * 0.1, 0.0));
    for (&o, was) in all.iter().zip(before) {
        let now = value(app, o, "out");
        if o == s {
            assert!(now.0 < was.0 - 0.1, "{s:?}: the live effect follows: {was:?} {now:?}");
            assert_eq!(now.0, now.1, "{s:?}: the saved value follows");
        } else {
            assert_eq!(now, was, "{o:?} changed while {s:?} was edited");
        }
    }
}

fn close_floating(app: &mut App, ctx: &egui::Context, s: Slot) {
    let style = ctx.global_style();
    let frame = egui::Frame::window(&style).total_margin();
    let row = ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let r = rect(app, s);
    let x = r.max.x - frame.right - style.spacing.icon_width * 0.5;
    click(app, ctx, egui::pos2(x, r.min.y + (row + frame.sum().y) * 0.5));
}

pub(super) fn dock(app: &mut App, ctx: &egui::Context, s: Slot) {
    let i = index(app, s);
    dock_last(app, i);
    frames(app, ctx, 4);
    assert!(is_docked(app, i));
}

/// The four windows side by side, so each can be reached.
pub(super) fn tile(app: &mut App, ctx: &egui::Context, slots: &[Slot]) {
    for (n, &s) in slots.iter().enumerate() {
        let at = [10.0 + (n % 3) as f32 * 475.0, 60.0 + (n / 3) as f32 * 395.0];
        place(app, ctx, s, [at[0], at[1], 460.0, 385.0]);
    }
}

#[test]
fn v2520_each_open_editor_edits_its_own_slot() {
    let (mut app, ctx) = rig("v2520own", &FOUR, "overdrive");
    open_all(&mut app, &ctx, &FOUR);
    assert_eq!(opened(&app), FOUR);
    for s in FOUR {
        // A graph fills the top of the window; the sliders are below it.
        place(&mut app, &ctx, s, [400.0, 20.0, 520.0, 820.0]);
        app.open_fx_editor(s.0, s.1);
        frames(&mut app, &ctx, 3);
        turn_down(&mut app, &ctx, s, &FOUR);
    }
    assert_eq!(opened(&app), FOUR, "editing closes nothing");
}

#[test]
fn v2520_closing_one_editor_leaves_the_others() {
    let (mut app, ctx) = rig("v2520close", &FOUR, "overdrive");
    open_all(&mut app, &ctx, &FOUR);
    tile(&mut app, &ctx, &FOUR);
    close_floating(&mut app, &ctx, (0, 1));
    assert_eq!(opened(&app), [(0, 0), (1, 0), (FX_MASTER, 0)], "the floating window's x");

    dock(&mut app, &ctx, (1, 0));
    assert_eq!(opened(&app).len(), 3, "docking closes nothing");
    let i = index(&app, (1, 0));
    let buttons = app.head_btn_rects.iter().find(|(m, _)| *m == i).expect("dock header buttons").1;
    let head = rect(&app, (1, 0));
    let mut x = None;
    for n in 1..=(buttons.width() as usize / 4) {
        // The x is the button nearest to the edge of the header.
        let at = egui::pos2(buttons.max.x - n as f32 * 4.0, head.min.y + WIN_HEAD_H * 0.5);
        click(&mut app, &ctx, at);
        if app.fx_editor(1, 0).is_none() {
            x = Some(at);
            break;
        }
        assert!(is_docked(&app, i) && n < 4, "the first button is not the x");
    }
    assert!(x.is_some(), "the dock header's x closes it");
    assert_eq!(opened(&app), [(0, 0), (FX_MASTER, 0)]);
}

#[test]
fn v2520_removing_an_effect_closes_only_its_editor() {
    for t in [0, FX_MASTER] {
        let slots = [(t, 0), (t, 1), (t, 2), (1, 0)];
        let (mut app, ctx) = rig(&format!("v2520remove{t}"), &slots, "overdrive");
        open_all(&mut app, &ctx, &slots);
        tile(&mut app, &ctx, &slots);
        dock(&mut app, &ctx, (t, 2));
        place(&mut app, &ctx, (t, 1), [300.0, 20.0, 460.0, 820.0]);
        app.open_fx_editor(t, 1);
        frames(&mut app, &ctx, 3);
        turn_down(&mut app, &ctx, (t, 1), &slots);
        let edited = value(&app, (t, 1), "out");
        let (floating, docked, other) = (rect(&app, (t, 1)), rect(&app, (t, 2)), rect(&app, (1, 0)));

        app.remove_fx_row(t, 0);
        frames(&mut app, &ctx, 4);
        let left = [(t, 0), (t, 1), (1, 0)];
        let mut want = left.to_vec();
        want.sort_unstable();
        assert_eq!(opened(&app), want, "chain {t}");
        assert_eq!(value(&app, (t, 0), "out"), edited, "the editor is on the same effect");
        for (s, was) in [((t, 0), floating), ((t, 1), docked), ((1, 0), other)] {
            assert!((rect(&app, s).min - was.min).length() < 2.0, "{s:?} jumped: {was:?} {:?}", rect(&app, s));
        }
        assert!(is_docked(&app, index(&app, (t, 1))), "and in the same dock");
        for ed in &app.fx_editors {
            let live = app.fx_live[ed.loop_i][ed.slot].as_ref().unwrap();
            assert!(Arc::ptr_eq(&ed.inst, live), "{}:{} edits a dead instance", ed.loop_i, ed.slot);
        }
        // The survivor still turns the effect that plays.
        app.fx_live[t][0].as_ref().unwrap().set_param(5, 1.5);
        turn_down(&mut app, &ctx, (t, 0), &left);

        app.remove_fx_row(t, 1);
        app.remove_fx_row(t, 0);
        frames(&mut app, &ctx, 2);
        assert_eq!(opened(&app), [(1, 0)], "chain {t}");
    }
}

/// A canvas that draws on its own keeps working on the new instance.
#[test]
fn v2520_a_scripted_canvas_survives_the_removal_of_its_neighbour() {
    let slots = [(0, 0), (0, 1)];
    let (mut app, ctx) = rig("v2520canvas", &slots, "waveshaper");
    open_all(&mut app, &ctx, &slots);
    assert!(app.fx_editor(0, 1).unwrap().is_custom());
    app.remove_fx_row(0, 0);
    frames(&mut app, &ctx, 4);
    assert_eq!(opened(&app), [(0, 0)]);
    assert!(app.fx_editor(0, 0).unwrap().is_custom());
}

#[test]
fn v2520_opening_an_open_effect_raises_it() {
    let slots = [(0, 0), (0, 1)];
    let (mut app, ctx) = rig("v2520raise", &slots, "overdrive");
    open_all(&mut app, &ctx, &slots);
    place(&mut app, &ctx, (0, 0), [500.0, 100.0, 480.0, 500.0]);
    place(&mut app, &ctx, (0, 1), [540.0, 140.0, 480.0, 500.0]);
    let shared = egui::pos2(700.0, 400.0);
    let front = |app: &App, s: Slot| ctx.layer_id_at(shared) == app.win_float_layers[index(app, s)];
    assert!(front(&app, (0, 1)), "the last opened window is in front");

    // The row in the chain window, with the mouse.
    app.open_chain_window(0);
    frames(&mut app, &ctx, 2);
    let chain = win_slot(&app, "chain:0").unwrap();
    app.dyn_wins[chain - 4].rect = [10.0, 60.0, 440.0, 400.0];
    app.request_float_rect(chain, [10.0, 60.0, 440.0, 400.0]);
    frames(&mut app, &ctx, 3);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let rows: Vec<egui::Pos2> = out.shapes.iter().filter_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == "Overdrive" && t.pos.x < 440.0 => {
            Some(t.galley.rect.translate(t.pos.to_vec2()).center())
        }
        _ => None,
    }).collect();
    assert!(rows.len() >= 2, "both rows are painted: {rows:?}");
    click(&mut app, &ctx, rows[0]);
    assert!(front(&app, (0, 0)), "the click on its row brings it to the front");
    assert_eq!(app.fx_editors.len(), 2, "without a copy");
    click(&mut app, &ctx, rows[1]);
    assert!(front(&app, (0, 1)));

    // Folded to its title bar: it opens up again.
    let id = app.win_float_layers[index(&app, (0, 0))].unwrap().id;
    let mut fold = egui::collapsing_header::CollapsingState::load(&ctx, id.with("collapsing")).unwrap();
    fold.set_open(false);
    fold.store(&ctx);
    frames(&mut app, &ctx, 3);
    assert!(rect(&app, (0, 0)).height() < 60.0, "folded");
    app.open_fx_editor(0, 0);
    frames(&mut app, &ctx, 4);
    assert!(rect(&app, (0, 0)).height() > 100.0, "unfolded");

    // Behind another tab of one dock slot, and folded there.
    dock(&mut app, &ctx, (0, 0));
    let (a, b) = (index(&app, (0, 0)), index(&app, (0, 1)));
    dock_tab_into(&mut app, b, a);
    frames(&mut app, &ctx, 3);
    assert!(get_tab_act(&app, b) && !get_tab_act(&app, a));
    app.dock_collapsed[a] = true;
    app.open_fx_editor(0, 0);
    frames(&mut app, &ctx, 3);
    assert!(get_tab_act(&app, a) && !get_tab_act(&app, b), "its tab is the active one");
    assert!(!app.dock_collapsed[a]);
    assert_eq!(app.fx_editors.len(), 2);
}

#[test]
fn v2520_a_new_editor_does_not_cover_another() {
    let many: Vec<Slot> = (0..9).map(|r| (0, r)).chain([(1, 0), (FX_MASTER, 0)]).collect();
    // First without any saved place, then with the same saved place for all.
    for saved in [None, Some([420.0, 140.0, 470.0, 500.0]), Some([5000.0, 5000.0, 470.0, 500.0])] {
        let (mut app, ctx) = rig("v2520place", &many, "overdrive");
        if let Some(r) = saved {
            app.dyn_seed = many.iter().map(|&(t, r2)| (DynKind::Fx(t, r2), [0, 1, 0], r, false)).collect();
        }
        open_all(&mut app, &ctx, &many);
        frames(&mut app, &ctx, 3);
        let rects: Vec<egui::Rect> = many.iter().map(|&s| rect(&app, s)).collect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0)).expand(1.0);
        for (i, a) in rects.iter().enumerate() {
            assert!(screen.contains_rect(*a), "{saved:?}: window {i} is off screen: {a:?}");
            assert!((a.size() - rects[0].size()).length() < 3.0, "{saved:?}: odd size {a:?} {:?}", rects[0]);
            for (j, b) in rects[..i].iter().enumerate() {
                let d = a.min - b.min;
                assert!(d.x.abs() > 12.0 || d.y.abs() > 12.0, "{saved:?}: {i} covers {j}: {a:?} {b:?}");
            }
        }
        // Reopened alone, a window returns to where it was.
        let last = *many.last().unwrap();
        let was = rect(&app, last);
        app.close_fx_editor(last.0, last.1);
        frames(&mut app, &ctx, 2);
        open_all(&mut app, &ctx, &[last]);
        assert!((rect(&app, last).min - was.min).length() < 2.0, "{was:?} {:?}", rect(&app, last));
    }
}

/// The scripts read the mouse themselves; a click on the window in front must
/// not reach the canvas behind it.
#[test]
fn v2520_a_covered_canvas_ignores_the_click() {
    let slots = [(0, 0), (0, 1)];
    let (mut app, ctx) = rig("v2520through", &slots, "waveshaper");
    open_all(&mut app, &ctx, &slots);
    let same = [400.0, 100.0, 620.0, 520.0];
    let curve = |app: &App, s: Slot| -> Vec<f32> {
        (0..9).map(|k| app.fx_live[s.0][s.1].as_ref().unwrap().param(k)).collect()
    };
    place(&mut app, &ctx, (0, 0), same);
    place(&mut app, &ctx, (0, 1), same);
    app.open_fx_editor(0, 1);
    frames(&mut app, &ctx, 3);
    let (below, above) = (curve(&app, (0, 0)), curve(&app, (0, 1)));
    // Somewhere on the curve is a handle; drag along the whole plot.
    for n in 0..12 {
        let x = 440.0 + n as f32 * 45.0;
        for m in 0..6 {
            let from = egui::pos2(x, 220.0 + m as f32 * 40.0);
            drag(&mut app, &ctx, from, from + egui::vec2(0.0, 25.0));
        }
    }
    assert_ne!(curve(&app, (0, 1)), above, "the front canvas takes the drags");
    assert_eq!(curve(&app, (0, 0)), below, "the covered one does not");
    // Same spot, same knob: turning the front one leaves the other alone.
    let drive = |app: &App, s: Slot| value(app, s, "drive").0;
    let (front, back) = (drive(&app, (0, 1)), drive(&app, (0, 0)));
    let window = rect(&app, (0, 1));
    for n in 0..60 {
        let from = egui::pos2(window.min.x + 46.0, window.max.y - 6.0 - n as f32 * 8.0);
        drag(&mut app, &ctx, from, from - egui::vec2(0.0, 40.0));
        if drive(&app, (0, 1)) != front {
            break;
        }
    }
    assert_ne!(drive(&app, (0, 1)), front, "no knob answers in {window:?}");
    assert_eq!(drive(&app, (0, 0)), back, "the covered knob turned too");
}

#[test]
fn v2520_mcp_addresses_each_editor() {
    let (mut app, ctx) = rig("v2520mcp", &FOUR, "overdrive");
    let id = |(t, r): Slot| format!("fx:{t}:{r}");
    let state = |app: &mut App| -> Vec<bool> {
        let l = structured(app, "windows.list", json!({}));
        let l = l["windows"].as_array().unwrap().clone();
        let open = |s: Slot| l.iter().filter(|w| w["id"] == id(s)).map(|w| w["open"] == true).collect::<Vec<_>>();
        FOUR.iter().map(|&s| { let v = open(s); assert!(v.len() < 2, "{s:?} is listed twice"); v == [true] }).collect()
    };
    for s in FOUR {
        let ack = structured(&mut app, "windows.open", json!({"id": id(s)}));
        assert_eq!(ack["window"]["open"], true, "{ack}");
        frames(&mut app, &ctx, 3);
    }
    assert_eq!(state(&mut app), [true; 4]);
    structured(&mut app, "windows.open", json!({"id": id((0, 0))}));
    assert_eq!(app.fx_editors.len(), 4, "no copy");

    let ack = structured(&mut app, "windows.close", json!({"id": id((0, 1))}));
    assert_eq!((&ack["window"]["id"], &ack["window"]["open"]), (&json!(id((0, 1))), &json!(false)));
    assert_eq!(state(&mut app), [true, false, true, true]);
    let again: Value = is_error(&mut app, "windows.close", json!({"id": id((0, 1))}));
    assert_eq!(again["error"], "not_found");
    structured(&mut app, "windows.close", json!({"id": id((FX_MASTER, 0))}));
    assert_eq!(state(&mut app), [true, false, true, false]);
    structured(&mut app, "windows.open", json!({"id": id((0, 1))}));
    assert_eq!(state(&mut app), [true, true, true, false]);
    for bad in ["fx:0:7", "fx:127:0", "fx:128:3", "fx:129:0"] {
        let e = is_error(&mut app, "windows.open", json!({"id": bad}));
        assert!(e["error"] == "not_found" || e["error"] == "out_of_range", "{bad}: {e}");
    }
    let chain = structured(&mut app, "chain.list", json!({"track": 0}));
    let text = chain.to_string();
    assert_eq!(text.matches("\"editor_open\":true").count(), 2, "{text}");
}

/// Docked editors sit on the same layer as the main screen; both keep working.
#[test]
fn v2520_two_docked_editors_both_work() {
    let slots = [(0, 0), (0, 1)];
    let (mut app, ctx) = rig("v2520docked", &slots, "waveshaper");
    ctx.options_mut(|o| o.warn_on_id_clash = true);
    open_all(&mut app, &ctx, &slots);
    dock(&mut app, &ctx, (0, 0));
    dock(&mut app, &ctx, (0, 1));
    assert_eq!(opened(&app), slots);
    for s in slots {
        let drive = |app: &App| value(app, s, "drive").0;
        let (was, window) = (drive(&app), rect(&app, s));
        let mut found = false;
        // The knob row sits near the bottom of the canvas; walk up the column.
        for n in 0..60 {
            let from = egui::pos2(window.min.x + 46.0, window.max.y - 6.0 - n as f32 * 8.0);
            drag(&mut app, &ctx, from, from - egui::vec2(0.0, 40.0));
            found = drive(&app) != was;
            if found {
                break;
            }
        }
        assert!(found, "{s:?}: no knob answers in {window:?}");
    }
    let texts = super::tests::painted_texts(&mut app, &ctx);
    assert!(!texts.iter().any(|t| t.contains("use of")), "widget ids clash: {texts:?}");
}

/// Counts the presses and releases its canvas is told about.
pub(super) const PROBE: &str = r#"include!("effect_api.rs");
const fn p(label: &core::ffi::CStr) -> EffectParamV1 {
    EffectParamV1 { label: label.as_ptr(), min: 0.0, max: 100.0, default: 0.0 }
}
static PARAMS: [EffectParamV1; 2] = [p(c"press"), p(c"release")];
static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI, name: c"Mouse probe".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 2, params: PARAMS.as_ptr(), create, destroy, process,
};
extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void { 8 as *mut core::ffi::c_void }
extern "C" fn destroy(_s: *mut core::ffi::c_void) {}
extern "C" fn process(_s: *mut core::ffi::c_void, x: f32, _p: *const f32) -> f32 { x }
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
extern "C" fn gcreate(_sr: f64) -> *mut core::ffi::c_void { 8 as *mut core::ffi::c_void }
extern "C" fn gdraw(_g: *mut core::ffi::c_void, _s: *mut core::ffi::c_void,
    f: *const GuiFrameV1, a: *const GuiApiV1) {
    unsafe {
        let api = &*a;
        for (k, seen) in [(0, (*f).mouse_pressed), (1, (*f).mouse_released)] {
            if seen != 0 {
                (api.set_param)(api.ctx, k, (api.get_param)(api.ctx, k) + 1.0);
            }
        }
    }
}
extern "C" fn gdestroy(_g: *mut core::ffi::c_void) {}
static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 420.0, want_height: 300.0,
    create: gcreate, draw: gdraw, destroy: gdestroy,
};
#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &GUI }
"#;

/// A docked canvas lies under every floating window.
#[test]
fn v2520_a_docked_canvas_hears_its_own_gestures_only() {
    let (under, over) = ((0, 0), (0, 1));
    let (mut app, ctx) = rig("v2520release", &[], "overdrive");
    std::fs::write(app.fx_registry.dir().join("v2520probe.rs"), PROBE).unwrap();
    app.rescan_fx();
    app.add_fx_script(0, "v2520probe");
    app.add_fx_script(0, "v2520probe");
    frames(&mut app, &ctx, 3);
    open_all(&mut app, &ctx, &[under, over]);
    assert!(app.fx_editor(0, 0).expect("probe editor").is_custom());
    dock(&mut app, &ctx, under);
    let panel = rect(&app, under);
    place(&mut app, &ctx, over, [panel.min.x - 360.0, panel.max.y - 440.0, 460.0, 420.0]);
    let front = rect(&app, over);
    let covered = egui::pos2(panel.min.x + 20.0, panel.max.y - 130.0);
    let visible = egui::pos2(front.max.x + 40.0, covered.y);
    assert!(front.contains(covered) && panel.contains(visible), "{panel:?} {front:?}");
    let heard = |app: &App, s: Slot| (value(app, s, "press").0, value(app, s, "release").0);

    click(&mut app, &ctx, covered);
    assert_eq!(heard(&app, under), (0.0, 0.0), "a click on the window in front");
    assert_eq!(heard(&app, over), (1.0, 1.0));
    drag(&mut app, &ctx, visible, covered);
    assert_eq!(heard(&app, under), (1.0, 1.0), "its own drag, let go under the other window");
    assert_eq!(heard(&app, over), (1.0, 1.0), "not the other window's gesture");
}
