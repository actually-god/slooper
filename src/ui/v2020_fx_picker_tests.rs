// v2020 (card t_dfa57119): the pitch shifter's mode is a dropdown of names,
// drawn by the shared `picker` entry of the script canvas.
// Pins drive the real editor window through `ui_root`.

use super::tests::{click_pt, frame, galley_at, headless_app, moved, painted_text_rect};
use super::*;

const MODES: [&str; 3] = ["shift", "correct", "tune"];

fn pump(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame(app, ctx, vec![]);
    }
}

fn right_click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2) {
    for pressed in [true, false] {
        let button = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        frame(app, ctx, vec![moved(pos), button]);
    }
}

/// Kit widgets of the open editor, by label.
fn widgets(app: &mut App, ctx: &egui::Context) -> std::collections::BTreeMap<String, egui::Rect> {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    frame(app, ctx, vec![]);
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter().cloned().collect()
}

/// The mode name the closed dropdown shows.
fn shown_mode(app: &mut App, ctx: &egui::Context) -> &'static str {
    let slot = widgets(app, ctx)["mode"];
    let mut on = MODES
        .into_iter()
        .filter(|m| painted_text_rect(ctx, app, m).is_some_and(|r| slot.contains_rect(r)));
    let one = on.next().expect("the picker shows a mode name");
    assert_eq!(on.next(), None);
    one
}

fn row_params(app: &App) -> Vec<f32> {
    match &app.fx_rows[0][0] {
        ChainRow::Script { params, .. } => params.clone(),
        _ => panic!("script row"),
    }
}

fn open_with(app: &mut App, ctx: &egui::Context, stem: &str, k: usize, v: f32) {
    app.fx_rows[0].clear();
    app.add_fx_script(0, stem);
    if let ChainRow::Script { params, .. } = &mut app.fx_rows[0][0] {
        params[k] = v;
    }
    app.rebuild_fx(0);
    app.open_fx_editor(0, 0);
    pump(app, ctx, 5);
}

/// Level of (output - input) for a sine, in dBFS.
fn wet_db(app: &App) -> f32 {
    let inst = &app.fx_editor.as_ref().expect("editor open").inst;
    let mut sum = 0.0f64;
    for i in 0..24_000 {
        let x = (i as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
        let (l, _) = inst.process_private_st(x, x);
        if i >= 12_000 {
            sum += f64::from(l - x).powi(2);
        }
    }
    (10.0 * (sum / 12_000.0).max(1e-12).log10()) as f32
}

#[test]
fn v2020_pitch_mode_is_a_named_picker() {
    if !fx::rustc_available() {
        return;
    }
    let mut app = headless_app("v2020-mode");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);

    // An in-between value shows the mode that plays (the effect truncates).
    for (v, want) in [(0.9, "shift"), (1.0, "correct"), (1.7, "correct"), (2.0, "tune")] {
        open_with(&mut app, &ctx, "pitchshft", 0, v);
        assert_eq!(shown_mode(&mut app, &ctx), want, "saved value {v}");
        assert_eq!(row_params(&app)[0], v, "opening the window changes nothing");
    }

    // Picking a name rides the effect and the project row.
    open_with(&mut app, &ctx, "pitchshft", 1, 7.0);
    let before = row_params(&app);
    let shifted = wet_db(&app);
    let slot = widgets(&mut app, &ctx)["mode"];
    let combo = egui::pos2(slot.left() + 20.0, slot.center().y);
    click_pt(&mut app, &ctx, combo);
    pump(&mut app, &ctx, 2);
    for m in MODES {
        assert!(painted_text_rect(&ctx, &mut app, m).is_some(), "{m} is listed");
    }
    let tune = painted_text_rect(&ctx, &mut app, "tune").unwrap().center();
    click_pt(&mut app, &ctx, tune);
    pump(&mut app, &ctx, 2);
    assert_eq!(shown_mode(&mut app, &ctx), "tune");
    assert_eq!(app.status, "pitch shifter: mode: tune");
    let after = row_params(&app);
    assert_eq!((after[0], &after[1..]), (2.0, &before[1..]), "only the mode changed");
    assert_eq!(app.fx_editor.as_ref().unwrap().inst.param(0), 2.0);
    let tuned = wet_db(&app);
    assert!(shifted > -20.0 && tuned < -60.0, "shift {shifted} dB, tune {tuned} dB");

    // Right-click opens the automation menu, on the control and its caption.
    for x in [combo.x, slot.right() - 4.0] {
        app.value_menu = None;
        right_click(&mut app, &ctx, egui::pos2(x, slot.center().y));
        let (t, target, v, _) = app.value_menu.clone().expect("value menu");
        assert_eq!((t, target.as_str(), v), (0, "fx:0:0", 1.0), "at x {x}");
    }
    app.value_menu = None;

    // The choice is saved with the project.
    app.do_save("v2020");
    app.fx_editor = None;
    app.fx_rows[0].clear();
    app.test_load_all(&crate::project::project_path(&app.projects_dir(), "v2020"));
    assert_eq!(row_params(&app), after);
    app.open_fx_editor(0, 0);
    pump(&mut app, &ctx, 5);
    assert_eq!(shown_mode(&mut app, &ctx), "tune");
}

/// The picker stays in the slot the slider had, clear of its neighbours.
#[test]
fn v2020_pitch_mode_picker_keeps_the_layout() {
    if !fx::rustc_available() {
        return;
    }
    let mut app = headless_app("v2020-layout");
    let ctx = egui::Context::default();
    open_with(&mut app, &ctx, "pitchshft", 0, 1.0);
    let w = widgets(&mut app, &ctx);
    let (mode, semi, strength) = (w["mode"], w["semitones"], w["strength"]);
    assert_eq!(mode.left(), semi.left());
    assert!((mode.center().y - strength.center().y).abs() <= 1.0, "{mode:?} {strength:?}");
    assert!((semi.center().y - mode.center().y - 34.0).abs() <= 1.0, "{mode:?} {semi:?}");
    for (label, r) in w.iter().filter(|(l, _)| *l != "mode") {
        assert!(!r.intersects(mode), "{label} {r:?} meets {mode:?}");
    }
}

/// A canvas that rounds its value, names one choice too long for its slot,
/// and counts the clicks it sees.
const PROBE: &str = r#"include!("effect_api.rs");
static PARAMS: [EffectParamV1; 2] = [
    EffectParamV1 { label: c"kind".as_ptr(), min: 0.0, max: 2.0, default: 0.0 },
    EffectParamV1 { label: c"clicks".as_ptr(), min: 0.0, max: 100.0, default: 0.0 },
];
static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI, name: c"Picker probe".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 2, params: PARAMS.as_ptr(), create, destroy, process,
};
extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void { 8 as *mut core::ffi::c_void }
extern "C" fn destroy(_s: *mut core::ffi::c_void) {}
extern "C" fn process(_s: *mut core::ffi::c_void, x: f32, _p: *const f32) -> f32 { x }
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
extern "C" fn gdraw(_g: *mut core::ffi::c_void, _s: *mut core::ffi::c_void,
    f: *const GuiFrameV1, a: *const GuiApiV1) {
    unsafe {
        let api = &*a;
        if (*f).mouse_pressed != 0 {
            (api.set_param)(api.ctx, 1, (api.get_param)(api.ctx, 1) + 1.0);
        }
        let names = [c"first".as_ptr(), c"a name much too long for the slot".as_ptr(), c"third".as_ptr()];
        let now = (api.get_param)(api.ctx, 0).round() as u32;
        if let Some(i) = gui_picker(a, [16.0, 20.0, 180.0, 26.0], c"kind", &names, now) {
            (api.set_param)(api.ctx, 0, i as f32);
        }
    }
}
extern "C" fn gdestroy(_g: *mut core::ffi::c_void) {}
static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 420.0, want_height: 300.0,
    create, draw: gdraw, destroy: gdestroy,
};
#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &GUI }
"#;

#[test]
fn v2020_picker_works_for_other_scripts() {
    if !fx::rustc_available() {
        return;
    }
    let mut app = headless_app("v2020-shared");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    std::fs::write(app.fx_registry.dir().join("pickprobe.rs"), PROBE).unwrap();
    app.rescan_fx();
    open_with(&mut app, &ctx, "pickprobe", 0, 0.6);

    // This one rounds: 0.6 is the second choice. Its name is cut to the slot.
    let slot = widgets(&mut app, &ctx)["kind"];
    let caption = painted_text_rect(&ctx, &mut app, "kind").expect("caption");
    let name = galley_at(&mut app, &ctx, "a name mu").expect("rounded choice");
    assert!(slot.width() <= 180.0 && slot.contains(name.center()), "{slot:?} {name:?}");
    assert!(name.right() < caption.left(), "{name:?} meets {caption:?}");

    let clicks = |app: &App| row_params(app)[1];
    click_pt(&mut app, &ctx, egui::pos2(slot.left() + 20.0, slot.center().y));
    pump(&mut app, &ctx, 2);
    let seen = clicks(&app);
    let third = painted_text_rect(&ctx, &mut app, "third").expect("list is open").center();
    click_pt(&mut app, &ctx, third);
    pump(&mut app, &ctx, 2);
    assert_eq!(row_params(&app)[0], 2.0);
    assert_eq!(clicks(&app), seen, "a click in the list is not a canvas click");
    click_pt(&mut app, &ctx, third);
    assert_eq!(clicks(&app), seen + 1.0, "the same spot is canvas once the list is closed");
}
