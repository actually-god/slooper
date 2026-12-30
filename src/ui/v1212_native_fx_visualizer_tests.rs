//! Real native FX editor frames, backed by standalone scripted effects.
use super::tests::{frame, headless_app, test_time};
use super::*;

const AUDIO: &str = r#"
include!("effect_api.rs");
use core::ffi::c_void;
extern "C" fn make(_: f64) -> *mut c_void { Box::into_raw(Box::new(())).cast() }
extern "C" fn free(state: *mut c_void) { drop(unsafe { Box::from_raw(state.cast::<()>()) }); }
extern "C" fn process(_: *mut c_void, x: f32, _: *const f32) -> f32 { x }
static PARAMS: [EffectParamV1; 2] = [
    EffectParamV1 { label: c"Viz test mode".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"Viz test cutoff".as_ptr(), min: 100.0, max: 900.0, default: 400.0 },
];
struct Labels([*const core::ffi::c_char; 2]);
unsafe impl Sync for Labels {}
static LABELS: Labels = Labels([c"Viz Test Low".as_ptr(), c"Viz Test High".as_ptr()]);
static META: [ParamMetaV1; 2] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: LABELS.0.as_ptr(), n_labels: 2 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];
static DESC: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4, name: c"Viz pin effect".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 2, params: PARAMS.as_ptr(),
    create: make, destroy: free, process, process_sc: None, process_st: None, stereo: 0,
    set_sync: None, param_meta: META.as_ptr(),
};
#[no_mangle]
extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 { &DESC }
"#;

const CANVAS: &str = r#"
extern "C" fn draw(_: *mut c_void, _: *mut c_void, f: *const GuiFrameV1, a: *const GuiApiV1) {
    let (f, a) = unsafe { (&*f, &*a) };
    (a.text)(a.ctx, 8.0, 16.0, 12.0, 0, 1.0, 1.0, 1.0, 1.0, CAPTION.as_ptr());
    // Paint to the exact bounds so the host's supplied geometry is observable.
    (a.rect_stroke)(a.ctx, 0.0, 0.0, f.width, f.height, 1.0, 1.0, 1.0, 1.0, 1.0);
}
static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 500.0, want_height: 120.0,
    create: make, draw, destroy: free,
};
#[no_mangle]
extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 { &VIZ }
"#;

fn rig(tag: &str, scripts: &[(&str, String)]) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let dir = crate::paths::data_dir().join("visualizer-test-effects");
    std::fs::create_dir_all(&dir).unwrap();
    for (stem, src) in scripts {
        std::fs::write(dir.join(format!("{stem}.rs")), src).unwrap();
    }
    app.fx_registry = fx::Registry::open(dir);
    app.rescan_fx();
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    (app, ctx)
}

fn visualized() -> String {
    format!("{AUDIO}{CANVAS}\nconst CAPTION: &core::ffi::CStr = c\"Viz Test Canvas\";\n")
}

fn open(app: &mut App, ctx: &egui::Context, stem: &str) -> usize {
    app.add_fx_script(0, stem);
    let slot = app.fx_rows[0].len() - 1;
    app.open_fx_editor(0, slot);
    assert!(!app.fx_editors.is_empty(), "failed to open script {stem}: {:?}",
        app.fx_registry.items().iter().find(|e| e.stem == stem).and_then(|e| e.error.as_deref()));
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
    app.dyn_wins.iter().position(|w| matches!(w.kind, DynKind::Fx(0, r) if r == slot)).unwrap() + 4
}

fn paint(app: &mut App, ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes
}

fn text(shapes: &[egui::epaint::ClippedShape], label: &str) -> Option<egui::Pos2> {
    shapes.iter().find_map(|s| {
        let egui::epaint::Shape::Text(t) = &s.shape else { return None };
        let center = t.pos + t.galley.rect.center().to_vec2();
        (t.galley.text() == label && s.clip_rect.contains(center)).then_some(center)
    })
}

fn canvas(shapes: &[egui::epaint::ClippedShape]) -> egui::Rect {
    let caption = text(shapes, "Viz Test Canvas").expect("script's visualizer must paint");
    shapes.iter().find_map(|s| {
        let egui::epaint::Shape::Rect(r) = &s.shape else { return None };
        (r.stroke.color == egui::Color32::WHITE && (r.rect.height() - 120.0).abs() < 1.0
            && r.rect.contains(caption)).then_some(r.rect)
    }).expect("visualizer receives its preferred height and paints across its frame")
}

fn click(app: &mut App, ctx: &egui::Context, pos: egui::Pos2, button: egui::PointerButton) {
    frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(app, ctx, vec![egui::Event::PointerButton {
            pos, button, pressed, modifiers: egui::Modifiers::NONE,
        }]);
    }
    frame(app, ctx, vec![]);
}

#[test]
fn v1212_native_fx_visualizer_keeps_live_auto_controls() {
    let (mut app, ctx) = rig("v1212-viz-controls", &[("viz", visualized())]);
    open(&mut app, &ctx, "viz");
    let shapes = paint(&mut app, &ctx);
    let graph = canvas(&shapes);
    let mode = text(&shapes, "Viz Test Low").expect("host enum picker");
    let hz = text(&shapes, "400.0 Hz").expect("host unit-formatted readout");
    assert!(graph.bottom() < mode.y && mode.y < hz.y, "canvas, picker and slider in order");
    assert!(text(&shapes, "Save").unwrap().y < graph.top(), "preset strip stays first");

    click(&mut app, &ctx, mode, egui::PointerButton::Primary);
    let pick = text(&paint(&mut app, &ctx), "Viz Test High").expect("enum popup choice");
    click(&mut app, &ctx, pick, egui::PointerButton::Primary);
    assert_eq!(app.fx_editors.last().unwrap().inst.param(0), 1.0);
    assert!(matches!(&app.fx_rows[0][0], ChainRow::Script { params, .. } if params.first() == Some(&1.0)));

    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    frame(&mut app, &ctx, vec![]);
    let cutoff = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
        .find(|(label, _)| label == "Viz test cutoff").expect("live numeric slider").1;
    click(&mut app, &ctx, cutoff.center(), egui::PointerButton::Secondary);
    assert!(text(&paint(&mut app, &ctx), "Create automation clip").is_some(),
        "the auto slider still dispatches its right-click gesture");
}

#[test]
fn v1212_native_fx_visualizer_follows_width_and_scrolls() {
    let (mut app, ctx) = rig("v1212-viz-scroll", &[("viz", visualized())]);
    let idx = open(&mut app, &ctx, "viz");
    let wide = canvas(&paint(&mut app, &ctx));
    let min = [20.0, 20.0, 240.0, 140.0];
    *win_rect_mut(&mut app, idx) = min;
    app.request_float_rect(idx, min);
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    let tight = paint(&mut app, &ctx);
    let narrow = canvas(&tight);
    let (content, viewport) = ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(crate::fxgui::FX_SCROLL_EXTENT))).unwrap();
    assert!(wide.width() > narrow.width() + 150.0 && narrow.width() <= viewport.x + 1.0,
        "canvas uses the viewport, not the width of overflowing controls: {wide:?}, {narrow:?}, viewport {viewport:?}");
    assert!(content.y > viewport.y && content.x > viewport.x, "forced minimum overflows: {content:?} vs {viewport:?}");
    assert!(text(&tight, "Viz Test Low").is_none(), "picker starts below the fold");
    let p = text(&tight, "Viz Test Canvas").unwrap();
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(p), egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -2.0),
            phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE,
        }]);
    }
    assert!(text(&paint(&mut app, &ctx), "Viz Test Low").is_some(), "wheel scroll reaches host controls");
}

#[test]
fn v1212_native_fx_visualizer_preserves_plain_and_full_custom_editors() {
    let full = visualized() + r#"
extern "C" fn draw_full(_: *mut c_void, _: *mut c_void, _: *const GuiFrameV1, a: *const GuiApiV1) {
    let a = unsafe { &*a };
    (a.text)(a.ctx, 8.0, 16.0, 12.0, 0, 1.0, 1.0, 1.0, 1.0, c"Viz Full Custom".as_ptr());
}
static FULL: EffectGuiV1 = EffectGuiV1 { draw: draw_full, ..VIZ };
#[no_mangle]
extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &FULL }
"#;
    let declined = visualized().replace("create: make, draw", "create: decline, draw") +
        "extern \"C\" fn decline(_: f64) -> *mut c_void { core::ptr::null_mut() }\n";
    let (mut app, ctx) = rig("v1212-viz-compat", &[("plain", AUDIO.into()), ("full", full), ("decline", declined)]);
    for stem in ["plain", "decline", "full"] {
        app.fx_editors.clear(); // one at a time: they would stay open
        open(&mut app, &ctx, stem);
        let shapes = paint(&mut app, &ctx);
        assert!(text(&shapes, "Viz Test Canvas").is_none(), "{stem} never paints inline viz");
        assert_eq!(text(&shapes, "Viz Full Custom").is_some(), stem == "full");
        assert_eq!(text(&shapes, "Viz Test Low").is_some(), stem != "full", "{stem}: auto controls");
    }
}

#[test]
fn v1212_native_fx_visualizer_uses_the_live_image_after_rescan() {
    let (mut app, ctx) = rig("v1212-viz-rescan", &[("viz", visualized())]);
    app.add_fx_script(FX_MASTER, "viz");
    // Master rescans can leave an already-instantiated slot in place. A new
    // script image for the same stem must not draw against that slot's state.
    let inst = app.fx_live[FX_MASTER][0].as_ref().unwrap().clone();
    let new_src = visualized().replace("Viz Test Canvas", "Viz Rescanned Canvas")
        .replace("Viz Test Low", "Viz Rescanned Low");
    std::fs::write(app.fx_registry.dir().join("viz.rs"), new_src).unwrap();
    app.rescan_fx();
    assert_eq!(app.fx_registry.desc("viz").unwrap().params[0].labels[0], "Viz Rescanned Low");
    app.open_fx_editor(FX_MASTER, 0);
    assert!(std::sync::Arc::ptr_eq(&app.fx_editors.last().unwrap().inst, &inst));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let shapes = paint(&mut app, &ctx);
    assert!(text(&shapes, "Viz Test Canvas").is_some(), "canvas matches live instance image");
    assert!(text(&shapes, "Viz Test Low").is_some(), "rows match live instance metadata");
    assert!(text(&shapes, "Viz Rescanned Canvas").is_none());
    assert!(text(&shapes, "Viz Rescanned Low").is_none());
}

#[test]
fn v1212_native_fx_visualizer_reports_invalid_export() {
    let bad = visualized().replace("abi: SLOOPER_EFFECT_GUI_ABI", "abi: 99");
    let null = visualized().replace("{ &VIZ }", "{ core::ptr::null() }");
    let (app, _) = rig("v1212-viz-invalid", &[("bad_viz", bad), ("null_viz", null)]);
    for (stem, diagnostic) in [("bad_viz", "ABI"), ("null_viz", "null")] {
        let e = app.fx_registry.items().iter().find(|e| e.stem == stem).unwrap();
        let err = e.error.as_deref().expect("invalid visualizer export must be rejected");
        assert!(err.contains("slooper_effect_viz") && err.contains(diagnostic), "{err}");
    }
}
